use bunsho_core::entries::{
    Actor, Entry, EntryError, EntryType, Fields, Status, get_entry, upsert_entry,
};
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::see_other;
use topcoat::router::{StatusCode, href, page};
use topcoat::view::{View, component, view};

use super::detail::entry;
use super::shell::{Nav, console_shell};
use super::{
    ENTRY_TYPES, STATUSES, alert, entry_error_message, missing, operator, parse_status, parse_type,
    pool, slug, status_label, status_value, type_label, type_value,
};

#[derive(Deserialize, Default, Clone)]
pub(super) struct EntryForm {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    entry_type: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    source_thread: String,
    #[serde(default)]
    skill_ref: String,
    #[serde(default)]
    change_note: String,
}

impl EntryForm {
    fn from_entry(current: &Entry) -> Self {
        Self {
            slug: current.slug.clone(),
            entry_type: super::type_value(current.entry_type).to_owned(),
            title: current.fields.title.clone(),
            status: super::status_value(current.fields.status).to_owned(),
            summary: current.fields.summary.clone(),
            rationale: current.fields.rationale.clone(),
            content: current.fields.content.clone(),
            tags: current.fields.tags.join(", "),
            source_thread: current.fields.source_thread.clone().unwrap_or_default(),
            skill_ref: current.fields.skill_ref.clone().unwrap_or_default(),
            change_note: String::new(),
        }
    }

    fn slug(&self) -> &str {
        self.slug.trim()
    }

    fn pinned_to(self, current: &Entry) -> Self {
        Self {
            slug: current.slug.clone(),
            entry_type: type_value(current.entry_type).to_owned(),
            ..self
        }
    }

    fn fields(&self) -> Option<Fields> {
        let optional = |value: &str| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        Some(Fields {
            title: self.title.clone(),
            summary: self.summary.clone(),
            content: self.content.clone(),
            rationale: self.rationale.clone(),
            status: parse_status(&self.status)?,
            tags: self
                .tags
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect(),
            source_thread: optional(&self.source_thread),
            skill_ref: optional(&self.skill_ref),
        })
    }
}

#[page("/entries/new")]
pub(super) async fn new_entry(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let form = EntryForm {
        entry_type: "topic".to_owned(),
        status: "spark".to_owned(),
        ..EntryForm::default()
    };
    Ok(view! {
        console_shell(username: &operator.username, active: Nav::Entries, page_title: "New entry",
            editor(form: form, editing: false, error: None)
        )
    })
}

#[page(POST "/entries/new")]
pub(super) async fn create_entry(cx: &Cx, Form(form): Form<EntryForm>) -> Result<impl View> {
    let operator = operator(cx).await?;
    let slug_value = form.slug().to_owned();
    let result = match (parse_type(&form.entry_type), form.fields()) {
        (Some(entry_type), Some(fields)) => {
            if get_entry(pool(cx), &slug_value).await.is_ok() {
                Err("An entry with this slug already exists.".to_owned())
            } else {
                upsert_entry(
                    pool(cx),
                    &slug_value,
                    entry_type,
                    &fields,
                    Actor::Operator(&operator.username),
                    &form.change_note,
                )
                .await
                .map_err(rejected)
            }
        }
        _ => Err("Pick a valid type and status.".to_owned()),
    };
    match result {
        Ok(saved) => Err(see_other(href!(entry, slug: saved.slug.as_str()).resolve(cx)).into()),
        Err(message) => Ok(view! {
            (StatusCode::UNPROCESSABLE_ENTITY)
            console_shell(username: &operator.username, active: Nav::Entries, page_title: "New entry",
                editor(form: form, editing: false, error: Some(message))
            )
        }),
    }
}

fn rejected(error: EntryError) -> String {
    if matches!(error, EntryError::Database(_)) {
        tracing::error!(error = %error, "entry store failed");
        return "Could not save the entry. Try again.".to_owned();
    }
    entry_error_message(&error)
}

#[page("/entries/{slug}/edit")]
pub(super) async fn edit_entry(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    let archived = current.archived_at.is_some();
    let title = format!("Edit {}", current.fields.title);
    let form = EntryForm::from_entry(&current);
    let error = archived.then(|| "This entry is archived. Unarchive it before editing.".to_owned());
    Ok(view! {
        console_shell(username: &operator.username, active: Nav::Entries, page_title: &title,
            editor(form: form, editing: true, error: error)
        )
    })
}

#[page(POST "/entries/{slug}/edit")]
pub(super) async fn update_entry(cx: &Cx, Form(form): Form<EntryForm>) -> Result<impl View> {
    let operator = operator(cx).await?;
    let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    let form = form.pinned_to(&current);
    let result = if current.archived_at.is_some() {
        Err("This entry is archived. Unarchive it before editing.".to_owned())
    } else if let Some(fields) = form.fields() {
        upsert_entry(
            pool(cx),
            &current.slug,
            current.entry_type,
            &fields,
            Actor::Operator(&operator.username),
            &form.change_note,
        )
        .await
        .map_err(rejected)
    } else {
        Err("Pick a valid status.".to_owned())
    };
    match result {
        Ok(saved) => Err(see_other(href!(entry, slug: saved.slug.as_str()).resolve(cx)).into()),
        Err(message) => {
            let title = format!("Edit {}", current.fields.title);
            Ok(view! {
                (StatusCode::UNPROCESSABLE_ENTITY)
                console_shell(username: &operator.username, active: Nav::Entries, page_title: &title,
                    editor(form: form, editing: true, error: Some(message))
                )
            })
        }
    }
}

