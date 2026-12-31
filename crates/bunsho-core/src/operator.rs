//! The operator: the one person who signs in to this Bunsho.

use makami::password::{
    PasswordError, PasswordPolicy, PasswordPool, ValidationError, normalize_username,
};
use sqlx::PgPool;

#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error("the operator `{0}` already exists")]
    AlreadyInitialized(String),
    #[error(transparent)]
    Username(#[from] ValidationError),
    #[error(transparent)]
    Password(#[from] PasswordError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Check that no operator exists yet and normalize `username` before prompting for a password.
pub async fn check_can_init(pool: &PgPool, username: &str) -> Result<String, InitError> {
    if let Some(existing) = sqlx::query_scalar("SELECT username FROM admin_users")
        .fetch_optional(pool)
        .await?
    {
        return Err(InitError::AlreadyInitialized(existing));
    }
    Ok(normalize_username(username)?)
}

/// Create the operator with a permanent password, unless one already exists.
///
/// Returns the username as stored: trimmed and in lowercase.
pub async fn init(pool: &PgPool, username: &str, password: &str) -> Result<String, InitError> {
    let username = check_can_init(pool, username).await?;
    PasswordPolicy::default().validate(password)?;
    let hash = PasswordPool::new(1).hash(password.to_owned()).await?;
    let result = sqlx::query(
        "INSERT INTO admin_users (username, password_hash) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(&username)
    .bind(hash)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        let existing = sqlx::query_scalar("SELECT username FROM admin_users")
            .fetch_one(pool)
            .await?;
        return Err(InitError::AlreadyInitialized(existing));
    }
    Ok(username)
}
