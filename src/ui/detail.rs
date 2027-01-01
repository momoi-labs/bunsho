use bunsho_core::diff::{Diff, Line, compare};
use bunsho_core::entries;
use bunsho_core::entries::{
    Actor, Entry, LinkKind, Revision, archive_entry, get_entry, list_links, list_revisions,
    restore_revision, unarchive_entry,
};
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::{StatusCode, href, page, path_param, query_params, route};
use topcoat::view::{View, component, view};

use super::editor::edit_entry;
use super::shell::{Nav, console_shell};
use super::{
    alert, archived_badge, entry_error_message, missing, operator, pool, slug, status_badge,
    status_label, timestamp, type_badge,
};

path_param!(rev: i64 else not_found);

const LINK_KINDS: [(LinkKind, &str, &str); 4] = [
    (LinkKind::RelatesTo, "relates_to", "Relates to"),
    (LinkKind::Supersedes, "supersedes", "Supersedes"),
    (
        LinkKind::OriginatedFrom,
        "originated_from",
        "Originated from",
    ),
    (LinkKind::ImplementedBy, "implemented_by", "Implemented by"),
];

fn link_value(kind: LinkKind) -> &'static str {
    LINK_KINDS.iter().find(|k| k.0 == kind).map_or("", |k| k.1)
}

fn link_label(kind: LinkKind) -> &'static str {
    LINK_KINDS.iter().find(|k| k.0 == kind).map_or("", |k| k.2)
}

fn parse_link(value: &str) -> Option<LinkKind> {
    LINK_KINDS.iter().find(|k| k.1 == value).map(|k| k.0)
}

#[query_params]
pub(super) struct DetailQuery {
    tab: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
}

#[page("/entries/{slug}")]
pub(crate) async fn entry(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    let query = query_params::<DetailQuery>(cx).ok();
    let history = query
        .is_some_and(|q| q.tab.as_deref() == Some("history") || q.from.is_some() || q.to.is_some());
    let from = query.and_then(|q| q.from);
    let to = query.and_then(|q| q.to);
    let title = current.fields.title.clone();
    Ok(view! {
        console_shell(username: &operator.username, active: Nav::Entries, page_title: &title, wide: true,
            entry_view(current: current, history: history, from: from, to: to, link_error: None)
        )
    })
}

#[component]
async fn entry_view(
    cx: &Cx,
    current: Entry,
    history: bool,
    from: Option<i64>,
    to: Option<i64>,
    link_error: Option<String>,
) -> Result<impl View> {
    let archived = current.archived_at.is_some();
    let slug_value = current.slug.clone();
    let content_href = format!(
        "{}?tab=content",
        href!(entry, slug: slug_value.as_str()).resolve(cx)
    );
    let history_href = format!(
        "{}?tab=history",
        href!(entry, slug: slug_value.as_str()).resolve(cx)
    );
    let revision = format!("r{}", current.revision_no);
    let updated = timestamp(&current.updated_at);
    let tags = current.fields.tags.join(", ");
    Ok(view! {
        <div class="page-header" data-slot="page-header">
            <div class="page-header-row" data-slot="page-header-row">
                <h1 class="t-h1" data-slot="page-header-title">(current.fields.title.as_str())</h1>
                if !archived {
                    <div class="page-header-actions" data-slot="page-header-actions">
                        <a href=(href!(edit_entry, slug: slug_value.as_str())) class="btn btn-primary">"Edit"</a>
                    </div>
                }
            </div>
        </div>
        <dl class="entry-meta">
            <div><dt>"Type"</dt><dd>type_badge(entry_type: current.entry_type)</dd></div>
            <div><dt>"Status"</dt><dd>status_badge(status: current.fields.status)
                if archived { " " archived_badge() }
            </dd></div>
            <div><dt>"Slug"</dt><dd class="t-mono">(slug_value.as_str())</dd></div>
            <div><dt>"Revision"</dt><dd class="t-numeric">(revision)</dd></div>
            if !tags.is_empty() {
                <div><dt>"Tags"</dt><dd>(tags)</dd></div>
            }
            <div><dt>"Updated"</dt><dd>(updated)</dd></div>
            if let Some(source) = current.fields.source_thread.as_deref() {
                <div><dt>"Source thread"</dt><dd>reference(value: source)</dd></div>
            }
            if let Some(skill) = current.fields.skill_ref.as_deref() {
                <div><dt>"Skill reference"</dt><dd>reference(value: skill)</dd></div>
            }
        </dl>
        <div class="card detail-tabs" data-slot="card">
            <div class="tabs" role="tablist" data-slot="tabs-list">
                <a href=(content_href) role="tab" aria-selected=(if history { "false" } else { "true" })
                    if !history { aria-current="page" }>"Content"</a>
                <a href=(history_href) role="tab" aria-selected=(if history { "true" } else { "false" })
                    if history { aria-current="page" }>"History"</a>
            </div>
            <div role="tabpanel" class="card-body">
                if history {
                    history_tab(current: &current, from: from, to: to)
                } else {
                    content_tab(current: &current, link_error: link_error)
                }
            </div>
        </div>
    })
}

