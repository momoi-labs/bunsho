use std::fmt;

use makami::password::{
    PasswordError, PasswordPool, ValidationError, generate_temp_password, normalize_username,
};
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};

const PRIVILEGED_LOCK: &str = "SELECT pg_advisory_xact_lock(hashtext('bunsho:users:privileged'))";

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "user_role", rename_all = "lowercase")]
pub enum Role {
    Admin,
    Member,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserStatus {
    Active,
    Disabled,
}

#[derive(Debug, Default)]
pub struct UserFilter<'a> {
    pub q: Option<&'a str>,
    pub role: Option<Role>,
    pub status: Option<UserStatus>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, FromRow)]
pub struct UserSummary {
    pub id: Uuid,
    pub username: String,
    pub role: Role,
    pub password_temporary: bool,
    pub disabled_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub active_tokens: i64,
}

#[derive(Debug)]
pub struct UserPage {
    pub users: Vec<UserSummary>,
    pub total: i64,
}

#[derive(Debug, FromRow)]
pub struct UserDetail {
    #[sqlx(flatten)]
    pub user: UserSummary,
    pub active_sessions: i64,
    pub total_tokens: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum UserError {
    #[error("a live admin session is required")]
    Forbidden,
    #[error("cannot disable, demote or reset yourself")]
    SelfChange,
    #[error("cannot disable or demote the last active admin")]
    LastAdmin,
    #[error("user not found")]
    NotFound,
    #[error("user is disabled")]
    Disabled,
    #[error("username already in use")]
    DuplicateUsername,
    #[error(transparent)]
    Username(#[from] ValidationError),
    #[error(transparent)]
    Password(#[from] PasswordError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub struct TemporaryPassword(String);

impl TemporaryPassword {
    pub fn expose(&self) -> &str {
        &self.0
    }

    async fn generate(passwords: &PasswordPool) -> Result<(Self, String), PasswordError> {
        let secret = Self(generate_temp_password());
        let hash = passwords.hash(secret.0.clone()).await?;
        Ok((secret, hash))
    }
}

impl fmt::Debug for TemporaryPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug)]
pub struct CreatedUser {
    pub user: UserSummary,
    pub temporary_password: TemporaryPassword,
}

pub async fn list_users(pool: &PgPool, filter: &UserFilter<'_>) -> Result<UserPage, UserError> {
    let q = filter.q.unwrap_or_default().trim().to_ascii_lowercase();
    let active = filter.status.map(|status| status == UserStatus::Active);
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM admin_users
         WHERE strpos(username, $1) > 0 AND ($2::user_role IS NULL OR role = $2)
           AND ($3::boolean IS NULL OR (disabled_at IS NULL) = $3)",
    )
    .bind(&q)
    .bind(filter.role)
    .bind(active)
    .fetch_one(pool)
    .await?;
    let users = sqlx::query_as(
        "SELECT u.id, username, role, password_temporary, disabled_at, u.created_at,
                (SELECT count(*) FROM api_tokens WHERE operator_id = u.id
                 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > now())) AS active_tokens
         FROM admin_users u
         WHERE strpos(username, $1) > 0 AND ($2::user_role IS NULL OR role = $2)
           AND ($3::boolean IS NULL OR (disabled_at IS NULL) = $3)
         ORDER BY username LIMIT $4 OFFSET $5",
    )
    .bind(q)
    .bind(filter.role)
    .bind(active)
    .bind(i64::from(filter.limit.unwrap_or(50).min(200)))
    .bind(i64::from(filter.offset.unwrap_or_default()))
    .fetch_all(pool)
    .await?;
    Ok(UserPage { users, total })
}

pub async fn get_user(pool: &PgPool, id: Uuid) -> Result<UserDetail, UserError> {
    sqlx::query_as(
        "SELECT u.id, username, role, password_temporary, disabled_at, u.created_at,
                count(t.id) AS total_tokens,
                count(t.id) FILTER (WHERE revoked_at IS NULL AND
                    (expires_at IS NULL OR expires_at > now())) AS active_tokens,
                (SELECT count(*) FROM admin_sessions WHERE admin_user_id = u.id
                 AND expires_at > now()) AS active_sessions
         FROM admin_users u LEFT JOIN api_tokens t ON t.operator_id = u.id
         WHERE u.id = $1 GROUP BY u.id",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(UserError::NotFound)
}

pub async fn lock_privileged(pool: &PgPool) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query(PRIVILEGED_LOCK).execute(&mut *tx).await?;
    Ok(tx)
}

pub(crate) async fn admin_transaction(
    pool: &PgPool,
    actor_id: Uuid,
    actor_session_hash: &[u8],
) -> Result<Transaction<'static, Postgres>, UserError> {
    let mut tx = lock_privileged(pool).await?;
    sqlx::query(
        "SELECT u.id FROM admin_users u JOIN admin_sessions s ON s.admin_user_id = u.id
         WHERE u.id = $1 AND role = 'admin' AND disabled_at IS NULL AND password_temporary = false
           AND s.token_hash = $2 AND s.expires_at > clock_timestamp() FOR SHARE",
    )
    .bind(actor_id)
    .bind(actor_session_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(UserError::Forbidden)?;
    Ok(tx)
}

