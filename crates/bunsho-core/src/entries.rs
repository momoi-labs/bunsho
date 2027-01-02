mod links;
pub use links::{Link, LinkKind, add_link, list_links, remove_link};

use std::borrow::Cow;

use serde::{Deserialize, Serialize, Serializer};
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};

pub const MAX_SLUG_LEN: usize = 128;
const MAX_TAG_CHARS: usize = 64;
const MAX_TAGS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Deserialize, Serialize)]
#[sqlx(type_name = "entry_type", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum EntryType {
    Topic,
    Decision,
    Idea,
    Learning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Deserialize, Serialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, FromRow, Deserialize, Serialize)]
pub struct Fields {
    pub title: String,
    #[serde(default)]
    pub summary: String,
    pub content: String,
    #[serde(default)]
    pub rationale: String,
    pub status: Status,
    #[serde(default)]
    pub tags: Vec<String>,
    pub source_thread: Option<String>,
    pub skill_ref: Option<String>,
}

fn normalize_newlines(value: &str) -> Cow<'_, str> {
    if value.contains('\r') {
        Cow::Owned(value.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(value)
    }
}

impl Fields {
    fn text(&self) -> impl Iterator<Item = &String> {
        [&self.title, &self.summary, &self.content, &self.rationale]
            .into_iter()
            .chain(&self.tags)
            .chain(&self.source_thread)
            .chain(&self.skill_ref)
    }

    fn normalized(&self) -> Cow<'_, Self> {
        if !self.text().any(|s| s.contains('\r')) {
            return Cow::Borrowed(self);
        }
        let lf = |s: &String| normalize_newlines(s).into_owned();
        Cow::Owned(Self {
            title: lf(&self.title),
            summary: lf(&self.summary),
            content: lf(&self.content),
            rationale: lf(&self.rationale),
            status: self.status,
            tags: self.tags.iter().map(lf).collect(),
            source_thread: self.source_thread.as_ref().map(lf),
            skill_ref: self.skill_ref.as_ref().map(lf),
        })
    }

    fn validate_text(&self) -> Result<(), EntryError> {
        if self.tags.len() > MAX_TAGS
            || self
                .tags
                .iter()
                .any(|tag| tag.chars().count() > MAX_TAG_CHARS)
        {
            return Err(EntryError::InvalidTags);
        }
        for value in self.text() {
            validate_text(value)?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq, FromRow, Serialize)]
pub struct Entry {
    #[serde(serialize_with = "serialize_id")]
    pub id: Uuid,
    pub slug: String,
    pub entry_type: EntryType,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub fields: Fields,
    pub revision_no: i64,
    #[serde(serialize_with = "serialize_optional_id")]
    pub created_by: Option<Uuid>,
    #[serde(serialize_with = "serialize_time")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "serialize_time")]
    pub updated_at: DateTime<Utc>,
    #[serde(serialize_with = "serialize_optional_time")]
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, PartialEq, Eq, FromRow, Serialize)]
pub struct Revision {
    #[serde(serialize_with = "serialize_id")]
    pub entry_id: Uuid,
    pub revision_no: i64,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub fields: Fields,
    pub change_note: String,
    pub actor_label: String,
    #[serde(serialize_with = "serialize_time")]
    pub created_at: DateTime<Utc>,
}

pub(crate) fn serialize_id<S: Serializer>(id: &Uuid, s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(id)
}

fn serialize_optional_id<S: Serializer>(id: &Option<Uuid>, s: S) -> Result<S::Ok, S::Error> {
    id.map(|id| id.to_string()).serialize(s)
}

pub(crate) fn serialize_time<S: Serializer>(time: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&time.to_rfc3339())
}

fn serialize_optional_time<S: Serializer>(
    time: &Option<DateTime<Utc>>,
    s: S,
) -> Result<S::Ok, S::Error> {
    time.map(|t| t.to_rfc3339()).serialize(s)
}

#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    User(&'a str),
    Token { owner: &'a str, name: &'a str },
}

impl<'a> Actor<'a> {
    fn user_name(self) -> Option<&'a str> {
        match self {
            Self::User(name) => Some(name),
            Self::Token { .. } => None,
        }
    }

    fn label(self) -> String {
        match self {
            Self::User(username) => format!("user:{username}"),
            Self::Token { owner, name } => format!("token:{owner}/{name}"),
        }
    }
}

#[derive(Debug, Default)]
pub struct Filters<'a> {
    pub entry_type: Option<EntryType>,
    pub status: Option<Status>,
    pub tag: Option<&'a str>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
    pub include_archived: bool,
}

impl Filters<'_> {
    pub(crate) fn row_offset(&self) -> i64 {
        i64::from(self.offset.unwrap_or_default())
    }

    pub(crate) fn row_limit(&self) -> i64 {
        i64::from(self.limit.unwrap_or(50).min(200))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EntryError {
    #[error(
        "a slug must be at most {MAX_SLUG_LEN} characters and contain lowercase ASCII letters or digits separated by single hyphens. The slug 'new' is reserved"
    )]
    InvalidSlug,
    #[error("an entry can have at most {MAX_TAGS} tags of at most {MAX_TAG_CHARS} characters each")]
    InvalidTags,
    #[error("entry is too large to index")]
    TooLarge,
    #[error("text cannot contain a NUL byte")]
    InvalidText,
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
    #[error("an entry with this slug already exists")]
    SlugExists,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub(crate) fn validate_text(value: &str) -> Result<(), EntryError> {
    if value.contains('\0') {
        return Err(EntryError::InvalidText);
    }
    Ok(())
}

