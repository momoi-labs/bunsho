//! Operator sign-in over makami's staff store. No UI framework in here.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::HeaderMap;
use makami::cookie::{CookieError, SessionCookie};
use makami::password::{PasswordError, PasswordLimiter, PasswordPool, normalize_username};
use makami::postgres::{AdminLoginOutcome, AdminStore, AdminUser, StoreError};
use sqlx::PgPool;

const SESSION_TTL: Duration = Duration::from_hours(7 * 24);
// Argon2id checks that may run at once (~19 MiB each).
const PASSWORD_CHECKS: usize = 2;

pub enum Login {
    Accepted(HeaderMap),
    Refused,
    TryLater { seconds: u64 },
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
