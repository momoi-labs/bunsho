mod links;
pub use links::{Link, LinkKind, add_link, list_links, remove_link};

use serde::Serialize;
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize)]
#[sqlx(type_name = "entry_type", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum EntryType {
    Topic,
    Decision,
    Idea,
    Learning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize)]
#[sqlx(type_name = "entry_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Spark,
    Testing,
    Active,
    Validated,
    Superseded,
    Killed,
}

#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Fields {
    pub title: String,
    pub summary: String,
    pub content: String,
    pub rationale: String,
    pub status: Status,
    pub tags: Vec<String>,
    pub source_thread: Option<String>,
    pub skill_ref: Option<String>,
}

#[derive(Debug, PartialEq, Eq, FromRow)]
pub struct Entry {
    pub id: Uuid,
    pub slug: String,
    pub entry_type: EntryType,
    #[sqlx(flatten)]
    pub fields: Fields,
    pub revision_no: i64,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, PartialEq, Eq, FromRow)]
pub struct Revision {
    pub entry_id: Uuid,
    pub revision_no: i64,
    #[sqlx(flatten)]
    pub fields: Fields,
    pub change_note: String,
    pub actor_label: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    Operator(&'a str),
    Token(&'a str),
}

impl Actor<'_> {
    fn label(self) -> String {
        match self {
            Self::Operator(username) => format!("operator:{username}"),
            Self::Token(name) => format!("token:{name}"),
        }
    }
}

#[derive(Debug, Default)]
pub struct Filters<'a> {
    pub entry_type: Option<EntryType>,
    pub status: Option<Status>,
    pub tag: Option<&'a str>,
    pub limit: Option<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum EntryError {
    #[error("a slug must contain lowercase ASCII letters or digits separated by single hyphens")]
    InvalidSlug,
    #[error("entry title is blank")]
    BlankTitle,
    #[error("an idea must be spark, testing, validated or killed")]
    InvalidIdeaStatus,
    #[error("entry not found")]
    NotFound,
    #[error("entry type cannot change")]
    TypeConflict,
    #[error("entry is archived")]
    ArchivedConflict,
    #[error("revision not found")]
    RevisionNotFound,
    #[error("an entry cannot link to itself")]
    SelfLink,
    #[error("link already exists")]
    LinkExists,
    #[error("link not found")]
    LinkNotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub fn validate_slug(slug: &str) -> Result<(), EntryError> {
    if slug.split('-').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }) {
        Ok(())
    } else {
        Err(EntryError::InvalidSlug)
    }
}

pub async fn get_entry(pool: &PgPool, slug: &str) -> Result<Entry, EntryError> {
    validate_slug(slug)?;
    sqlx::query_as("SELECT * FROM entries WHERE slug = $1")
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .ok_or(EntryError::NotFound)
}

pub async fn list_entries(pool: &PgPool, filters: &Filters<'_>) -> Result<Vec<Entry>, EntryError> {
    Ok(sqlx::query_as(
        "SELECT * FROM entries
         WHERE archived_at IS NULL
           AND ($1::entry_type IS NULL OR entry_type = $1)
           AND ($2::entry_status IS NULL OR status = $2)
           AND ($3::text IS NULL OR tags @> ARRAY[$3])
         ORDER BY updated_at DESC, id DESC LIMIT $4",
    )
    .bind(filters.entry_type)
    .bind(filters.status)
    .bind(filters.tag)
    .bind(filters.limit.map(i64::from))
    .fetch_all(pool)
    .await?)
}

async fn lock_entry(conn: &mut PgConnection, slug: &str) -> Result<Entry, EntryError> {
    let entry: Entry = sqlx::query_as("SELECT * FROM entries WHERE slug = $1 FOR UPDATE")
        .bind(slug)
        .fetch_optional(conn)
        .await?
        .ok_or(EntryError::NotFound)?;
    if entry.archived_at.is_some() {
        return Err(EntryError::ArchivedConflict);
    }
    Ok(entry)
}

pub async fn upsert_entry(
    pool: &PgPool,
    slug: &str,
    entry_type: EntryType,
    fields: &Fields,
    actor: Actor<'_>,
    change_note: &str,
) -> Result<Entry, EntryError> {
    validate_slug(slug)?;
    let mut tx = pool.begin().await?;
    let current = match lock_entry(&mut tx, slug).await {
        Err(EntryError::NotFound) => {
            validate_fields(entry_type, fields)?;
            if let Some(created) = try_insert(&mut tx, slug, entry_type, fields, actor).await? {
                return commit_revision(tx, created, actor, change_note).await;
            }
            lock_entry(&mut tx, slug).await?
        }
        result => result?,
    };
    if current.entry_type != entry_type {
        return Err(EntryError::TypeConflict);
    }
    validate_fields(entry_type, fields)?;
    if current.fields == *fields {
        tx.commit().await?;
        return Ok(current);
    }
    let entry = replace_fields(&mut tx, current.id, fields).await?;
    commit_revision(tx, entry, actor, change_note).await
}