pub async fn create_user(
    pool: &PgPool,
    passwords: &PasswordPool,
    actor_id: Uuid,
    actor_session_hash: &[u8],
    raw_username: &str,
    role: Role,
) -> Result<CreatedUser, UserError> {
    let username = normalize_username(raw_username)?;
    let (temporary_password, hash) = TemporaryPassword::generate(passwords).await?;
    let mut tx = admin_transaction(pool, actor_id, actor_session_hash).await?;
    let user = sqlx::query_as(
        "INSERT INTO admin_users (username, password_hash, password_temporary, role)
         VALUES ($1, $2, true, $3) ON CONFLICT (username) DO NOTHING
         RETURNING id, username, role, password_temporary, disabled_at, created_at, 0::bigint AS active_tokens",
    )
    .bind(username)
    .bind(hash)
    .bind(role)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(UserError::DuplicateUsername)?;
    tx.commit().await?;
    Ok(CreatedUser {
        user,
        temporary_password,
    })
}

async fn lock_target(conn: &mut PgConnection, target_id: Uuid) -> Result<(Role, bool), UserError> {
    sqlx::query_as("SELECT role, disabled_at IS NULL FROM admin_users WHERE id = $1 FOR UPDATE")
        .bind(target_id)
        .fetch_optional(conn)
        .await?
        .ok_or(UserError::NotFound)
}

async fn guard_privileged(conn: &mut PgConnection, target_id: Uuid) -> Result<(), UserError> {
    let others: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM admin_users WHERE role = 'admin' AND disabled_at IS NULL AND id <> $1",
    )
    .bind(target_id)
    .fetch_one(conn)
    .await?;
    if others == 0 {
        return Err(UserError::LastAdmin);
    }
    Ok(())
}

pub async fn set_user_role(
    pool: &PgPool,
    actor_id: Uuid,
    actor_session_hash: &[u8],
    target_id: Uuid,
    new_role: Role,
) -> Result<(), UserError> {
    let mut tx = admin_transaction(pool, actor_id, actor_session_hash).await?;
    if target_id == actor_id && new_role != Role::Admin {
        return Err(UserError::SelfChange);
    }
    let (role, enabled) = lock_target(&mut tx, target_id).await?;
    if enabled && role == Role::Admin && new_role != Role::Admin {
        guard_privileged(&mut tx, target_id).await?;
    }
    sqlx::query("UPDATE admin_users SET role = $1 WHERE id = $2")
        .bind(new_role)
        .bind(target_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn disable_user(
    pool: &PgPool,
    actor_id: Uuid,
    actor_session_hash: &[u8],
    target_id: Uuid,
) -> Result<(), UserError> {
    let mut tx = admin_transaction(pool, actor_id, actor_session_hash).await?;
    if target_id == actor_id {
        return Err(UserError::SelfChange);
    }
    let (role, enabled) = lock_target(&mut tx, target_id).await?;
    if enabled && role == Role::Admin {
        guard_privileged(&mut tx, target_id).await?;
    }
    sqlx::query("UPDATE admin_users SET disabled_at = now() WHERE id = $1 AND disabled_at IS NULL")
        .bind(target_id)
        .execute(&mut *tx)
        .await?;
    delete_sessions(&mut tx, target_id).await?;
    sqlx::query(
        "UPDATE api_tokens SET revoked_at = now() WHERE operator_id = $1 AND revoked_at IS NULL",
    )
    .bind(target_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn enable_user(
    pool: &PgPool,
    actor_id: Uuid,
    actor_session_hash: &[u8],
    target_id: Uuid,
) -> Result<(), UserError> {
    let mut tx = admin_transaction(pool, actor_id, actor_session_hash).await?;
    sqlx::query("UPDATE admin_users SET disabled_at = NULL WHERE id = $1 RETURNING id")
        .bind(target_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(UserError::NotFound)?;
    tx.commit().await?;
    Ok(())
}

pub async fn reset_user_password(
    pool: &PgPool,
    passwords: &PasswordPool,
    actor_id: Uuid,
    actor_session_hash: &[u8],
    target_id: Uuid,
) -> Result<TemporaryPassword, UserError> {
    if target_id == actor_id {
        return Err(UserError::SelfChange);
    }
    let (temporary_password, hash) = TemporaryPassword::generate(passwords).await?;
    let mut tx = admin_transaction(pool, actor_id, actor_session_hash).await?;
    let (_, enabled) = lock_target(&mut tx, target_id).await?;
    if !enabled {
        return Err(UserError::Disabled);
    }
    sqlx::query(
        "UPDATE admin_users SET password_hash = $1, password_temporary = true
         WHERE id = $2 AND disabled_at IS NULL",
    )
    .bind(hash)
    .bind(target_id)
    .execute(&mut *tx)
    .await?;
    delete_sessions(&mut tx, target_id).await?;
    tx.commit().await?;
    Ok(temporary_password)
}

async fn delete_sessions(conn: &mut PgConnection, user_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM admin_sessions WHERE admin_user_id = $1")
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn a_disabled_admin_cannot_replace_the_last_active_admin(pool: PgPool) {
        let mut tx = lock_privileged(&pool).await.unwrap();
        let id = sqlx::query_scalar(
            "INSERT INTO admin_users (username, password_hash, role)
             VALUES ('first', 'unused', 'admin') RETURNING id",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO admin_users (username, password_hash, role, disabled_at)
             VALUES ('second', 'unused', 'admin', now())",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        assert!(matches!(
            guard_privileged(&mut tx, id).await,
            Err(UserError::LastAdmin)
        ));
    }
}
