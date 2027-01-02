use bunsho_core::diff::{self, Diff, Line, compare};
use bunsho_core::entries;
use bunsho_core::entries::{
    Actor, Entry, Link, LinkKind, Revision, Status, archive_entry, get_entry, list_links,
    list_revisions, restore_revision, unarchive_entry,
};
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::request::uri;
use topcoat::router::{StatusCode, href, page, path_param, route};
use topcoat::view::{Child, View, component, view};

use super::editor::edit_entry;
use super::shell::{
    Nav, confirm_dialog, console_shell, icon_close, icon_compare, icon_pencil, icon_restore,
    icon_unlink,
};
use super::{
    alert, archived_badge, entry_error_message, missing, operator, pool, slug, status_badge,
    status_label, status_tone, timestamp, type_badge,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Browse,
    Compare,
    Restore,
}

struct HistoryQuery {
    action: Action,
    picked: Vec<i64>,
}

enum Tab {
    Content(Option<LinkProblem>),
    History(HistoryQuery),
}

fn requested_tab(cx: &Cx) -> Tab {
    let mut history = false;
    let mut action = Action::Browse;
    let mut picked = Vec::new();
    let mut from = None;
    let mut to = None;
    for (key, value) in url::form_urlencoded::parse(uri(cx).query().unwrap_or_default().as_bytes())
    {
        let number = || value.parse::<i64>().ok();
        match (key.as_ref(), value.as_ref()) {
            ("tab", "history") => history = true,
            ("action", "compare") => action = Action::Compare,
            ("action", "restore") => action = Action::Restore,
            ("rev", _) => picked.extend(number()),
            ("from", _) => from = number(),
            ("to", _) => to = number(),
            _ => {}
        }
    }
    if let (Some(from), Some(to)) = (from, to) {
        return Tab::History(HistoryQuery {
            action: Action::Compare,
            picked: vec![from, to],
        });
    }
    if history {
        picked.sort_unstable();
        return Tab::History(HistoryQuery { action, picked });
    }
    Tab::Content(None)
}

fn history_href(cx: &Cx, slug: &str) -> String {
    format!("{}?tab=history", href!(entry, slug: slug).resolve(cx))
}

#[page("/entries/{slug}")]
pub(crate) async fn entry(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    let tab = requested_tab(cx);
    Ok(view! {
        entry_page(username: &operator.username, current: current, tab: tab)
    })
}

#[component]
async fn entry_page(
    cx: &Cx,
    username: &str,
    current: Entry,
    tab: Tab,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    let _ = cx;
    let title = current.fields.title.clone();
    let document_title = match tab {
        Tab::Content(_) => title.clone(),
        Tab::History(_) => format!("History · {title}"),
    };
    Ok(view! {
        console_shell(username: username, active: Nav::Entries, page_title: &title, title: Some(&document_title),
            (child)
            entry_view(current: current, tab: tab)
        )
    })
}