fn validate_fields(entry_type: EntryType, fields: &Fields) -> Result<(), EntryError> {
    if fields.title.trim().is_empty() {
        return Err(EntryError::BlankTitle);
    }
    if entry_type == EntryType::Idea && matches!(fields.status, Status::Active | Status::Superseded)
    {
        return Err(EntryError::InvalidIdeaStatus);
    }
    Ok(())
}

async fn try_insert(
    conn: &mut PgConnection,
    slug: &str,
    entry_type: EntryType,
    fields: &Fields,
    actor: Actor<'_>,
) -> Result<Option<Entry>, sqlx::Error> {
    let username = match actor {
        Actor::Operator(name) => Some(name),
        Actor::Token(_) => None,
    };
    sqlx::query_as(
        "INSERT INTO entries (slug, entry_type, title, summary, content, rationale, status,
                              tags, source_thread, skill_ref, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, (SELECT id FROM admin_users WHERE username = $11))
         ON CONFLICT (slug) DO NOTHING RETURNING *",
    )
    .bind(slug)
    .bind(entry_type)
    .bind(&fields.title)
    .bind(&fields.summary)
    .bind(&fields.content)
    .bind(&fields.rationale)
    .bind(fields.status)
    .bind(&fields.tags)
    .bind(&fields.source_thread)
    .bind(&fields.skill_ref)
    .bind(username)
    .fetch_optional(conn)
    .await
}

async fn replace_fields(
    conn: &mut PgConnection,
    id: Uuid,
    fields: &Fields,
) -> Result<Entry, sqlx::Error> {
    sqlx::query_as(
        "UPDATE entries SET title = $2, summary = $3, content = $4, rationale = $5,
                status = $6, tags = $7, source_thread = $8, skill_ref = $9,
                revision_no = revision_no + 1, updated_at = clock_timestamp()
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(&fields.title)
    .bind(&fields.summary)
    .bind(&fields.content)
    .bind(&fields.rationale)
    .bind(fields.status)
    .bind(&fields.tags)
    .bind(&fields.source_thread)
    .bind(&fields.skill_ref)
    .fetch_one(conn)
    .await
}

async fn commit_revision(
    mut tx: Transaction<'_, Postgres>,
    entry: Entry,
    actor: Actor<'_>,
    note: &str,
) -> Result<Entry, EntryError> {
    sqlx::query(
        "INSERT INTO entry_revisions (entry_id, revision_no, title, summary, content, rationale,
                                      status, tags, source_thread, skill_ref, actor_label, change_note, created_at)
         SELECT id, revision_no, title, summary, content, rationale,
                status, tags, source_thread, skill_ref, $2, $3, updated_at
         FROM entries WHERE id = $1",
    )
    .bind(entry.id)
    .bind(actor.label())
    .bind(note)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(entry)
}

pub async fn archive_entry(pool: &PgPool, slug: &str) -> Result<(), EntryError> {
    validate_slug(slug)?;
    let mut tx = pool.begin().await?;
    let entry = lock_entry(&mut tx, slug).await?;
    sqlx::query("UPDATE entries SET archived_at = now() WHERE id = $1")
        .bind(entry.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn entry_id(pool: &PgPool, slug: &str) -> Result<Uuid, EntryError> {
    validate_slug(slug)?;
    sqlx::query_scalar("SELECT id FROM entries WHERE slug = $1")
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .ok_or(EntryError::NotFound)
}

pub async fn list_revisions(pool: &PgPool, slug: &str) -> Result<Vec<Revision>, EntryError> {
    let id = entry_id(pool, slug).await?;
    Ok(sqlx::query_as(
        "SELECT * FROM entry_revisions WHERE entry_id = $1 ORDER BY revision_no DESC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

pub async fn get_revision(pool: &PgPool, slug: &str, number: i64) -> Result<Revision, EntryError> {
    let id = entry_id(pool, slug).await?;
    revision(&mut *pool.acquire().await?, id, number).await
}

async fn revision(conn: &mut PgConnection, id: Uuid, number: i64) -> Result<Revision, EntryError> {
    sqlx::query_as("SELECT * FROM entry_revisions WHERE entry_id = $1 AND revision_no = $2")
        .bind(id)
        .bind(number)
        .fetch_optional(conn)
        .await?
        .ok_or(EntryError::RevisionNotFound)
}

pub async fn restore_revision(
    pool: &PgPool,
    slug: &str,
    number: i64,
    actor: Actor<'_>,
    change_note: &str,
) -> Result<Entry, EntryError> {
    validate_slug(slug)?;
    let mut tx = pool.begin().await?;
    let current = lock_entry(&mut tx, slug).await?;
    let previous = revision(&mut tx, current.id, number).await?;
    let restored = replace_fields(&mut tx, current.id, &previous.fields).await?;
    commit_revision(tx, restored, actor, change_note).await
}
