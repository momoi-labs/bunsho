use super::{EntryError, entry_id, validate_slug};
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use sqlx::{FromRow, PgPool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "link_kind", rename_all = "snake_case")]
pub enum LinkKind {
    RelatesTo,
    Supersedes,
    OriginatedFrom,
    ImplementedBy,
}

#[derive(Debug, PartialEq, Eq, FromRow, Deserialize, Serialize)]
pub struct Link {
    pub from_slug: String,
    pub to_slug: String,
    pub kind: LinkKind,
}

async fn endpoints(pool: &PgPool, from: &str, to: &str) -> Result<(Uuid, Uuid), EntryError> {
    validate_slug(from)?;
    validate_slug(to)?;
    if from == to {
        return Err(EntryError::SelfLink);
    }
    sqlx::query_as(
        "SELECT a.id, b.id FROM entries a CROSS JOIN entries b WHERE a.slug = $1 AND b.slug = $2",
    )
    .bind(from)
    .bind(to)
    .fetch_optional(pool)
    .await?
    .ok_or(EntryError::NotFound)
}

pub async fn add_link(
    pool: &PgPool,
    from: &str,
    to: &str,
    kind: LinkKind,
) -> Result<(), EntryError> {
    let (source, target) = endpoints(pool, from, to).await?;
    let result = sqlx::query(
        "INSERT INTO entry_links (from_entry_id, to_entry_id, kind) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(source)
    .bind(target)
    .bind(kind)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(EntryError::LinkExists);
    }
    Ok(())
}

pub async fn remove_link(
    pool: &PgPool,
    from: &str,
    to: &str,
    kind: LinkKind,
) -> Result<(), EntryError> {
    let (source, target) = endpoints(pool, from, to).await?;
    let result = sqlx::query(
        "DELETE FROM entry_links WHERE from_entry_id = $1 AND to_entry_id = $2 AND kind = $3",
    )
    .bind(source)
    .bind(target)
    .bind(kind)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(EntryError::LinkNotFound);
    }
    Ok(())
}

pub async fn list_links(pool: &PgPool, slug: &str) -> Result<Vec<Link>, EntryError> {
    let id = entry_id(pool, slug).await?;
    Ok(sqlx::query_as(
        "SELECT a.slug AS from_slug, b.slug AS to_slug, l.kind
         FROM entry_links l
         JOIN entries a ON a.id = l.from_entry_id
         JOIN entries b ON b.id = l.to_entry_id
         WHERE l.from_entry_id = $1 OR l.to_entry_id = $1
         ORDER BY a.slug, b.slug, l.kind",
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}