#[component]
async fn reference(cx: &Cx, value: &str) -> Result<impl View> {
    let _ = cx;
    let https = url::Url::parse(value).is_ok_and(|url| url.scheme() == "https");
    Ok(view! {
        if https {
            <a href=(value) rel="noreferrer">(value)</a>
        } else {
            (value)
        }
    })
}

#[component]
async fn content_tab(cx: &Cx, current: &Entry, link_error: Option<String>) -> Result<impl View> {
    let links = list_links(pool(cx), &current.slug).await.map_err(missing)?;
    let slug_value = current.slug.as_str();
    let archived = current.archived_at.is_some();
    Ok(view! {
        <div class="stack entry-body">
            if !current.fields.summary.is_empty() {
                <p class="t-body-large">(current.fields.summary.as_str())</p>
            }
            <section class="entry-rationale stack-sm" aria-labelledby="rationale-heading">
                <h2 class="t-h3" id="rationale-heading">"Rationale"</h2>
                if current.fields.rationale.is_empty() {
                    <p class="muted">"No rationale recorded."</p>
                } else {
                    <p class="prewrap">(current.fields.rationale.as_str())</p>
                }
            </section>
            <section class="stack-sm" aria-labelledby="content-heading">
                <h2 class="t-h3" id="content-heading">"Content"</h2>
                <div class="prewrap entry-content">(current.fields.content.as_str())</div>
            </section>
            <section class="stack-sm" aria-labelledby="links-heading">
                <h2 class="t-h3" id="links-heading">"Links"</h2>
                if let Some(message) = link_error {
                    alert(tone: "danger", title: "The link was not changed", detail: Some(message))
                }
                if links.is_empty() {
                    <p class="muted">"No links yet."</p>
                } else {
                    <ul class="entry-links">
                        for link in links {
                            <li class="row">
                                <a href=(href!(entry, slug: link.from_slug.as_str())) class="t-mono">(link.from_slug.as_str())</a>
                                <span class="badge badge-neutral">(link_label(link.kind))</span>
                                <a href=(href!(entry, slug: link.to_slug.as_str())) class="t-mono">(link.to_slug.as_str())</a>
                                if link.from_slug == slug_value {
                                    <form method="post" action=(href!(remove_link, slug: slug_value))>
                                        <input type="hidden" name="to" value=(link.to_slug.as_str())>
                                        <input type="hidden" name="kind" value=(link_value(link.kind))>
                                        <button type="submit" class="btn btn-ghost btn-xs">"Remove"</button>
                                    </form>
                                }
                            </li>
                        }
                    </ul>
                }
                <form class="row row-wrap link-form" method="post" action=(href!(add_link, slug: slug_value))>
                    <div class="field">
                        <label for="link-kind">"Relation"</label>
                        <select id="link-kind" name="kind" class="select">
                            for (_, value, label) in LINK_KINDS {
                                <option value=(value)>(label)</option>
                            }
                        </select>
                    </div>
                    <div class="field">
                        <label for="link-to">"Target slug"</label>
                        <input id="link-to" name="to" class="input t-mono" required=(true) autocapitalize="none" spellcheck="false">
                    </div>
                    <button type="submit" class="btn btn-secondary">"Add link"</button>
                </form>
            </section>
            <section class="stack-sm" aria-labelledby="archive-heading">
                <h2 class="t-h3" id="archive-heading">if archived { "Unarchive" } else { "Archive" }</h2>
                <details class="disclosure" data-slot="disclosure">
                    if archived {
                        <summary>"Unarchive this entry"</summary>
                        <div class="disclosure-content stack-sm">
                            <p>"The entry returns to lists and search and can be edited again."</p>
                            <form method="post" action=(href!(unarchive, slug: slug_value))>
                                <button type="submit" class="btn btn-secondary">"Unarchive entry"</button>
                            </form>
                        </div>
                    } else {
                        <summary>"Archive this entry"</summary>
                        <div class="disclosure-content stack-sm">
                            <p>"Archived entries leave lists and search. History and links stay. You can unarchive later."</p>
                            <form method="post" action=(href!(archive, slug: slug_value))>
                                <button type="submit" class="btn btn-danger">"Archive entry"</button>
                            </form>
                        </div>
                    }
                </details>
            </section>
        </div>
    })
}