#[component]
async fn editor(
    cx: &Cx,
    form: EntryForm,
    editing: bool,
    error: Option<String>,
) -> Result<impl View> {
    let entry_type = parse_type(&form.entry_type).unwrap_or(EntryType::Topic);
    let status = parse_status(&form.status).unwrap_or(Status::Spark);
    let heading = if editing { "Edit entry" } else { "New entry" };
    let submit = if editing {
        "Save changes"
    } else {
        "Create entry"
    };
    let action = if editing {
        href!(update_entry, slug: form.slug.as_str())
            .resolve(cx)
            .to_string()
    } else {
        href!(create_entry).resolve(cx).to_string()
    };
    let cancel = if editing {
        href!(entry, slug: form.slug.as_str())
            .resolve(cx)
            .to_string()
    } else {
        href!(super::entries::home).resolve(cx).to_string()
    };
    Ok(view! {
        <div class="form-page" data-width="left">
            <div class="page-header" data-slot="page-header">
                <h1 class="t-h1" data-slot="page-header-title">(heading)</h1>
            </div>
            <div class="card" data-slot="card">
                <div class="card-body" data-slot="card-content">
                    <form class="form stack" method="post" action=(action)>
                        if let Some(message) = error {
                            alert(tone: "danger", title: "The entry was not saved", detail: Some(message))
                        }
                        <div class="form-body stack">
                            <div class="field">
                                <label for="slug">"Slug"</label>
                                <input id="slug" name="slug" class="input t-mono" value=(form.slug.as_str())
                                    required=(true) readonly=(editing) autocapitalize="none" spellcheck="false">
                                <p class="field-hint">"Lowercase letters, digits and single hyphens. Cannot change later."</p>
                            </div>
                            <div class="field">
                                <label for="entry_type">"Type"</label>
                                if editing {
                                    <input id="entry_type" name="entry_type" class="input" value=(type_value(entry_type)) readonly=(true)>
                                } else {
                                    <select id="entry_type" name="entry_type" class="select">
                                        for t in ENTRY_TYPES {
                                            <option value=(type_value(t)) selected=(t == entry_type)>(type_label(t))</option>
                                        }
                                    </select>
                                }
                            </div>
                            <div class="field">
                                <label for="title">"Title"</label>
                                <input id="title" name="title" class="input" value=(form.title.as_str()) required=(true)>
                            </div>
                            <div class="field">
                                <label for="status">"Status"</label>
                                <select id="status" name="status" class="select">
                                    for s in STATUSES {
                                        <option value=(status_value(s)) selected=(s == status)>(status_label(s))</option>
                                    }
                                </select>
                            </div>
                            <div class="field">
                                <label for="summary">"Summary"</label>
                                <textarea id="summary" name="summary" class="textarea" rows="2">(form.summary.as_str())</textarea>
                            </div>
                            <div class="field">
                                <label for="rationale">"Rationale"</label>
                                <textarea id="rationale" name="rationale" class="textarea" rows="4">(form.rationale.as_str())</textarea>
                                <p class="field-hint">"Why this entry exists or why the decision was made."</p>
                            </div>
                            <div class="field">
                                <label for="content">"Content"</label>
                                <textarea id="content" name="content" class="textarea t-mono" rows="10">(form.content.as_str())</textarea>
                                <p class="field-hint">"Plain text. Line breaks are kept."</p>
                            </div>
                            <div class="field">
                                <label for="tags">"Tags"</label>
                                <input id="tags" name="tags" class="input" value=(form.tags.as_str())>
                                <p class="field-hint">"Separate tags with commas."</p>
                            </div>
                            <div class="field">
                                <label for="source_thread">"Source thread"</label>
                                <input id="source_thread" name="source_thread" class="input" value=(form.source_thread.as_str())>
                            </div>
                            <div class="field">
                                <label for="skill_ref">"Skill reference"</label>
                                <input id="skill_ref" name="skill_ref" class="input" value=(form.skill_ref.as_str())>
                            </div>
                            <div class="field">
                                <label for="change_note">"Change note"</label>
                                <input id="change_note" name="change_note" class="input" value=(form.change_note.as_str())>
                            </div>
                        </div>
                        <div class="form-actions">
                            <a href=(cancel) class="btn btn-ghost">"Cancel"</a>
                            <button type="submit" class="btn btn-primary">(submit)</button>
                        </div>
                    </form>
                </div>
            </div>
        </div>
    })
}
