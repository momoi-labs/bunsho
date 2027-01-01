use std::str::FromStr;

use makami::token::{hash_token, is_valid_token, new_token};
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};

const PREFIX: &str = "bnsh_";

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("no operator initialized, run `bunsho operator init <username>` first")]
    NoOperator,
    #[error("token name cannot be blank")]
    BlankName,
    #[error("token name already in use")]
    DuplicateName,
    #[error("expected one or both scopes: read, write")]
    InvalidScopes,
    #[error("expires-days must be positive")]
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

#[derive(Debug, FromRow)]
pub struct VerifiedToken {
    pub id: Uuid,
    pub name: String,
    pub scopes: Vec<Scope>,
}

impl VerifiedToken {
    pub fn allows(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }
}

async fn operator_id(pool: &PgPool) -> Result<Uuid, TokenError> {
    sqlx::query_scalar("SELECT id FROM admin_users")
        .fetch_optional(pool)
        .await?
        .ok_or(TokenError::NoOperator)
}

pub async fn create_token(
    pool: &PgPool,
    name: &str,
    scopes: &[Scope],
    expires_days: Option<i32>,
) -> Result<String, TokenError> {
    if name.trim().is_empty() {
        return Err(TokenError::BlankName);
    }
    if scopes.is_empty() {
        return Err(TokenError::InvalidScopes);
    }
    if expires_days.is_some_and(|days| days <= 0) {
        return Err(TokenError::InvalidExpiry);
    }
    let operator = operator_id(pool).await?;
    let raw = format!("{PREFIX}{}", new_token());
    let result = sqlx::query(
        "INSERT INTO api_tokens (operator_id, name, token_hash, scopes, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(days => $5))
         ON CONFLICT (operator_id, name) DO NOTHING",
    )
    .bind(operator)
    .bind(name)
    .bind(hash_token(&raw).as_slice())
    .bind(scopes)
    .bind(expires_days)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(TokenError::DuplicateName);
    }
    Ok(raw)
}

pub async fn list_tokens(pool: &PgPool) -> Result<Vec<TokenInfo>, TokenError> {
    let operator = operator_id(pool).await?;
    Ok(sqlx::query_as(
        "SELECT id, name, scopes, created_at, last_used_at, expires_at, revoked_at
         FROM api_tokens WHERE operator_id = $1 ORDER BY created_at, id",
    )
    .bind(operator)
    .fetch_all(pool)
    .await?)
}

pub async fn revoke_token(pool: &PgPool, name_or_id: &str) -> Result<(), TokenError> {
    let operator = operator_id(pool).await?;
    let result = sqlx::query(
        "UPDATE api_tokens SET revoked_at = now()
         WHERE revoked_at IS NULL AND id = (
             SELECT id FROM api_tokens
             WHERE operator_id = $1 AND (id = $2 OR name = $3)
             ORDER BY (id = $2) DESC LIMIT 1
         )",
    )
    .bind(operator)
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
             SELECT t.id, t.name, t.scopes FROM api_tokens t
             JOIN admin_users u ON u.id = t.operator_id
             WHERE u.disabled_at IS NULL AND t.token_hash = $1 AND t.revoked_at IS NULL
               AND (t.expires_at IS NULL OR t.expires_at > now())
         ), touched AS (
             UPDATE api_tokens SET last_used_at = now()
             WHERE id IN (SELECT id FROM valid)
               AND (last_used_at IS NULL OR last_used_at < now() - interval '5 minutes')
         )
         SELECT id, name, scopes FROM valid",
    )
    .bind(hash_token(raw).as_slice())
    .fetch_optional(pool)
    .await?)
}