#[component]
async fn history_tab(
    cx: &Cx,
    current: &Entry,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<impl View> {
    let revisions = list_revisions(pool(cx), &current.slug)
        .await
        .map_err(missing)?;
    let latest = current.revision_no;
    let to_no = to.unwrap_or(latest);
    let from_no = from.unwrap_or(to_no - 1);
    let before = revisions.iter().find(|r| r.revision_no == from_no);
    let after = revisions.iter().find(|r| r.revision_no == to_no);
    let diff = before
        .zip(after)
        .map(|(b, a)| OwnedDiff::from(compare(&b.fields, &a.fields)));
    let slug_value = current.slug.as_str();
    let archived = current.archived_at.is_some();
    let numbers: Vec<i64> = revisions.iter().map(|r| r.revision_no).collect();
    Ok(view! {
        <div class="stack">
            <div class="table-wrap">
                <div class="table-scroll">
                    <table class="table" data-density="compact">
                        <thead>
                            <tr>
                                <th scope="col">"Revision"</th>
                                <th scope="col">"Actor"</th>
                                <th scope="col">"Change note"</th>
                                <th scope="col">"Created"</th>
                                if !archived { <th scope="col"><span class="sr-only">"Restore"</span></th> }
                            </tr>
                        </thead>
                        <tbody>
                            for revision in revisions.iter().rev() {
                                revision_row(revision: revision, latest: latest, slug_value: slug_value, archived: archived)
                            }
                        </tbody>
                    </table>
                </div>
            </div>
            if numbers.len() >= 2 {
                <form class="row row-wrap compare-form" method="get" action=(href!(entry, slug: slug_value))>
                    <input type="hidden" name="tab" value="history">
                    <div class="field">
                        <label for="from">"From"</label>
                        <select id="from" name="from" class="select">
                            for n in numbers.iter() {
                                <option value=(n.to_string()) selected=(*n == from_no)>(format!("r{n}"))</option>
                            }
                        </select>
                    </div>
                    <div class="field">
                        <label for="to">"To"</label>
                        <select id="to" name="to" class="select">
                            for n in numbers.iter() {
                                <option value=(n.to_string()) selected=(*n == to_no)>(format!("r{n}"))</option>
                            }
                        </select>
                    </div>
                    <button type="submit" class="btn btn-secondary">"Compare"</button>
                </form>
                match diff {
                    Some(diff) => diff_view(diff: diff, from_no: from_no, to_no: to_no),
                    None => <p class="muted">"Pick two existing revisions to compare."</p>,
                }
            } else {
                <p class="muted">"Only one revision so far. Edit the entry to compare changes."</p>
            }
        </div>
    })
}

#[component]
async fn revision_row(
    cx: &Cx,
    revision: &Revision,
    latest: i64,
    slug_value: &str,
    archived: bool,
) -> Result<impl View> {
    let number = format!("r{}", revision.revision_no);
    let created = timestamp(&revision.created_at);
    let current = revision.revision_no == latest;
    let restore_id = format!("restore-note-{}", revision.revision_no);
    let restore_label = format!("Restore r{}", revision.revision_no);
    Ok(view! {
        <tr>
            <td class="t-numeric">(number.as_str()) if current { " " <span class="badge badge-info">"Current"</span> }</td>
            <td class="t-mono t-metadata">(revision.actor_label.as_str())</td>
            <td>(revision.change_note.as_str())</td>
            <td class="t-metadata nowrap">(created)</td>
            if !archived {
                <td>
                    if !current {
                        <details class="disclosure restore" data-slot="disclosure">
                            <summary>(restore_label.as_str())</summary>
                            <div class="disclosure-content stack-sm">
                                <p>"Restoring copies this revision into a new revision. History stays intact; links and archive state do not change."</p>
                                <form class="stack-sm" method="post" action=(href!(restore, slug: slug_value, rev: revision.revision_no))>
                                    <div class="field">
                                        <label for=(restore_id.as_str())>"Change note"</label>
                                        <input id=(restore_id.as_str()) name="change_note" class="input">
                                    </div>
                                    <button type="submit" class="btn btn-primary btn-sm">(restore_label.as_str())</button>
                                </form>
                            </div>
                        </details>
                    }
                </td>
            }
        </tr>
    })
}

struct OwnedDiff {
    meta: Vec<(&'static str, String, String)>,
    sections: Vec<(&'static str, Vec<(&'static str, String)>)>,
}

impl From<Diff<'_>> for OwnedDiff {
    fn from(diff: Diff<'_>) -> Self {
        let optional = |value: Option<&str>| value.unwrap_or("").to_owned();
        let mut meta = Vec::new();
        if let Some(change) = diff.title {
            meta.push(("Title", change.before.to_owned(), change.after.to_owned()));
        }
        if let Some(change) = diff.status {
            meta.push((
                "Status",
                status_label(change.before).to_owned(),
                status_label(change.after).to_owned(),
            ));
        }
        if let Some(change) = diff.tags {
            meta.push(("Tags", change.before.join(", "), change.after.join(", ")));
        }
        if let Some(change) = diff.source_thread {
            meta.push((
                "Source thread",
                optional(change.before),
                optional(change.after),
            ));
        }
        if let Some(change) = diff.skill_ref {
            meta.push((
                "Skill reference",
                optional(change.before),
                optional(change.after),
            ));
        }
        let lines = |lines: Vec<Line<'_>>| -> Vec<(&'static str, String)> {
            lines
                .into_iter()
                .map(|line| match line {
                    Line::Added(text) => ("added", text.to_owned()),
                    Line::Removed(text) => ("removed", text.to_owned()),
                    Line::Unchanged(text) => ("unchanged", text.to_owned()),
                })
                .collect()
        };
        let sections = vec![
            ("Summary", lines(diff.summary)),
            ("Rationale", lines(diff.rationale)),
            ("Content", lines(diff.content)),
        ]
        .into_iter()
        .filter(|(_, lines)| lines.iter().any(|(change, _)| *change != "unchanged"))
        .collect();
        Self { meta, sections }
    }
}

