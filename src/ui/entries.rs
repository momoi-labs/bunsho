use bunsho_core::entries::{EntryType, Filters, Status, list_entries};
use bunsho_core::search::search;
use serde::Serialize;
use sqlx::types::chrono::{DateTime, Utc};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::{href, page, query_params};
use topcoat::view::{View, component, view};

use super::detail::entry;
use super::editor::new_entry;
use super::shell::{Nav, console_shell};
use super::{
    ENTRY_TYPES, STATUSES, archived_badge, missing, operator, parse_status, parse_type, pool, slug,
    status_badge, status_label, status_value, timestamp, type_badge, type_label, type_value,
};

const PAGE_SIZE: u32 = 25;

#[query_params]
pub(super) struct ListQuery {
    q: Option<String>,
    entry_type: Option<String>,
    status: Option<String>,
    tag: Option<String>,
    include_archived: Option<String>,
    offset: Option<u32>,
}

#[derive(Serialize, Clone)]
struct PageLink {
    #[serde(skip_serializing_if = "String::is_empty")]
    q: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    entry_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    include_archived: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<u32>,
}

struct Row {
    slug: String,
    title: String,
    entry_type: EntryType,
    status: Status,
    tags: Vec<String>,
    snippet: Vec<(String, bool)>,
    revision_no: i64,
    updated_at: DateTime<Utc>,
    archived: bool,
}

fn text(value: Option<&String>) -> String {
    value.map(|v| v.trim().to_owned()).unwrap_or_default()
}