pub fn validate_slug(slug: &str) -> Result<(), EntryError> {
    if slug != "new"
        && slug.len() <= MAX_SLUG_LEN
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
    {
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
    validate_text(filters.tag.unwrap_or_default())?;
    Ok(sqlx::query_as(
        "SELECT * FROM entries
         WHERE ($5 OR archived_at IS NULL)
           AND ($1::entry_type IS NULL OR entry_type = $1)
           AND ($2::entry_status IS NULL OR status = $2)
           AND ($3::text IS NULL OR tags @> ARRAY[$3])
         ORDER BY updated_at DESC, id DESC LIMIT $4 OFFSET $6",
    )
    .bind(filters.entry_type)
    .bind(filters.status)
    .bind(filters.tag)
    .bind(filters.row_limit())
    .bind(filters.include_archived)
    .bind(filters.row_offset())
    .fetch_all(pool)
    .await?)
}

pub async fn count_entries(pool: &PgPool, filters: &Filters<'_>) -> Result<i64, EntryError> {
    validate_text(filters.tag.unwrap_or_default())?;
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM entries
         WHERE ($4 OR archived_at IS NULL)
           AND ($1::entry_type IS NULL OR entry_type = $1)
           AND ($2::entry_status IS NULL OR status = $2)
           AND ($3::text IS NULL OR tags @> ARRAY[$3])",
    )
    .bind(filters.entry_type)
    .bind(filters.status)
    .bind(filters.tag)
    .bind(filters.include_archived)
    .fetch_one(pool)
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

fn validate_change(slug: &str, actor: Actor<'_>, change_note: &str) -> Result<(), EntryError> {
    validate_slug(slug)?;
    match actor {
        Actor::User(username) => validate_text(username)?,
        Actor::Token { owner, name } => {
            validate_text(owner)?;
            validate_text(name)?;
        }
    }
    validate_text(change_note)
}

pub async fn upsert_entry(
    pool: &PgPool,
    slug: &str,
    entry_type: EntryType,
    fields: &Fields,
    actor: Actor<'_>,
    change_note: &str,
) -> Result<Entry, EntryError> {
    validate_change(slug, actor, change_note)?;
    let fields = fields.normalized();
    fields.validate_text()?;
    let mut tx = pool.begin().await?;
    let current = match lock_entry(&mut tx, slug).await {
        Err(EntryError::NotFound) => {
            validate_fields(entry_type, &fields)?;
            if let Some(created) = try_insert(&mut tx, slug, entry_type, &fields, actor).await? {
                return commit_revision(tx, created, actor, change_note).await;
            }
            lock_entry(&mut tx, slug).await?
        }
        result => result?,
    };
    if current.entry_type != entry_type {
        return Err(EntryError::TypeConflict);
    }
    validate_fields(entry_type, &fields)?;
    if current.fields.normalized() == fields {
        tx.commit().await?;
        return Ok(current);
    }
    let entry = replace_fields(&mut tx, current.id, &fields).await?;
    commit_revision(tx, entry, actor, change_note).await
}

pub async fn create_entry(
    pool: &PgPool,
    slug: &str,
    entry_type: EntryType,
    fields: &Fields,
    actor: Actor<'_>,
    change_note: &str,
) -> Result<Entry, EntryError> {
    validate_change(slug, actor, change_note)?;
    let fields = fields.normalized();
    fields.validate_text()?;
    validate_fields(entry_type, &fields)?;
    let mut tx = pool.begin().await?;
    let created = try_insert(&mut tx, slug, entry_type, &fields, actor)
        .await?
        .ok_or(EntryError::SlugExists)?;
    commit_revision(tx, created, actor, change_note).await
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

fn entry_write_error(err: sqlx::Error) -> EntryError {
    if let sqlx::Error::Database(db) = &err
        && db.code().as_deref() == Some("54000")
    {
        return EntryError::TooLarge;
    }
    EntryError::Database(err)
}

async fn try_insert(
    conn: &mut PgConnection,
    slug: &str,
    entry_type: EntryType,
    fields: &Fields,
    actor: Actor<'_>,
) -> Result<Option<Entry>, EntryError> {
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
    .bind(actor.user_name())
    .fetch_optional(conn)
    .await
    .map_err(entry_write_error)
}

async fn replace_fields(
    conn: &mut PgConnection,
    id: Uuid,
    fields: &Fields,
) -> Result<Entry, EntryError> {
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
    .map_err(entry_write_error)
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
    .bind(normalize_newlines(note).as_ref())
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

pub async fn unarchive_entry(pool: &PgPool, slug: &str) -> Result<Entry, EntryError> {
    validate_slug(slug)?;
    sqlx::query_as("UPDATE entries SET archived_at = NULL WHERE slug = $1 RETURNING *")
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .ok_or(EntryError::NotFound)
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
    validate_change(slug, actor, change_note)?;
    let mut tx = pool.begin().await?;
    let current = lock_entry(&mut tx, slug).await?;
    let previous = revision(&mut tx, current.id, number).await?;
    let fields = previous.fields.normalized();
    fields.validate_text()?;
    let restored = replace_fields(&mut tx, current.id, &fields).await?;
    commit_revision(tx, restored, actor, change_note).await
}