#[component]
async fn diff_view(cx: &Cx, diff: OwnedDiff, from_no: i64, to_no: i64) -> Result<impl View> {
    let _ = cx;
    let heading = format!("Changes from r{from_no} to r{to_no}");
    let unchanged = diff.meta.is_empty() && diff.sections.is_empty();
    Ok(view! {
        <section class="stack-sm diff" aria-labelledby="diff-heading">
            <h2 class="t-h3" id="diff-heading">(heading)</h2>
            if unchanged {
                <p class="muted">"No differences."</p>
            }
            if !diff.meta.is_empty() {
                <dl class="diff-meta">
                    for (label, before, after) in diff.meta {
                        <div>
                            <dt>(label)</dt>
                            <dd><del>(before)</del> " → " <ins>(after)</ins></dd>
                        </div>
                    }
                </dl>
            }
            for (label, lines) in diff.sections {
                <h3 class="t-label">(label)</h3>
                <div class="diff-lines t-mono">
                    for (change, text) in lines {
                        <div class="diff-line" data-change=(change)>
                            <span class="diff-mark" aria-hidden="true">
                                (match change { "added" => "+", "removed" => "-", _ => " " })
                            </span>
                            <span class="diff-text">
                                if change != "unchanged" {
                                    <span class="sr-only">(change) ": "</span>
                                }
                                (text)
                            </span>
                        </div>
                    }
                </div>
            }
        </section>
    })
}

#[derive(Deserialize)]
pub(super) struct LinkForm {
    #[serde(default)]
    to: String,
    #[serde(default)]
    kind: String,
}