#[component]
async fn entry_view(cx: &Cx, current: Entry, tab: Tab) -> Result<impl View> {
    let archived = current.archived_at.is_some();
    let slug_value = current.slug.clone();
    let history = matches!(tab, Tab::History(_));
    let content_href = href!(entry, slug: slug_value.as_str())
        .resolve(cx)
        .to_string();
    let history_href = history_href(cx, &slug_value);
    let panel_class = if history {
        "detail-panel detail-panel-flush"
    } else {
        "detail-panel"
    };
    let revision = format!("r{}", current.revision_no);
    let updated = timestamp(&current.updated_at);
    let updated_iso = current.updated_at.format("%Y-%m-%dT%H:%MZ").to_string();
    let tags = diff::format_tags(&current.fields.tags);
    Ok(view! {
        <div class="between" data-slot="page-header-row">
            <div class="page-header" data-slot="page-header">
                <h1 class="t-h1" data-slot="page-header-title">(current.fields.title.as_str())</h1>
            </div>
            if !archived {
                <div class="row-wrap" data-slot="page-header-actions">
                    <a href=(href!(edit_entry, slug: slug_value.as_str())) class="btn btn-primary">
                        icon_pencil()
                        <span>"Edit"</span>
                    </a>
                </div>
            }
        </div>
        <ul class="entry-meta" aria-label="Entry details">
            <li class="entry-meta-badges">
                <span class="sr-only">"Type "</span>
                type_badge(entry_type: current.entry_type)
                <span class="sr-only">", status "</span>
                status_badge(status: current.fields.status)
                if archived {
                    <span class="sr-only">", "</span>
                    archived_badge()
                }
            </li>
            <li class="t-mono entry-meta-slug">
                <span class="sr-only">"Slug "</span>
                (slug_value.as_str())
            </li>
            <li class="t-numeric">
                <span class="sr-only">"Revision "</span>
                (revision)
            </li>
            if !tags.is_empty() {
                <li>
                    <span class="sr-only">"Tags "</span>
                    (tags)
                </li>
            }
            <li>
                <span class="sr-only">"Updated "</span>
                <time datetime=(updated_iso)>(updated)</time>
            </li>
        </ul>
        <div class="card detail-tabs" data-slot="card">
            <div data-slot="tabs">
                <nav class="detail-nav" aria-label="Entry sections">
                    <a href=(content_href) if !history { aria-current="page" }>"Content"</a>
                    <a href=(history_href) if history { aria-current="page" }>"History"</a>
                </nav>
                <div class=(panel_class)>
                    match tab {
                        Tab::History(query) => history_tab(current: &current, query: query),
                        Tab::Content(problem) => content_tab(current: &current, problem: problem),
                    }
                </div>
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
async fn content_tab(cx: &Cx, current: &Entry, problem: Option<LinkProblem>) -> Result<impl View> {
    let links = list_links(pool(cx), &current.slug).await.map_err(missing)?;
    let slug_value = current.slug.as_str();
    let archived = current.archived_at.is_some();
    let fields = &current.fields;
    let provenance = fields.source_thread.is_some() || fields.skill_ref.is_some();
    let archive_title = format!("Archive “{}”", fields.title);
    let unarchive_title = format!("Unarchive “{}”", fields.title);
    let archive_action = href!(archive, slug: slug_value).resolve(cx).to_string();
    let unarchive_action = href!(unarchive, slug: slug_value).resolve(cx).to_string();
    Ok(view! {
        <div class="stack entry-body">
            if !fields.summary.is_empty() {
                <p class="entry-summary">(fields.summary.as_str())</p>
            }
            <section class="entry-rationale" aria-labelledby="rationale-heading">
                <h2 class="t-caps" id="rationale-heading">"Rationale"</h2>
                if fields.rationale.is_empty() {
                    <p class="muted">"No rationale recorded."</p>
                } else {
                    <p class="prewrap">(fields.rationale.as_str())</p>
                }
            </section>
            <section class="entry-content-section" aria-labelledby="content-heading">
                <div class="between entry-content-head">
                    <h2 class="t-caps" id="content-heading">"Content"</h2>
                    <span class="t-metadata muted">"Plain text"</span>
                </div>
                <div class="prewrap entry-content">(fields.content.as_str())</div>
                if provenance {
                    <dl class="entry-provenance">
                        if let Some(source) = fields.source_thread.as_deref() {
                            <div>
                                <dt class="t-metadata muted">"Source thread"</dt>
                                <dd class="t-mono">reference(value: source)</dd>
                            </div>
                        }
                        if let Some(skill) = fields.skill_ref.as_deref() {
                            <div>
                                <dt class="t-metadata muted">"Skill reference"</dt>
                                <dd class="t-mono">reference(value: skill)</dd>
                            </div>
                        }
                    </dl>
                }
            </section>
            <hr class="separator">
            <section class="stack-sm entry-section" aria-labelledby="links-heading">
                <h2 class="t-caps" id="links-heading">"Links"</h2>
                if let Some(problem) = problem.as_ref() {
                    alert(tone: "danger", title: problem.title, detail: Some(problem.detail.clone()))
                }
                if links.is_empty() {
                    <p class="muted">"No links yet."</p>
                } else {
                    <div class="table-wrap entry-links" data-frame="none">
                        <div class="table-scroll" tabindex="0" role="region" aria-label="Entry links">
                            <table class="table links-table" data-density="compact">
                                <caption class="sr-only">"Linked entries"</caption>
                                <thead>
                                    <tr>
                                        <th scope="col">"Source"</th>
                                        <th scope="col">"Relation"</th>
                                        <th scope="col">"Target"</th>
                                        <th scope="col" class="t-right"><span class="sr-only">"Actions"</span></th>
                                    </tr>
                                </thead>
                                <tbody>
                                    for (index, link) in links.iter().enumerate() {
                                        link_row(link: link, number: index + 1, slug_value: slug_value, archived: archived)
                                    }
                                </tbody>
                            </table>
                        </div>
                    </div>
                }
                if !archived {
                    link_form(slug_value: slug_value, problem: problem.as_ref())
                }
            </section>
            <hr class="separator">
            <section class="stack-sm" aria-labelledby="archive-heading">
                <h2 class="t-caps" id="archive-heading">if archived { "Unarchive" } else { "Archive" }</h2>
                <div class="row-wrap">
                    if archived {
                        <button type="button" class="btn btn-secondary" popovertarget="unarchive-entry">"Unarchive entry"</button>
                    } else {
                        <button type="button" class="btn btn-danger" popovertarget="archive-entry">"Archive entry"</button>
                    }
                </div>
            </section>
            for (index, link) in links.iter().enumerate() {
                if !archived && link.from_slug == slug_value {
                    remove_dialog(link: link, number: index + 1, slug_value: slug_value)
                }
            }
            if archived {
                confirm_dialog(id: "unarchive-entry", title: &unarchive_title, action: &unarchive_action, submit: "Unarchive entry", safe: true,
                    <p>"It returns to lists and search, and you can edit it again."</p>
                )
            } else {
                confirm_dialog(id: "archive-entry", title: &archive_title, action: &archive_action, submit: "Archive entry",
                    <p>"Archived entries leave lists and search. History and links stay. You can unarchive later."</p>
                )
            }
        </div>
    })
}

#[component]
async fn link_row(
    cx: &Cx,
    link: &Link,
    number: usize,
    slug_value: &str,
    archived: bool,
) -> Result<impl View> {
    let outgoing = link.from_slug == slug_value;
    let dialog = format!("remove-link-{number}");
    let label = format!("Remove {} link to {}", link_label(link.kind), link.to_slug);
    Ok(view! {
        <tr>
            <td class="t-mono links-slug">link_slug(target: &link.from_slug, current: slug_value)</td>
            <td class="links-kind"><span class="badge badge-outline">(link_label(link.kind))</span></td>
            <td class="t-mono links-slug">link_slug(target: &link.to_slug, current: slug_value)</td>
            <td class="t-right links-action">
                if !outgoing {
                    <span class="t-metadata muted">"Incoming"</span>
                } else if !archived {
                    <button type="button" class="btn btn-danger-ghost btn-sm nowrap link-remove" popovertarget=(dialog) aria-label=(label)>
                        icon_unlink()
                        <span>"Remove"</span>
                    </button>
                }
            </td>
        </tr>
    })
}

#[component]
async fn link_slug(cx: &Cx, target: &str, current: &str) -> Result<impl View> {
    Ok(view! {
        if target == current {
            <span class="muted">(target)</span>
        } else {
            <a href=(href!(entry, slug: target))>(target)</a>
        }
    })
}

#[component]
async fn remove_dialog(cx: &Cx, link: &Link, number: usize, slug_value: &str) -> Result<impl View> {
    let id = format!("remove-link-{number}");
    let label = link_label(link.kind);
    let title = format!("Remove “{label}” link");
    let action = href!(remove_link, slug: slug_value).resolve(cx).to_string();
    Ok(view! {
        confirm_dialog(id: &id, title: &title, action: &action, submit: "Remove link",
            <p>
                "Remove the “" (label) "” link to "
                <span class="t-mono">(link.to_slug.as_str())</span>
                "? Both entries stay."
            </p>
            <input type="hidden" name="to" value=(link.to_slug.as_str())>
            <input type="hidden" name="kind" value=(link_value(link.kind))>
        )
    })
}

#[component]
async fn link_form(cx: &Cx, slug_value: &str, problem: Option<&LinkProblem>) -> Result<impl View> {
    let kind = problem.map(|p| p.kind.as_str()).unwrap_or_default();
    let to = problem.map(|p| p.to.as_str()).unwrap_or_default();
    let target = problem.and_then(|p| p.target.as_deref());
    Ok(view! {
        <form class="link-form" method="post" action=(href!(add_link, slug: slug_value))>
            <div class="field link-form-kind">
                <label for="link-kind">"Relation"</label>
                <select id="link-kind" name="kind" class="select">
                    for (_, value, label) in LINK_KINDS {
                        <option value=(value) selected=(value == kind)>(label)</option>
                    }
                </select>
            </div>
            <div class="field link-form-target">
                <label for="link-to">"Target slug"</label>
                <input
                    id="link-to"
                    name="to"
                    class="input t-mono"
                    value=(to)
                    required=(true)
                    autocapitalize="none"
                    spellcheck="false"
                    placeholder="entry-slug"
                    autofocus=(target.is_some())
                    if target.is_some() { aria-invalid="true" }
                    if target.is_some() { aria-describedby="link-to-error" }
                >
                if let Some(message) = target {
                    <p class="field-error" id="link-to-error">(message)</p>
                }
            </div>
            <button type="submit" class="btn btn-secondary">"Add link"</button>
        </form>
    })
}

fn restore_hint(picked: &[i64], latest: i64, archived: bool) -> (String, String) {
    if archived {
        return (
            "This entry is archived".to_owned(),
            "Unarchive it before restoring.".to_owned(),
        );
    }
    match picked {
        [] => (
            "No revision selected".to_owned(),
            "Select 1 older revision, then choose Restore.".to_owned(),
        ),
        [only] if *only == latest => (
            format!("r{latest} is already current"),
            "Select an older revision to restore.".to_owned(),
        ),
        _ => (
            format!("{} revisions selected", picked.len()),
            "Select only 1 older revision to restore.".to_owned(),
        ),
    }
}

fn compare_hint(picked: &[i64]) -> (String, String) {
    let title = match picked {
        [] => "No revision selected".to_owned(),
        [only] => format!("Only r{only} selected"),
        _ => format!("{} revisions selected", picked.len()),
    };
    (title, "Select exactly 2 revisions to compare.".to_owned())
}

#[component]
async fn history_tab(cx: &Cx, current: &Entry, query: HistoryQuery) -> Result<impl View> {
    let revisions = list_revisions(pool(cx), &current.slug)
        .await
        .map_err(missing)?;
    let latest = current.revision_no;
    let slug_value = current.slug.as_str();
    let archived = current.archived_at.is_some();
    let action = query.action;
    let mut picked: Vec<i64> = Vec::new();
    for number in query.picked {
        if !picked.contains(&number) && revisions.iter().any(|r| r.revision_no == number) {
            picked.push(number);
        }
    }
    let compared = match picked[..] {
        [from, to] if action == Action::Compare => Some((from, to)),
        _ => None,
    };
    let confirming = match picked[..] {
        [only] if action == Action::Restore && only != latest && !archived => Some(only),
        _ => None,
    };
    let hint = match action {
        Action::Compare if compared.is_none() => Some(compare_hint(&picked)),
        Action::Restore if confirming.is_none() => Some(restore_hint(&picked, latest, archived)),
        _ => None,
    };
    let older = compared
        .map(|(from, to)| from.min(to))
        .filter(|_| !archived);
    let close = history_href(cx, slug_value);
    let none = match (revisions.len(), archived) {
        (1, _) => "1 revision · edit the entry to compare changes".to_owned(),
        (count, false) => format!("{count} revisions · select 1 to restore, or 2 to compare"),
        (count, true) => format!("{count} revisions · select 2 to compare"),
    };
    let only_current = if archived {
        format!("r{latest} is current · pick a second one to compare")
    } else {
        format!(
            "r{latest} is already current · pick an older revision to restore, or a second one to compare"
        )
    };
    Ok(view! {
        <div
            class="history-panel"
            if compared.is_some() { data-comparing="true" }
            if archived { data-archived="true" }
        >
            if let Some((title, detail)) = hint {
                alert(tone: "warning", title: &title, detail: Some(detail), id: Some("history-hint"), in_card: true)
            }
            if let Some(number) = confirming {
                restore_panel(slug_value: slug_value, number: number, cancel: &close)
            }
            <form class="history-form" method="get" action=(href!(entry, slug: slug_value))>
                <input type="hidden" name="tab" value="history">
                <div class="table-wrap" data-frame="none">
                    <div class="table-scroll" tabindex="0" role="region" aria-label="Revisions">
                        <table class="table" data-density="compact">
                            <caption class="sr-only">"Revisions, newest first"</caption>
                            <thead>
                                <tr>
                                    <th scope="col" class="history-pick-col"><span class="sr-only">"Compare"</span></th>
                                    <th scope="col">"Revision"</th>
                                    <th scope="col">"Actor"</th>
                                    <th scope="col">"Change note"</th>
                                    <th scope="col">"Created"</th>
                                </tr>
                            </thead>
                            <tbody>
                                for revision in revisions.iter() {
                                    revision_row(
                                        revision: revision,
                                        current: revision.revision_no == latest,
                                        checked: picked.contains(&revision.revision_no),
                                        compared: compared.is_some() && picked.contains(&revision.revision_no),
                                    )
                                }
                            </tbody>
                        </table>
                    </div>
                </div>
                <div class="history-toolbar">
                    <p class="history-status t-metadata muted" aria-live="polite">
                        <span class="hs-none">(none)</span>
                        <span class="hs-current">(only_current)</span>
                        <span class="hs-picked"></span>
                        if let Some((from, to)) = compared {
                            <span class="hs-comparing">"Comparing r" (from) " to r" (to)</span>
                        }
                    </p>
                    <div class="history-toolbar-actions">
                        if !archived {
                            <button type="submit" name="action" value="restore" class="btn btn-secondary btn-sm history-act-pick">
                                icon_restore()
                                <span>"Restore"</span>
                            </button>
                        }
                        <button type="submit" name="action" value="compare" class="btn btn-secondary btn-sm history-act-pick">
                            icon_compare()
                            <span>"Compare"<span class="history-act-suffix">" selected"</span></span>
                        </button>
                        if compared.is_some() {
                            if let Some(number) = older {
                                <button type="button" class="btn btn-secondary btn-sm history-act-comparing" popovertarget=(format!("restore-r{number}"))>
                                    icon_restore()
                                    <span>"Restore r" (number)</span>
                                </button>
                            }
                            <a href=(&close) class="btn btn-ghost btn-sm history-act-comparing">
                                icon_close()
                                <span>"Close diff"</span>
                            </a>
                        }
                    </div>
                </div>
            </form>
            if let Some((from, to)) = compared {
                for before in revisions.iter().filter(|r| r.revision_no == from) {
                    for after in revisions.iter().filter(|r| r.revision_no == to) {
                        diff_view(
                            diff: OwnedDiff::from(compare(&before.fields, &after.fields)),
                            from: before,
                            to: after,
                            latest: latest,
                        )
                    }
                }
            }
            if let Some(number) = older {
                restore_dialog(slug_value: slug_value, number: number)
            }
        </div>
    })
}

const RESTORE_EXPLANATION: &str = "Restore saves this revision as a new one. Earlier revisions, links and archive state stay as they are.";

#[component]
async fn restore_panel(cx: &Cx, slug_value: &str, number: i64, cancel: &str) -> Result<impl View> {
    Ok(view! {
        <form
            class="history-confirm stack-sm"
            method="post"
            action=(href!(restore, slug: slug_value, rev: number))
            aria-labelledby="restore-heading"
        >
            <h2 class="t-h3" id="restore-heading">"Restore revision r" (number)</h2>
            <p>(RESTORE_EXPLANATION)</p>
            <div class="field">
                <label for="restore-note">"Change note"</label>
                <input id="restore-note" name="change_note" class="input" placeholder="Optional" autofocus=(true)>
            </div>
            <div class="row-wrap">
                <button type="submit" class="btn btn-primary btn-sm">"Restore r" (number)</button>
                <a href=(cancel) class="btn btn-ghost btn-sm">"Cancel"</a>
            </div>
        </form>
    })
}

#[component]
async fn restore_dialog(cx: &Cx, slug_value: &str, number: i64) -> Result<impl View> {
    let id = format!("restore-r{number}");
    let field = format!("restore-{number}");
    let title = format!("Restore revision r{number}");
    let submit = format!("Restore r{number}");
    let action = href!(restore, slug: slug_value, rev: number)
        .resolve(cx)
        .to_string();
    Ok(view! {
        confirm_dialog(id: &id, title: &title, action: &action, submit: &submit, safe: true,
            <p>(RESTORE_EXPLANATION)</p>
            <div class="field">
                <label for=(&field)>"Change note"</label>
                <input id=(&field) name="change_note" class="input" placeholder="Optional">
            </div>
        )
    })
}

#[component]
async fn revision_row(
    cx: &Cx,
    revision: &Revision,
    current: bool,
    checked: bool,
    compared: bool,
) -> Result<impl View> {
    let _ = cx;
    let value = revision.revision_no.to_string();
    let number = format!("r{value}");
    let id = format!("rev-{value}");
    let label = format!("Select {number}");
    let created = timestamp(&revision.created_at);
    Ok(view! {
        <tr
            if current { data-current="true" }
            if compared { data-compared="true" }
        >
            <td class="history-pick-col">
                <input class="history-check" type="checkbox" id=(&id) name="rev" value=(value) aria-label=(label) checked=(checked)>
            </td>
            <td class="t-numeric nowrap">
                <label for=(&id) class="history-rev-label">(number)</label>
                if current {
                    " " <span class="badge badge-info">"Current"</span>
                }
            </td>
            <td class="t-mono t-metadata">(revision.actor_label.as_str())</td>
            <td>(revision.change_note.as_str())</td>
            <td class="t-metadata nowrap">(created)</td>
        </tr>
    })
}

struct OwnedDiff {
    status: Option<(Status, Status)>,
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
        let status = diff.status.map(|change| (change.before, change.after));
        if let Some(change) = diff.tags {
            meta.push((
                "Tags",
                diff::format_tags(change.before),
                diff::format_tags(change.after),
            ));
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
        Self {
            status,
            meta,
            sections,
        }
    }
}

impl OwnedDiff {
    fn count(&self, wanted: &str) -> usize {
        self.sections
            .iter()
            .flat_map(|(_, lines)| lines)
            .filter(|(change, _)| *change == wanted)
            .count()
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "line" } else { "lines" }
}

fn revision_context(revision: &Revision, latest: i64) -> String {
    if revision.revision_no == latest {
        " (Current)".to_owned()
    } else if revision.change_note.is_empty() {
        String::new()
    } else {
        format!(" ({})", revision.change_note)
    }
}

fn or_none(value: String) -> String {
    if value.is_empty() {
        "none".to_owned()
    } else {
        value
    }
}

#[component]
async fn diff_view(
    cx: &Cx,
    diff: OwnedDiff,
    from: &Revision,
    to: &Revision,
    latest: i64,
) -> Result<impl View> {
    let _ = cx;
    let from_name = format!("r{}", from.revision_no);
    let to_name = format!("r{}", to.revision_no);
    let heading = format!("Changes from {from_name} to {to_name}");
    let added = diff.count("added");
    let removed = diff.count("removed");
    let unchanged = diff.status.is_none() && diff.meta.is_empty() && diff.sections.is_empty();
    Ok(view! {
        <section class="diff-viewer" aria-labelledby="diff-heading">
            <h2 class="sr-only" id="diff-heading">(heading)</h2>
            <div class="diff-header">
                <p class="diff-header-title">
                    <span class="t-numeric">(from_name)</span>
                    <span class="muted">(revision_context(from, latest))</span>
                    " " <span class="muted" aria-hidden="true">"→"</span> <span class="sr-only">"to"</span> " "
                    <span class="t-numeric">(to_name)</span>
                    <span class="muted">(revision_context(to, latest))</span>
                </p>
                <span class="t-metadata t-numeric diff-stats">
                    <span class="diff-stat-add">"+" (added) <span class="sr-only">" " (plural(added)) " added,"</span></span>
                    " "
                    <span class="diff-stat-del">"−" (removed) <span class="sr-only">" " (plural(removed)) " removed"</span></span>
                </span>
            </div>
            if unchanged {
                <p class="muted diff-meta-changes">"No differences."</p>
            }
            if let Some((before, after)) = diff.status {
                <div class="diff-meta-changes">
                    <span class="t-caps muted">"Status"</span>
                    <span class=(status_tone(before))><span class="sr-only">"from "</span>(status_label(before))</span>
                    <span class="muted" aria-hidden="true">"→"</span>
                    <span class=(status_tone(after))><span class="sr-only">"to "</span>(status_label(after))</span>
                </div>
            }
            for (label, before, after) in diff.meta {
                <div class="diff-meta-changes">
                    <span class="t-caps muted">(label)</span>
                    <span class="diff-meta-value"><span class="sr-only">"from "</span>(or_none(before))</span>
                    <span class="muted" aria-hidden="true">"→"</span>
                    <span class="diff-meta-value"><span class="sr-only">"to "</span>(or_none(after))</span>
                </div>
            }
            for (label, lines) in diff.sections {
                <div class="diff-lines">
                    <div class="diff-lines-head t-caps">(label)</div>
                    <div class="diff-lines-body t-mono">
                        for (change, text) in lines {
                            <div class="diff-line" data-change=(change)>
                                <span class="diff-mark" aria-hidden="true">
                                    (match change { "added" => "+", "removed" => "−", _ => " " })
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
                </div>
            }
        </section>
    })
}

struct LinkProblem {
    title: &'static str,
    detail: String,
    target: Option<String>,
    kind: String,
    to: String,
}

#[derive(Deserialize)]
pub(super) struct LinkForm {
    #[serde(default)]
    to: String,
    #[serde(default)]
    kind: String,
}

async fn change_link(cx: &Cx, form: LinkForm, add: bool) -> Result<Option<LinkProblem>> {
    let from = slug(cx);
    get_entry(pool(cx), from).await.map_err(missing)?;
    let to = form.to.trim();
    let result = match parse_link(&form.kind) {
        Some(kind) if add => entries::add_link(pool(cx), from, to, kind).await,
        Some(kind) => entries::remove_link(pool(cx), from, to, kind).await,
        None => {
            return Ok(Some(link_problem(
                &form,
                add,
                "Pick a valid relation.".to_owned(),
                false,
            )));
        }
    };
    let (message, on_target) = match result {
        Ok(()) => return Ok(None),
        Err(entries::EntryError::Database(err)) => {
            return Err(entries::EntryError::Database(err).into());
        }
        Err(entries::EntryError::NotFound) => (format!("No entry with slug {to}."), true),
        Err(entries::EntryError::LinkExists) => ("That link already exists.".to_owned(), true),
        Err(entries::EntryError::SelfLink) => ("An entry cannot link to itself.".to_owned(), true),
        Err(entries::EntryError::InvalidSlug) => (
            "Use lowercase letters, digits and single hyphens, like postgres-17.".to_owned(),
            true,
        ),
        Err(other) => (entry_error_message(&other), false),
    };
    Ok(Some(link_problem(&form, add, message, on_target)))
}

fn link_problem(form: &LinkForm, add: bool, message: String, on_target: bool) -> LinkProblem {
    if !add {
        return LinkProblem {
            title: "The link was not removed",
            detail: message,
            target: None,
            kind: String::new(),
            to: String::new(),
        };
    }
    let (detail, target) = if on_target {
        (
            "Fix the target slug and try again.".to_owned(),
            Some(message),
        )
    } else {
        (message, None)
    };
    LinkProblem {
        title: "The link was not added",
        detail,
        target,
        kind: form.kind.clone(),
        to: form.to.clone(),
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
        Some(problem) => {
            let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
            Ok(view! {
                (StatusCode::UNPROCESSABLE_ENTITY)
                entry_page(username: &operator.username, current: current, tab: Tab::Content(Some(problem)))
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
        None => Err(see_other(history_href(cx, slug(cx))).into()),
        Some(message) => Ok(view! {
            (StatusCode::UNPROCESSABLE_ENTITY)
            entry_page(
                username: &operator.username,
                current: current,
                tab: Tab::History(HistoryQuery { action: Action::Browse, picked: Vec::new() }),
                alert(tone: "danger", title: "The revision was not restored", detail: Some(message))
            )
        }),
    }
}
