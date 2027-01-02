use crate::users::lock_privileged;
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
    let mut tx = lock_privileged(pool).await?;
    if let Some(existing) =
        sqlx::query_scalar("SELECT username FROM admin_users ORDER BY id LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?
    {
        return Err(InitError::AlreadyInitialized(existing));
    }
    tx.commit().await?;
    Ok(normalize_username(username)?)
}

/// Create the operator with a permanent password, unless one already exists.
///
/// Returns the username as stored: trimmed and in lowercase.
pub async fn init(pool: &PgPool, username: &str, password: &str) -> Result<String, InitError> {
    let username = normalize_username(username)?;
    PasswordPolicy::default().validate(password)?;
    let hash = PasswordPool::new(1).hash(password.to_owned()).await?;
    let mut tx = lock_privileged(pool).await?;
    let result = sqlx::query(
        "INSERT INTO admin_users (username, password_hash, role)
         SELECT $1, $2, 'admin' WHERE NOT EXISTS (SELECT 1 FROM admin_users)",
    )
    .bind(&username)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        let existing = sqlx::query_scalar("SELECT username FROM admin_users ORDER BY id LIMIT 1")
            .fetch_one(&mut *tx)
            .await?;
        return Err(InitError::AlreadyInitialized(existing));
    }
    tx.commit().await?;
    Ok(username)
}
