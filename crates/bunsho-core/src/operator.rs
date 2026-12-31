//! The operator: the one person who signs in to this Bunsho.

use makami::password::{PasswordPolicy, PasswordPool, normalize_username};
use makami::postgres::{AdminStore, StoreError};
use sqlx::PgPool;

const SINGLE_OPERATOR_INDEX: &str = "admin_users_one_operator_idx";

#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error("the operator `{0}` already exists")]
    AlreadyInitialized(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Check that no operator exists yet and normalize `username` before prompting for a password.
pub async fn check_can_init(pool: &PgPool, username: &str) -> Result<String, InitError> {
    let store = AdminStore::new(pool.clone());
    if let Some(existing) = store.list_admin_users().await?.into_iter().next() {
        return Err(InitError::AlreadyInitialized(existing.username));
    }
    normalize_username(username).map_err(|_| InitError::Store(StoreError::InvalidUsername))
}

/// Create the operator with a permanent password, unless one already exists.
///
/// Returns the username as stored: trimmed and in lowercase.
pub async fn init(pool: &PgPool, username: &str, password: &str) -> Result<String, InitError> {
    let username = check_can_init(pool, username).await?;
    let store = AdminStore::new(pool.clone());
    let created = store
        .seed_admin_user(
            &PasswordPool::new(1),
            &username,
            password,
            PasswordPolicy::default(),
        )
        .await;
    match created {
        Ok(Some(_)) => Ok(username),
        Ok(None) => Err(InitError::AlreadyInitialized(username)),
        Err(err) if is_single_operator_violation(&err) => {
            let existing = store
                .list_admin_users()
                .await?
                .into_iter()
                .next()
                .map_or(username, |user| user.username);
            Err(InitError::AlreadyInitialized(existing))
        }
        Err(err) => Err(err.into()),
    }
}

fn is_single_operator_violation(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Sqlx(sqlx::Error::Database(db_err))
            if db_err.is_unique_violation()
                && db_err.constraint() == Some(SINGLE_OPERATOR_INDEX)
    )
}
