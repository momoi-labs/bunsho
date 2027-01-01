//! Operator sign-in over makami's staff store. No UI framework in here.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::HeaderMap;
use makami::cookie::{CookieError, SessionCookie};
use makami::password::{
    PasswordError, PasswordLimiter, PasswordPolicy, PasswordPool, normalize_username,
};
use makami::postgres::{AdminLoginOutcome, AdminStore, AdminUser, SessionRetention, StoreError};
use makami::token::hash_token;
use sqlx::{PgPool, types::Uuid};

const SESSION_TTL: Duration = Duration::from_hours(7 * 24);
// Argon2id checks that may run at once (~19 MiB each).
const PASSWORD_CHECKS: usize = 2;

pub enum Login {
    Accepted(HeaderMap),
    Refused,
    TryLater { seconds: u64 },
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

    pub async fn operator(&self, headers: &HeaderMap) -> Result<Option<AdminUser>, StoreError> {
        self.store
            .authenticate_session(headers, &self.cookie, None)
            .await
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
            Ok(AdminLoginOutcome::Authenticated { cookies, .. }) => Ok(Login::Accepted(cookies)),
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
        operator_id: Uuid,
        current_password: String,
        new_password: String,
        headers: &HeaderMap,
        client_ip: Option<IpAddr>,
    ) -> Result<PasswordChange, StoreError> {
        let Some(cookie) = self.cookie.extract(headers) else {
            return Ok(PasswordChange::Refused);
        };
        let current_hash = hash_token(&cookie.token);
        let credentials: Option<(String, String)> = sqlx::query_as(
            "SELECT u.username, u.password_hash FROM admin_users u
             JOIN admin_sessions s ON s.admin_user_id = u.id
             WHERE u.id = $1 AND u.disabled_at IS NULL
               AND s.token_hash = $2 AND s.expires_at > now()",
        )
        .bind(operator_id)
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
                Some(hash),
            )
            .await
            .map_err(|error| match error {
                PasswordError::RateLimited(limit) => StoreError::RateLimited(limit),
                other => StoreError::Password(other),
            })?;
        if !valid
            || self
                .operator(headers)
                .await?
                .is_none_or(|user| user.id != operator_id)
        {
            return Ok(PasswordChange::Refused);
        }
        self.store
            .set_password(
                &self.passwords,
                operator_id,
                new_password,
                PasswordPolicy::default(),
                SessionRetention::KeepOnly(current_hash),
            )
            .await?;
        Ok(PasswordChange::Changed)
    }

    pub async fn reset_password(
        pool: &PgPool,
        username: &str,
        new_password: String,
    ) -> Result<(), StoreError> {
        let username = normalize_username(username).map_err(|_| StoreError::InvalidUsername)?;
        let id = sqlx::query_scalar(
            "SELECT id FROM admin_users WHERE username = $1 AND disabled_at IS NULL",
        )
        .bind(username)
        .fetch_optional(pool)
        .await?
        .ok_or(StoreError::NotFound)?;
        AdminStore::new(pool.clone())
            .set_password(
                &PasswordPool::new(1),
                id,
                new_password,
                PasswordPolicy::default(),
                SessionRetention::RevokeAll,
            )
            .await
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
    tracing::error!(error = %err, "operator store failed");
}
