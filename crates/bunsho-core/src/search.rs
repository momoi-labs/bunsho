use crate::entries::{
    EntryError, EntryType, Filters, Status, serialize_id, serialize_time, validate_text,
};
use serde::Serialize;
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};

const START: char = '\u{e000}';
const STOP: char = '\u{e001}';

#[derive(Debug, PartialEq, Eq)]
pub struct SnippetSegment {
    pub text: String,
    pub highlighted: bool,
}

fn segments(headline: &str) -> Vec<SnippetSegment> {
    let plain = headline
        .replace(char::is_control, " ")
        .replace(['<', '>'], " ");
    let mut result = Vec::new();
    let mut highlighted = false;
    let mut start = 0;
    for (index, marker) in plain.match_indices([START, STOP]) {
        if marker.starts_with(START) == highlighted {
            return unhighlighted(&plain);
        }
        if start < index {
            result.push(SnippetSegment {
                text: plain[start..index].into(),
                highlighted,
            });
        }
        highlighted = !highlighted;
        start = index + marker.len();
    }
    if highlighted {
        return unhighlighted(&plain);
    }
    if start < plain.len() {
        result.push(SnippetSegment {
            text: plain[start..].into(),
            highlighted: false,
        });
    }
    result
}

fn unhighlighted(headline: &str) -> Vec<SnippetSegment> {
    vec![SnippetSegment {
        text: headline.replace([START, STOP], ""),
        highlighted: false,
    }]
}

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
    #[serde(skip)]
    pub revision_no: i64,
    #[serde(skip)]
    pub archived_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    #[sqlx(skip)]
    pub snippet_segments: Vec<SnippetSegment>,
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
    let mut hits = sqlx::query_as::<_, Hit>(
        "WITH ranked AS MATERIALIZED (
             SELECT id, updated_at, q,
                    ts_rank(search_doc, q)
                    + 0.25::real * similarity(title, $1)
                    + CASE WHEN tags @> ARRAY[$1] THEN 1::real ELSE 0::real END AS rank
             FROM entries, websearch_to_tsquery('simple', $1) AS q
             WHERE ($7 OR archived_at IS NULL)
               AND (search_doc @@ q OR title % $1 OR tags @> ARRAY[$1])
               AND ($2::entry_type IS NULL OR entry_type = $2)
               AND ($3::entry_status IS NULL OR status = $3)
               AND ($4::text IS NULL OR tags @> ARRAY[$4])
             ORDER BY rank DESC, updated_at DESC, id DESC
             LIMIT $5 OFFSET $6
         )
         SELECT e.id, e.slug, e.entry_type, e.title, e.summary, e.status, e.tags, e.updated_at,
                e.revision_no, e.archived_at, r.rank,
                ts_headline('simple',
                    translate(concat_ws(' ', e.title, e.summary, e.rationale, e.content), '\u{e000}\u{e001}', ''),
                    r.q, 'MaxFragments=2, StartSel=\u{e000}, StopSel=\u{e001}') AS snippet
         FROM ranked r JOIN entries e ON e.id = r.id
         ORDER BY r.rank DESC, r.updated_at DESC, r.id DESC",
    )
    .bind(query)
    .bind(filters.entry_type)
    .bind(filters.status)
    .bind(filters.tag)
    .bind(filters.row_limit())
    .bind(filters.row_offset())
    .bind(filters.include_archived)
    .fetch_all(pool)
    .await?;
    for hit in &mut hits {
        hit.snippet_segments = segments(&hit.snippet);
        hit.snippet = hit
            .snippet_segments
            .iter()
            .map(|s| s.text.as_str())
            .collect();
    }
    Ok(hits)
}

pub async fn count_hits(
    pool: &PgPool,
    query: &str,
    filters: &Filters<'_>,
) -> Result<i64, EntryError> {
    validate_text(query)?;
    validate_text(filters.tag.unwrap_or_default())?;
    let query = query.trim();
    if !query.chars().any(char::is_alphanumeric) {
        return Ok(0);
    }
    Ok(sqlx::query_scalar(
        "SELECT count(*)
         FROM entries, websearch_to_tsquery('simple', $1) AS q
         WHERE ($5 OR archived_at IS NULL)
           AND (search_doc @@ q OR title % $1 OR tags @> ARRAY[$1])
           AND ($2::entry_type IS NULL OR entry_type = $2)
           AND ($3::entry_status IS NULL OR status = $3)
           AND ($4::text IS NULL OR tags @> ARRAY[$4])",
    )
    .bind(query)
    .bind(filters.entry_type)
    .bind(filters.status)
    .bind(filters.tag)
    .bind(filters.include_archived)
    .fetch_one(pool)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_markers_fall_back_to_plain_text() {
        for markup in [
            "a\u{e000}b",
            "a\u{e001}b",
            "\u{e000}a\u{e000}b\u{e001}",
            "\u{e000}a\u{e001}b\u{e001}",
        ] {
            assert_eq!(
                segments(markup),
                [SnippetSegment {
                    text: "ab".into(),
                    highlighted: false
                }]
            );
        }
    }
}
