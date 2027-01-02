use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::HeaderMap;
use bunsho_core::users::{Role, lock_privileged};
use makami::cookie::{CookieError, SessionCookie};
use makami::password::{
    PasswordError, PasswordLimiter, PasswordPolicy, PasswordPool, normalize_username,
};
use makami::postgres::{AdminLoginOutcome, AdminStore, StoreError};
use makami::token::hash_token;
use sqlx::{PgPool, types::Uuid};

const SESSION_TTL: Duration = Duration::from_hours(7 * 24);
// Argon2id checks that may run at once (~19 MiB each).
const PASSWORD_CHECKS: usize = 2;

#[derive(Debug, sqlx::FromRow)]
pub struct SessionUser {
    pub id: Uuid,
    pub username: String,
    pub role: Role,
    pub must_change_password: bool,
}

pub enum Login {
    Accepted {
        cookies: HeaderMap,
        must_change_password: bool,
    },
    Refused,
    TryLater {
        seconds: u64,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum PasswordChange {
    Changed,
    Refused,
}

pub struct Auth {
    store: AdminStore,
    passwords: PasswordPool,
    limiter: Arc<PasswordLimiter>,
    cookie: SessionCookie,
}

impl Auth {
    /// `secure` turns on the `Secure` attribute and the `__Host-` prefix.
    pub fn new(pool: PgPool, secure: bool) -> Result<Self, CookieError> {
        Ok(Self {
            store: AdminStore::new(pool),
            passwords: PasswordPool::new(PASSWORD_CHECKS),
            limiter: Arc::default(),
            cookie: SessionCookie::new("bunsho_session", secure, secure)?,
        })
    }

    pub fn passwords(&self) -> &PasswordPool {
        &self.passwords
    }

    pub fn session_hash(&self, headers: &HeaderMap) -> Option<[u8; 32]> {
        self.cookie
            .extract(headers)
            .map(|cookie| hash_token(&cookie.token))
    }

    pub async fn session_user(
        &self,
        headers: &HeaderMap,
    ) -> Result<Option<SessionUser>, StoreError> {
        let Some(hash) = self.session_hash(headers) else {
            return Ok(None);
        };
        sqlx::query_as(
            "SELECT u.id, u.username, u.role, u.password_temporary AS must_change_password
             FROM admin_sessions s JOIN admin_users u ON u.id = s.admin_user_id
             WHERE s.token_hash = $1 AND s.expires_at > now() AND u.disabled_at IS NULL",
        )
        .bind(hash.as_slice())
        .fetch_optional(self.store.pool())
        .await
        .map_err(StoreError::from)
        .inspect_err(log)
    }

    /// Check credentials and open a session, replacing any that `headers` carry.
    pub async fn login(
        &self,
        username: &str,
        password: String,
        client_ip: Option<IpAddr>,
        headers: &HeaderMap,
    ) -> Result<Login, StoreError> {
        // Reject malformed usernames (such as NUL bytes) before they reach PostgreSQL text bindings.
        let Ok(username) = normalize_username(username) else {
            return Ok(Login::Refused);
        };
        let outcome = self
            .store
            .login(
                &self.passwords,
                Arc::clone(&self.limiter),
                &username,
                password,
                client_ip,
                headers,
                &self.cookie,
                SESSION_TTL,
            )
            .await;
        match outcome {
            Ok(AdminLoginOutcome::Authenticated { user, cookies }) => Ok(Login::Accepted {
                cookies,
                must_change_password: user.must_change_password,
            }),
            Ok(AdminLoginOutcome::InvalidCredentials) => Ok(Login::Refused),
            Err(StoreError::RateLimited(limit)) => Ok(Login::TryLater {
                seconds: limit.retry_after_secs().max(1),
            }),
            Err(StoreError::Password(PasswordError::Busy { retry_after })) => Ok(Login::TryLater {
                seconds: retry_after.as_secs().max(1),
            }),
            Err(err) => Err(err).inspect_err(log),
        }
    }

    pub async fn change_password(
        &self,
        user_id: Uuid,
        current_password: String,
        new_password: String,
        headers: &HeaderMap,
        client_ip: Option<IpAddr>,
    ) -> Result<PasswordChange, StoreError> {
        let Some(current_hash) = self.session_hash(headers) else {
            return Ok(PasswordChange::Refused);
        };
        let credentials: Option<(String, String)> = sqlx::query_as(
            "SELECT u.username, u.password_hash FROM admin_users u
             JOIN admin_sessions s ON s.admin_user_id = u.id
             WHERE u.id = $1 AND u.disabled_at IS NULL AND u.password_temporary = false
               AND s.token_hash = $2 AND s.expires_at > now()",
        )
        .bind(user_id)
        .bind(current_hash.as_slice())
        .fetch_optional(self.store.pool())
        .await?;
        let Some((username, hash)) = credentials else {
            return Ok(PasswordChange::Refused);
        };
        let valid = self
            .passwords
            .verify_limited(
                Arc::clone(&self.limiter),
                username,
                client_ip,
                current_password,
                Some(hash.clone()),
            )
            .await
            .map_err(|error| match error {
                PasswordError::RateLimited(limit) => StoreError::RateLimited(limit),
                other => StoreError::Password(other),
            })?;
        if !valid {
            return Ok(PasswordChange::Refused);
        }
        self.replace_password(user_id, new_password, current_hash, Some(hash))
            .await
    }

    pub async fn set_initial_password(
        &self,
        user_id: Uuid,
        new_password: String,
        headers: &HeaderMap,
    ) -> Result<PasswordChange, StoreError> {
        let Some(current_hash) = self.session_hash(headers) else {
            return Ok(PasswordChange::Refused);
        };
        self.replace_password(user_id, new_password, current_hash, None)
            .await
    }

    async fn replace_password(
        &self,
        user_id: Uuid,
        new_password: String,
        current_hash: [u8; 32],
        verified_hash: Option<String>,
    ) -> Result<PasswordChange, StoreError> {
        PasswordPolicy::default().validate(&new_password)?;
        let hash = self.passwords.hash(new_password).await?;
        let mut tx = self.store.pool().begin().await?;
        let user = sqlx::query(
            "SELECT id FROM admin_users WHERE id = $1 AND disabled_at IS NULL
             AND password_temporary = ($2::text IS NULL)
             AND ($2 IS NULL OR password_hash = $2) FOR UPDATE",
        )
        .bind(user_id)
        .bind(verified_hash)
        .fetch_optional(&mut *tx)
        .await?;
        if user.is_none() {
            return Ok(PasswordChange::Refused);
        }
        let updated = sqlx::query(
            "UPDATE admin_users SET password_hash = $1, password_temporary = false
             WHERE id = $2 AND EXISTS (
                 SELECT 1 FROM admin_sessions WHERE admin_user_id = $2
                 AND token_hash = $3 AND expires_at > clock_timestamp() FOR SHARE
             )",
        )
        .bind(hash)
        .bind(user_id)
        .bind(current_hash.as_slice())
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(PasswordChange::Refused);
        }
        sqlx::query("DELETE FROM admin_sessions WHERE admin_user_id = $1 AND token_hash <> $2")
            .bind(user_id)
            .bind(current_hash.as_slice())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(PasswordChange::Changed)
    }

    pub async fn reset_password(
        pool: &PgPool,
        username: &str,
        new_password: String,
    ) -> Result<(), StoreError> {
        let username = normalize_username(username).map_err(|_| StoreError::InvalidUsername)?;
        PasswordPolicy::default().validate(&new_password)?;
        let hash = PasswordPool::new(1).hash(new_password).await?;
        let mut tx = lock_privileged(pool).await?;
        let id: Uuid = sqlx::query_scalar(
            "UPDATE admin_users SET password_hash = $2, password_temporary = false
             WHERE username = $1 AND disabled_at IS NULL RETURNING id",
        )
        .bind(username)
        .bind(hash)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        sqlx::query("DELETE FROM admin_sessions WHERE admin_user_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn logout(&self, headers: &HeaderMap) -> Result<HeaderMap, StoreError> {
        self.store
            .logout(headers, &self.cookie)
            .await
            .inspect_err(log)
    }
}

// Topcoat answers an unhandled error with a bare 500 and logs nothing.
fn log(err: &StoreError) {
    tracing::error!(error = %err, "user store failed");
}
