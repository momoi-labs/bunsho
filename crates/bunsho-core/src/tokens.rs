use std::fmt;
use std::str::FromStr;

use crate::users::{UserError, admin_transaction};
use makami::password::normalize_username;
use makami::token::{hash_token, is_valid_token, new_token};
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};

const PREFIX: &str = "bnsh_";

pub const MAX_EXPIRES_DAYS: i32 = 3650;

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("no operator initialized, run `bunsho operator init <username>` first")]
    NoOperator,
    #[error("multiple users found, pass --user <username>")]
    UserRequired,
    #[error("unknown username")]
    UnknownUser,
    #[error("token owner must be active with a permanent password")]
    UnavailableOwner,
    #[error(transparent)]
    User(#[from] UserError),
    #[error("token name cannot be blank")]
    BlankName,
    #[error("token name already in use")]
    DuplicateName,
    #[error("expected one or both scopes: read, write")]
    InvalidScopes,
    #[error("expires-days must be between 1 and {MAX_EXPIRES_DAYS}")]
    InvalidExpiry,
    #[error("token not found or already revoked")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Scope {
    Read,
    Write,
}

impl FromStr for Scope {
    type Err = TokenError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            _ => Err(TokenError::InvalidScopes),
        }
    }
}

impl Scope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Debug, FromRow)]
pub struct TokenInfo {
    pub id: Uuid,
    pub name: String,
    pub scopes: Vec<Scope>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

pub struct TokenSecret(String);

impl TokenSecret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for TokenSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug)]
pub struct CreatedToken {
    pub info: TokenInfo,
    pub secret: TokenSecret,
}

#[derive(Debug, FromRow)]
pub struct VerifiedToken {
    pub owner_username: String,
    pub id: Uuid,
    pub name: String,
    pub scopes: Vec<Scope>,
}

impl VerifiedToken {
    pub fn allows(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }
}

pub async fn resolve_cli_user_id(
    pool: &PgPool,
    username: Option<&str>,
) -> Result<Uuid, TokenError> {
    if let Some(username) = username {
        let username = normalize_username(username).map_err(|_| TokenError::UnknownUser)?;
        return sqlx::query_scalar("SELECT id FROM admin_users WHERE username = $1")
            .bind(username)
            .fetch_optional(pool)
            .await?
            .ok_or(TokenError::UnknownUser);
    }
    let ids = sqlx::query_scalar("SELECT id FROM admin_users LIMIT 2")
        .fetch_all(pool)
        .await?;
    match ids.as_slice() {
        [] => Err(TokenError::NoOperator),
        [id] => Ok(*id),
        _ => Err(TokenError::UserRequired),
    }
}

pub async fn create_token(
    pool: &PgPool,
    name: &str,
    scopes: &[Scope],
    expires_days: Option<i32>,
) -> Result<String, TokenError> {
    let created = create_token_for(
        pool,
        resolve_cli_user_id(pool, None).await?,
        name,
        scopes,
        expires_days,
    )
    .await?;
    Ok(created.secret.0)
}

pub async fn create_token_for(
    pool: &PgPool,
    operator_id: Uuid,
    name: &str,
    scopes: &[Scope],
    expires_days: Option<i32>,
) -> Result<CreatedToken, TokenError> {
    if name.trim().is_empty() {
        return Err(TokenError::BlankName);
    }
    if scopes.is_empty() {
        return Err(TokenError::InvalidScopes);
    }
    if expires_days.is_some_and(|days| !(1..=MAX_EXPIRES_DAYS).contains(&days)) {
        return Err(TokenError::InvalidExpiry);
    }
    let secret = TokenSecret(format!("{PREFIX}{}", new_token()));
    let mut tx = pool.begin().await?;
    sqlx::query(
        "SELECT id FROM admin_users WHERE id = $1 AND disabled_at IS NULL
         AND password_temporary = false FOR SHARE",
    )
    .bind(operator_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TokenError::UnavailableOwner)?;
    let info = sqlx::query_as(
        "INSERT INTO api_tokens (operator_id, name, token_hash, scopes, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(days => $5))
         ON CONFLICT (operator_id, name) WHERE revoked_at IS NULL DO NOTHING
         RETURNING id, name, scopes, created_at, last_used_at, expires_at, revoked_at",
    )
    .bind(operator_id)
    .bind(name)
    .bind(hash_token(secret.expose()).as_slice())
    .bind(scopes)
    .bind(expires_days)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TokenError::DuplicateName)?;
    tx.commit().await?;
    Ok(CreatedToken { info, secret })
}

pub async fn list_tokens(pool: &PgPool) -> Result<Vec<TokenInfo>, TokenError> {
    list_tokens_for(pool, resolve_cli_user_id(pool, None).await?).await
}