async fn change_link(cx: &Cx, form: LinkForm, add: bool) -> Result<Option<String>> {
    let _ = operator(cx).await?;
    let from = slug(cx);
    get_entry(pool(cx), from).await.map_err(missing)?;
    let Some(kind) = parse_link(&form.kind) else {
        return Ok(Some("Pick a valid relation.".to_owned()));
    };
    let to = form.to.trim();
    let result = if add {
        entries::add_link(pool(cx), from, to, kind).await
    } else {
        entries::remove_link(pool(cx), from, to, kind).await
    };
    match result {
        Ok(()) => Ok(None),
        Err(entries::EntryError::Database(err)) => Err(entries::EntryError::Database(err).into()),
        Err(entries::EntryError::NotFound) => Ok(Some("No entry has that target slug.".to_owned())),
        Err(entries::EntryError::LinkExists) => Ok(Some("That link already exists.".to_owned())),
        Err(entries::EntryError::SelfLink) => {
            Ok(Some("An entry cannot link to itself.".to_owned()))
        }
        Err(other) => Ok(Some(entry_error_message(&other))),
    }
}

#[page(POST "/entries/{slug}/links")]
pub(super) async fn add_link(cx: &Cx, Form(form): Form<LinkForm>) -> Result<impl View> {
    link_page(cx, form, true).await
}

#[page(POST "/entries/{slug}/links/remove")]
pub(super) async fn remove_link(cx: &Cx, Form(form): Form<LinkForm>) -> Result<impl View> {
    link_page(cx, form, false).await
}

async fn link_page(cx: &Cx, form: LinkForm, add: bool) -> Result<impl View + use<'_>> {
    let operator = operator(cx).await?;
    match change_link(cx, form, add).await? {
        None => Err(see_other(href!(entry, slug: slug(cx)).resolve(cx)).into()),
        Some(message) => {
            let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
            let title = current.fields.title.clone();
            Ok(view! {
                (StatusCode::UNPROCESSABLE_ENTITY)
                console_shell(username: &operator.username, active: Nav::Entries, page_title: &title, wide: true,
                    entry_view(current: current, history: false, from: None, to: None, link_error: Some(message))
                )
            })
        }
    }
}

#[route(POST "/entries/{slug}/archive")]
pub(super) async fn archive(cx: &Cx) -> Result<SeeOther> {
    let _ = operator(cx).await?;
    archive_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    Ok(see_other(href!(entry, slug: slug(cx)).resolve(cx)))
}

#[route(POST "/entries/{slug}/unarchive")]
pub(super) async fn unarchive(cx: &Cx) -> Result<SeeOther> {
    let _ = operator(cx).await?;
    unarchive_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    Ok(see_other(href!(entry, slug: slug(cx)).resolve(cx)))
}

#[derive(Deserialize)]
pub(super) struct RestoreForm {
    #[serde(default)]
    change_note: String,
}

#[page(POST "/entries/{slug}/revisions/{rev}/restore")]
pub(super) async fn restore(cx: &Cx, Form(form): Form<RestoreForm>) -> Result<impl View> {
    let operator = operator(cx).await?;
    let number = *rev(cx)?;
    let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    let problem = if current.archived_at.is_some() {
        Some("This entry is archived. Unarchive it before restoring.".to_owned())
    } else {
        match restore_revision(
            pool(cx),
            slug(cx),
            number,
            Actor::Operator(&operator.username),
            &form.change_note,
        )
        .await
        {
            Ok(_) => None,
            Err(
                error @ (entries::EntryError::NotFound
                | entries::EntryError::RevisionNotFound
                | entries::EntryError::Database(_)),
            ) => {
                return Err(missing(error));
            }
            Err(other) => Some(entry_error_message(&other)),
        }
    };
    match problem {
        None => Err(see_other(format!(
            "{}?tab=history",
            href!(entry, slug: slug(cx)).resolve(cx)
        ))
        .into()),
        Some(message) => {
            let title = current.fields.title.clone();
            Ok(view! {
                (StatusCode::UNPROCESSABLE_ENTITY)
                console_shell(username: &operator.username, active: Nav::Entries, page_title: &title, wide: true,
                    alert(tone: "danger", title: "The revision was not restored", detail: Some(message))
                    entry_view(current: current, history: true, from: None, to: None, link_error: None)
                )
            })
        }
    }
}
