use std::io::{Cursor, Write};

use crate::entries::{Entry, EntryType, Status, validate_slug};
use futures_util::TryStreamExt;
use serde::Serialize;
use sqlx::PgPool;
use zip::{CompressionMethod, DateTime, ZipWriter, write::SimpleFileOptions};

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("entry slug is unsafe for export: {0:?}")]
    UnsafeSlug(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Yaml(#[from] serde_yaml_ng::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Serialize)]
struct Frontmatter<'a> {
    slug: &'a str,
    #[serde(rename = "type")]
    entry_type: EntryType,
    title: &'a str,
    status: Status,
    summary: &'a str,
    rationale: &'a str,
    tags: &'a [String],
    source_thread: Option<&'a str>,
    skill_ref: Option<&'a str>,
    revision_no: i64,
    created_at: String,
    updated_at: String,
}

fn path(entry: &Entry) -> Result<String, ExportError> {
    let folder = match entry.entry_type {
        EntryType::Topic => "topics",
        EntryType::Decision => "decisions",
        EntryType::Idea => "ideas",
        EntryType::Learning => "learnings",
    };
    validate_slug(&entry.slug).map_err(|_| ExportError::UnsafeSlug(entry.slug.clone()))?;
    Ok(format!("{folder}/{}.md", entry.slug))
}

pub async fn export_zip(pool: &PgPool) -> Result<Vec<u8>, ExportError> {
    let mut entries = sqlx::query_as::<_, Entry>(
        "SELECT id, slug, entry_type, status, title, summary, content, rationale, tags,
                source_thread, skill_ref, revision_no, created_by, created_at, updated_at, archived_at
         FROM entries WHERE archived_at IS NULL ORDER BY entry_type, slug COLLATE \"C\"",
    )
    .fetch(pool);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(DateTime::default());
    while let Some(entry) = entries.try_next().await? {
        zip.start_file(path(&entry)?, options)?;
        let fields = &entry.fields;
        let metadata = Frontmatter {
            slug: &entry.slug,
            entry_type: entry.entry_type,
            title: &fields.title,
            status: fields.status,
            summary: &fields.summary,
            rationale: &fields.rationale,
            tags: &fields.tags,
            source_thread: fields.source_thread.as_deref(),
            skill_ref: fields.skill_ref.as_deref(),
            revision_no: entry.revision_no,
            created_at: entry.created_at.to_rfc3339(),
            updated_at: entry.updated_at.to_rfc3339(),
        };
        zip.write_all(b"---\n")?;
        serde_yaml_ng::to_writer(&mut zip, &metadata)?;
        zip.write_all(b"---\n")?;
        zip.write_all(fields.content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