#[page("/")]
pub(crate) async fn home(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let pool = pool(cx);
    let query = query_params::<ListQuery>(cx).ok();
    let q = text(query.and_then(|q| q.q.as_ref()));
    let type_raw = text(query.and_then(|q| q.entry_type.as_ref()));
    let status_raw = text(query.and_then(|q| q.status.as_ref()));
    let tag = text(query.and_then(|q| q.tag.as_ref()));
    let include_archived = query.is_some_and(|q| q.include_archived.is_some());
    let offset = query.and_then(|q| q.offset).unwrap_or(0);
    let entry_type = parse_type(&type_raw);
    let status = parse_status(&status_raw);
    let filters = Filters {
        entry_type,
        status,
        tag: (!tag.is_empty()).then_some(tag.as_str()),
        limit: Some(PAGE_SIZE + 1),
        offset: Some(offset),
        include_archived,
    };
    let active = !q.is_empty()
        || entry_type.is_some()
        || status.is_some()
        || !tag.is_empty()
        || include_archived;
    let mut rows: Vec<Row> = if q.is_empty() {
        list_entries(pool, &filters)
            .await
            .map_err(missing)?
            .into_iter()
            .map(|e| Row {
                slug: e.slug,
                title: e.fields.title,
                entry_type: e.entry_type,
                status: e.fields.status,
                tags: e.fields.tags,
                snippet: Vec::new(),
                revision_no: e.revision_no,
                updated_at: e.updated_at,
                archived: e.archived_at.is_some(),
            })
            .collect()
    } else {
        search(pool, &q, &filters)
            .await
            .map_err(missing)?
            .into_iter()
            .map(|h| Row {
                slug: h.slug,
                title: h.title,
                entry_type: h.entry_type,
                status: h.status,
                tags: h.tags,
                snippet: h
                    .snippet_segments
                    .into_iter()
                    .map(|s| (s.text, s.highlighted))
                    .collect(),
                revision_no: h.revision_no,
                updated_at: h.updated_at,
                archived: false,
            })
            .collect()
    };
    let has_next = rows.len() > PAGE_SIZE as usize;
    rows.truncate(PAGE_SIZE as usize);
    let empty_database = !active
        && offset == 0
        && rows.is_empty()
        && list_entries(
            pool,
            &Filters {
                limit: Some(1),
                include_archived: true,
                ..Filters::default()
            },
        )
        .await
        .map_err(missing)?
        .is_empty();
    let link = PageLink {
        q: q.clone(),
        entry_type: entry_type.map(type_value).unwrap_or_default().to_owned(),
        status: status.map(status_value).unwrap_or_default().to_owned(),
        tag: tag.clone(),
        include_archived: include_archived.then_some("on"),
        offset: None,
    };
    let previous = (offset > 0).then(|| PageLink {
        offset: offset.checked_sub(PAGE_SIZE).filter(|o| *o > 0),
        ..link.clone()
    });
    let next = has_next.then(|| PageLink {
        offset: Some(offset + PAGE_SIZE),
        ..link.clone()
    });
    let searching = !q.is_empty();
    Ok(view! {
        console_shell(username: &operator.username, active: Nav::Entries, page_title: "Entries", wide: true,
            <div class="page-header" data-slot="page-header">
                <div class="page-header-row" data-slot="page-header-row">
                    <h1 class="t-h1" data-slot="page-header-title">"Entries"</h1>
                    <div class="page-header-actions" data-slot="page-header-actions">
                        <a href=(href!(new_entry)) class="btn btn-primary">"New entry"</a>
                    </div>
                </div>
            </div>
            if empty_database {
                <div class="card" data-slot="card">
                    <div class="card-body" data-slot="card-content">
                        <div class="empty hatch" data-slot="empty-state" data-variant="first-run">
                            <h2 class="t-h3" data-slot="empty-state-title">"No entries yet"</h2>
                            <p data-slot="empty-state-description">
                                "Topics, decisions, ideas and learnings will show up here."
                            </p>
                        </div>
                    </div>
                </div>
            } else {
                <div class="card list-card" data-slot="card">
                    <form class="list-filters" method="get" action=(href!(home)) role="search">
                        <div class="field list-filters-search">
                            <label for="q">"Search"</label>
                            <input id="q" name="q" type="search" class="input" value=(q.as_str()) placeholder="Search titles, rationale and content">
                        </div>
                        <div class="field">
                            <label for="entry_type">"Type"</label>
                            <select id="entry_type" name="entry_type" class="select">
                                <option value="">"Any type"</option>
                                for t in ENTRY_TYPES {
                                    <option value=(type_value(t)) selected=(entry_type == Some(t))>(type_label(t))</option>
                                }
                            </select>
                        </div>
                        <div class="field">
                            <label for="status">"Status"</label>
                            <select id="status" name="status" class="select">
                                <option value="">"Any status"</option>
                                for s in STATUSES {
                                    <option value=(status_value(s)) selected=(status == Some(s))>(status_label(s))</option>
                                }
                            </select>
                        </div>
                        <div class="field">
                            <label for="tag">"Tag"</label>
                            <input id="tag" name="tag" class="input" value=(tag.as_str())>
                        </div>
                        <label class="check list-filters-check">
                            <input type="checkbox" name="include_archived" value="on" checked=(include_archived)>
                            <span class="check-text">"Include archived"</span>
                        </label>
                        <div class="row list-filters-actions">
                            <button type="submit" class="btn btn-secondary">"Filter"</button>
                            if active {
                                <a href=(href!(home)) class="btn btn-ghost">"Clear"</a>
                            }
                        </div>
                    </form>
                    <div class="table-wrap" data-frame="none">
                        <div class="table-scroll">
                            <table class="table entries-table" data-density="compact">
                                <thead>
                                    <tr>
                                        <th scope="col">"Title"</th>
                                        <th scope="col">"Type"</th>
                                        <th scope="col">"Status"</th>
                                        <th scope="col">"Tags"</th>
                                        if searching {
                                            <th scope="col">"Snippet"</th>
                                        }
                                        <th scope="col">"Revision"</th>
                                        <th scope="col">"Updated"</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    if rows.is_empty() {
                                        <tr>
                                            <td colspan="7" class="muted">"No entries match your filters."</td>
                                        </tr>
                                    }
                                    for row in rows {
                                        entry_row(row: row, searching: searching)
                                    }
                                </tbody>
                            </table>
                        </div>
                    </div>
                    if previous.is_some() || next.is_some() {
                        <nav class="pagination list-pagination" aria-label="Pagination">
                            if let Some(previous) = previous {
                                <a class="btn btn-outline btn-sm" href=(href!(home).query(previous))>"Previous"</a>
                            }
                            if let Some(next) = next {
                                <a class="btn btn-outline btn-sm" href=(href!(home).query(next))>"Next"</a>
                            }
                        </nav>
                    }
                </div>
            }
        )
    })
}

#[component]
async fn entry_row(cx: &Cx, row: Row, searching: bool) -> Result<impl View> {
    let revision = format!("r{}", row.revision_no);
    let updated = timestamp(&row.updated_at);
    let tags = row.tags.join(", ");
    Ok(view! {
        <tr>
            <td class="entries-title">
                <a href=(href!(entry, slug: row.slug.as_str()))>(row.title)</a>
                <div class="t-metadata muted t-mono">(row.slug.as_str())
                    if row.archived {
                        " " archived_badge()
                    }
                </div>
            </td>
            <td>type_badge(entry_type: row.entry_type)</td>
            <td>status_badge(status: row.status)</td>
            <td class="t-metadata">(tags)</td>
            if searching {
                <td class="entries-snippet">
                    for (segment, highlighted) in row.snippet {
                        if highlighted {
                            <mark>(segment)</mark>
                        } else {
                            (segment)
                        }
                    }
                </td>
            }
            <td class="t-numeric">(revision)</td>
            <td class="t-metadata nowrap">(updated)</td>
        </tr>
    })
}
