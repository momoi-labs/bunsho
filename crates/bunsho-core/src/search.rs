use crate::entries::{
    EntryError, EntryType, Filters, Status, serialize_id, serialize_time, validate_text,
};
use serde::Serialize;
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};

#[derive(Debug, FromRow, Serialize)]
pub struct Hit {
    #[serde(serialize_with = "serialize_id")]
    pub id: Uuid,
    pub slug: String,
    pub entry_type: EntryType,
    pub title: String,
    pub summary: String,
    pub status: Status,
    pub tags: Vec<String>,
    #[serde(serialize_with = "serialize_time")]
    pub updated_at: DateTime<Utc>,
    pub rank: f32,
    pub snippet: String,
}

pub async fn search(
    pool: &PgPool,
    query: &str,
    filters: &Filters<'_>,
) -> Result<Vec<Hit>, EntryError> {
    validate_text(query)?;
    validate_text(filters.tag.unwrap_or_default())?;
    let query = query.trim();
    if !query.chars().any(char::is_alphanumeric) {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "WITH ranked AS MATERIALIZED (
             SELECT id, updated_at, q,
                    ts_rank(search_doc, q)
                    + 0.25::real * similarity(title, $1)
                    + CASE WHEN tags @> ARRAY[$1] THEN 1::real ELSE 0::real END AS rank
             FROM entries, websearch_to_tsquery('simple', $1) AS q
             WHERE archived_at IS NULL
               AND (search_doc @@ q OR title % $1 OR tags @> ARRAY[$1])
               AND ($2::entry_type IS NULL OR entry_type = $2)
               AND ($3::entry_status IS NULL OR status = $3)
               AND ($4::text IS NULL OR tags @> ARRAY[$4])
             ORDER BY rank DESC, updated_at DESC, id DESC
             LIMIT $5 OFFSET $6
         )
         SELECT e.id, e.slug, e.entry_type, e.title, e.summary, e.status, e.tags, e.updated_at, r.rank,
                ts_headline('simple', concat_ws(' ', e.title, e.summary, e.rationale, e.content),
                            r.q, 'MaxFragments=2') AS snippet
         FROM ranked r JOIN entries e ON e.id = r.id
         ORDER BY r.rank DESC, r.updated_at DESC, r.id DESC",
    )
    .bind(query)
    .bind(filters.entry_type)
    .bind(filters.status)
    .bind(filters.tag)
    .bind(filters.row_limit())
    .bind(filters.row_offset())
    .fetch_all(pool)
    .await?)
}