pub async fn list_tokens_for(
    pool: &PgPool,
    operator_id: Uuid,
) -> Result<Vec<TokenInfo>, TokenError> {
    Ok(sqlx::query_as(
        "SELECT id, name, scopes, created_at, last_used_at, expires_at, revoked_at
         FROM api_tokens WHERE operator_id = $1 ORDER BY created_at, id",
    )
    .bind(operator_id)
    .fetch_all(pool)
    .await?)
}

pub async fn revoke_token(pool: &PgPool, name_or_id: &str) -> Result<(), TokenError> {
    revoke_token_for(pool, resolve_cli_user_id(pool, None).await?, name_or_id).await
}

pub async fn revoke_token_for(
    pool: &PgPool,
    operator_id: Uuid,
    name_or_id: &str,
) -> Result<(), TokenError> {
    let result = sqlx::query(
        "UPDATE api_tokens SET revoked_at = now()
         WHERE revoked_at IS NULL AND operator_id = $1 AND id = (
             SELECT id FROM api_tokens
             WHERE operator_id = $1 AND revoked_at IS NULL AND (id = $2 OR name = $3)
             ORDER BY (id = $2) DESC LIMIT 1
         )",
    )
    .bind(operator_id)
    .bind(Uuid::parse_str(name_or_id).ok())
    .bind(name_or_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(TokenError::NotFound);
    }
    Ok(())
}

pub async fn verify_token(pool: &PgPool, raw: &str) -> Result<Option<VerifiedToken>, TokenError> {
    if !raw.strip_prefix(PREFIX).is_some_and(is_valid_token) {
        return Ok(None);
    }
    Ok(sqlx::query_as(
        "WITH valid AS (
             SELECT t.id, t.name, t.scopes, u.username AS owner_username FROM api_tokens t
             JOIN admin_users u ON u.id = t.operator_id
             WHERE u.disabled_at IS NULL AND u.password_temporary = false AND t.token_hash = $1 AND t.revoked_at IS NULL
               AND (t.expires_at IS NULL OR t.expires_at > now())
         ), touched AS (
             UPDATE api_tokens SET last_used_at = now()
             WHERE id IN (SELECT id FROM valid)
               AND (last_used_at IS NULL OR last_used_at < now() - interval '5 minutes')
         )
         SELECT id, name, scopes, owner_username FROM valid",
    )
    .bind(hash_token(raw).as_slice())
    .fetch_optional(pool)
    .await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenStatus {
    Active,
    Expired,
    Revoked,
}

#[derive(Debug, Default)]
pub struct TokenFilter {
    pub user_id: Option<Uuid>,
    pub status: Option<TokenStatus>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, FromRow)]
pub struct OwnedToken {
    pub user_id: Uuid,
    pub username: String,
    #[sqlx(flatten)]
    pub info: TokenInfo,
}

pub async fn list_all_tokens(
    pool: &PgPool,
    filter: &TokenFilter,
) -> Result<Vec<OwnedToken>, TokenError> {
    let status = filter.status.map(|s| match s {
        TokenStatus::Active => "active",
        TokenStatus::Expired => "expired",
        TokenStatus::Revoked => "revoked",
    });
    Ok(sqlx::query_as(
        "SELECT u.id AS user_id, u.username, t.id, t.name, t.scopes,
                t.created_at, t.last_used_at, t.expires_at, t.revoked_at
         FROM api_tokens t JOIN admin_users u ON u.id = t.operator_id
         WHERE ($1::uuid IS NULL OR u.id = $1)
           AND ($2::text IS NULL OR $2 = CASE
             WHEN t.revoked_at IS NOT NULL THEN 'revoked'
             WHEN t.expires_at <= now() THEN 'expired'
             ELSE 'active' END)
         ORDER BY t.created_at DESC, t.id DESC LIMIT $3 OFFSET $4",
    )
    .bind(filter.user_id)
    .bind(status)
    .bind(i64::from(filter.limit.unwrap_or(50).min(200)))
    .bind(i64::from(filter.offset.unwrap_or_default()))
    .fetch_all(pool)
    .await?)
}

pub async fn admin_revoke_token_by_id(
    pool: &PgPool,
    actor_id: Uuid,
    actor_session_hash: &[u8],
    token_id: Uuid,
) -> Result<(), TokenError> {
    let mut tx = admin_transaction(pool, actor_id, actor_session_hash).await?;
    sqlx::query("UPDATE api_tokens SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL RETURNING id")
        .bind(token_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(TokenError::NotFound)?;
    tx.commit().await?;
    Ok(())
}
