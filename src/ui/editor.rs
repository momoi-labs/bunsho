use bunsho_core::entries::{
    Actor, Entry, EntryError, EntryType, Fields, MAX_SLUG_LEN, Status,
    create_entry as store_new_entry, get_entry, upsert_entry, validate_slug,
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
            tags: format_tags(&current.fields.tags),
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

    fn fields_keeping(&self, current: &Entry) -> std::result::Result<Fields, FormErrors> {
        if self.tags == format_tags(&current.fields.tags) {
            return Ok(Fields {
                tags: current.fields.tags.clone(),
                ..self.fields_with(Vec::new())?
            });
        }
        self.fields()
    }

    fn fields(&self) -> std::result::Result<Fields, FormErrors> {
        let Some(tags) = parse_tags(&self.tags) else {
            return Err(FormErrors(vec![(
                "tags",
                "Close every quoted tag and put a comma after it.".to_owned(),
            )]));
        };
        self.fields_with(tags)
    }

    fn fields_with(&self, tags: Vec<String>) -> std::result::Result<Fields, FormErrors> {
        let optional = |value: &str| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let status = parse_status(&self.status)
            .ok_or_else(|| FormErrors(vec![("status", "Pick a valid status.".to_owned())]))?;
        Ok(Fields {
            title: self.title.clone(),
            summary: self.summary.clone(),
            content: self.content.clone(),
            rationale: self.rationale.clone(),
            status,
            tags,
            source_thread: optional(&self.source_thread),
            skill_ref: optional(&self.skill_ref),
        })
    }

    fn check(&self) -> std::result::Result<(), FormErrors> {
        let mut errors = Vec::new();
        if self.title.trim().is_empty() {
            errors.push(("title", entry_error_message(&EntryError::BlankTitle)));
        }
        if validate_slug(self.slug()).is_err() {
            errors.push(("slug", slug_message(self.slug())));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(FormErrors(errors))
        }
    }
}

fn format_tags(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| {
            let tag = tag.replace("\r\n", " ").replace(['\r', '\n'], " ");
            if tag.contains([',', '"']) || tag.trim() != tag {
                format!("\"{}\"", tag.replace('"', "\"\""))
            } else {
                tag
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn parse_tags(input: &str) -> Option<Vec<String>> {
    let input = input.replace("\r\n", " ").replace(['\r', '\n'], " ");
    let mut tags = Vec::new();
    let mut rest = input.as_str();
    loop {
        rest = rest.trim_start();
        if let Some(mut quoted) = rest.strip_prefix('"') {
            let mut tag = String::new();
            loop {
                let end = quoted.find('"')?;
                tag.push_str(&quoted[..end]);
                quoted = &quoted[end + 1..];
                match quoted.strip_prefix('"') {
                    Some(after) => {
                        tag.push('"');
                        quoted = after;
                    }
                    None => break,
                }
            }
            tags.push(tag);
            rest = quoted.trim_start();
            if !rest.is_empty() && !rest.starts_with(',') {
                return None;
            }
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            tags.push(rest[..end].trim().to_owned());
            rest = &rest[end..];
        }
        match rest.strip_prefix(',') {
            Some(after) => rest = after,
            None => break,
        }
    }
    tags.retain(|tag| !tag.trim().is_empty());
    Some(tags)
}

fn textarea_text(value: &str) -> String {
    let leading = if value.starts_with(['\n', '\r']) {
        "\n"
    } else {
        ""
    };
    format!("{leading}{value}")
}

#[derive(Default)]
struct FormErrors(Vec<(&'static str, String)>);

impl FormErrors {
    fn get(&self, field: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| *name == field)
            .map(|(_, message)| message.as_str())
    }

    fn first(&self) -> Option<&'static str> {
        ["title", "slug", "entry_type", "status", "tags"]
            .into_iter()
            .find(|field| self.get(field).is_some())
    }

    fn summary(&self) -> Option<String> {
        if let Some(message) = self.get("form") {
            return Some(message.to_owned());
        }
        (!self.0.is_empty()).then(|| "Fix the highlighted fields and try again.".to_owned())
    }
}

fn slug_message(slug: &str) -> String {
    if slug == "new" {
        "“new” is reserved. Pick another slug.".to_owned()
    } else if slug.len() > MAX_SLUG_LEN {
        format!("Use at most {MAX_SLUG_LEN} characters.")
    } else {
        "Use lowercase letters, digits and single hyphens, like postgres-17.".to_owned()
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
            editor(form: form, heading: "New entry", editing: false, errors: FormErrors::default())
        )
    })
}

#[page(POST "/entries/new")]
pub(super) async fn create_entry(cx: &Cx, Form(form): Form<EntryForm>) -> Result<impl View> {
    let operator = operator(cx).await?;
    match store_form(cx, &operator.username, &form).await {
        Ok(saved) => Err(see_other(href!(entry, slug: saved.slug.as_str()).resolve(cx)).into()),
        Err(errors) => Ok(view! {
            (StatusCode::UNPROCESSABLE_ENTITY)
            console_shell(username: &operator.username, active: Nav::Entries, page_title: "New entry",
                editor(form: form, heading: "New entry", editing: false, errors: errors)
            )
        }),
    }
}

async fn store_form(
    cx: &Cx,
    username: &str,
    form: &EntryForm,
) -> std::result::Result<Entry, FormErrors> {
    form.check()?;
    let entry_type = parse_type(&form.entry_type)
        .ok_or_else(|| FormErrors(vec![("entry_type", "Pick a valid type.".to_owned())]))?;
    store_new_entry(
        pool(cx),
        form.slug(),
        entry_type,
        &form.fields()?,
        Actor::Operator(username),
        &form.change_note,
    )
    .await
    .map_err(|error| rejected(&error))
}

fn rejected(error: &EntryError) -> FormErrors {
    let field = match error {
        EntryError::Database(_) => {
            tracing::error!(error = %error, "entry store failed");
            return FormErrors(vec![(
                "form",
                "Could not save the entry. Try again.".to_owned(),
            )]);
        }
        EntryError::BlankTitle => "title",
        EntryError::InvalidSlug | EntryError::SlugExists => "slug",
        EntryError::InvalidTags => "tags",
        EntryError::InvalidIdeaStatus => "status",
        _ => "form",
    };
    FormErrors(vec![(field, entry_error_message(error))])
}

#[page("/entries/{slug}/edit")]
pub(super) async fn edit_entry(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    let title = format!("Edit {}", current.fields.title);
    let form = EntryForm::from_entry(&current);
    Ok(view! {
        console_shell(username: &operator.username, active: Nav::Entries, page_title: &title,
            if current.archived_at.is_some() {
                archived_guard(slug: &current.slug, heading: &title)
            } else {
                editor(form: form, heading: &title, editing: true, errors: FormErrors::default())
            }
        )
    })
}

#[page(POST "/entries/{slug}/edit")]
pub(super) async fn update_entry(cx: &Cx, Form(form): Form<EntryForm>) -> Result<impl View> {
    let operator = operator(cx).await?;
    let current = get_entry(pool(cx), slug(cx)).await.map_err(missing)?;
    let form = form.pinned_to(&current);
    let archived = current.archived_at.is_some();
    let result = if archived {
        Err(rejected(&EntryError::ArchivedConflict))
    } else {
        store_change(cx, &operator.username, &current, &form).await
    };
    match result {
        Ok(saved) => Err(see_other(href!(entry, slug: saved.slug.as_str()).resolve(cx)).into()),
        Err(errors) => {
            let title = format!("Edit {}", current.fields.title);
            Ok(view! {
                (StatusCode::UNPROCESSABLE_ENTITY)
                console_shell(username: &operator.username, active: Nav::Entries, page_title: &title,
                    if archived {
                        archived_guard(slug: &current.slug, heading: &title)
                    } else {
                        editor(form: form, heading: &title, editing: true, errors: errors)
                    }
                )
            })
        }
    }
}

async fn store_change(
    cx: &Cx,
    username: &str,
    current: &Entry,
    form: &EntryForm,
) -> std::result::Result<Entry, FormErrors> {
    form.check()?;
    upsert_entry(
        pool(cx),
        &current.slug,
        current.entry_type,
        &form.fields_keeping(current)?,
        Actor::Operator(username),
        &form.change_note,
    )
    .await
    .map_err(|error| rejected(&error))
}

#[component]
async fn archived_guard(cx: &Cx, slug: &str, heading: &str) -> Result<impl View> {
    let back = href!(entry, slug: slug).resolve(cx).to_string();
    let unarchive = format!("{back}#archive-heading");
    Ok(view! {
        <div class="page-header" data-slot="page-header">
            <h1 class="t-h1" data-slot="page-header-title">(heading)</h1>
        </div>
        <div class="card form-page" data-slot="card" data-width="left" data-fill="false">
            <div class="card-body stack" data-slot="card-content">
                alert(
                    tone: "warning",
                    title: "This entry is archived",
                    detail: Some("Archived entries are read-only. Unarchive it to edit. History and links stay.".to_owned()),
                )
                <div class="row-wrap">
                    <a href=(unarchive) class="btn btn-secondary">"Open entry to unarchive"</a>
                    <a href=(back) class="btn btn-ghost">"Back to entry"</a>
                </div>
            </div>
        </div>
    })
}

#[component]
async fn field_error(cx: &Cx, id: &str, message: Option<&str>) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        if let Some(message) = message {
            <p class="field-error" id=(id)>(message)</p>
        }
    })
}

#[component]
async fn editor(
    cx: &Cx,
    form: EntryForm,
    heading: &str,
    editing: bool,
    errors: FormErrors,
) -> Result<impl View> {
    let entry_type = parse_type(&form.entry_type).unwrap_or(EntryType::Topic);
    let status = parse_status(&form.status).unwrap_or(Status::Spark);
    let first = errors.first();
    let slug_hint = (!editing).then_some("slug-hint");
    let slug_described = if errors.get("slug").is_some() {
        Some("slug-error slug-hint")
    } else {
        slug_hint
    };
    let tags_described = if errors.get("tags").is_some() {
        "tags-error tags-hint"
    } else {
        "tags-hint"
    };
    let slug_limit = MAX_SLUG_LEN.to_string();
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
        <div class="page-header" data-slot="page-header">
            <h1 class="t-h1" data-slot="page-header-title">(heading)</h1>
        </div>
        <div class="card form-page" data-slot="card" data-width="left">
            <form class="form" method="post" action=(action)>
                <div class="form-body">
                    if let Some(message) = errors.summary() {
                        alert(tone: "danger", title: "The entry was not saved", detail: Some(message), id: Some("form-error"))
                    }
                    <div class="field">
                        <label for="title">"Title"</label>
                        <input
                            id="title"
                            name="title"
                            class="input"
                            value=(form.title.as_str())
                            required=(true)
                            maxlength="200"
                            autofocus=(first == Some("title"))
                            if errors.get("title").is_some() { aria-invalid="true" }
                            if errors.get("title").is_some() { aria-describedby="title-error" }
                        >
                        field_error(id: "title-error", message: errors.get("title"))
                    </div>
                    <div class="form-grid">
                        <div class="field">
                            <label for="slug">"Slug"</label>
                            <input
                                id="slug"
                                name="slug"
                                class="input t-mono"
                                value=(form.slug.as_str())
                                required=(true)
                                readonly=(editing)
                                autocapitalize="none"
                                spellcheck="false"
                                if !editing { maxlength=(&slug_limit) }
                                if !editing { pattern="[a-z0-9]+(-[a-z0-9]+)*" }
                                autofocus=(first == Some("slug"))
                                if errors.get("slug").is_some() { aria-invalid="true" }
                                aria-describedby=(slug_described)
                            >
                            field_error(id: "slug-error", message: errors.get("slug"))
                            if !editing {
                                <p class="field-hint" id="slug-hint">"Lowercase letters, digits and single hyphens. You can’t change it later."</p>
                            }
                        </div>
                        <div class="field">
                            <label for="entry_type">"Type"</label>
                            if editing {
                                <input id="entry_type" name="entry_type" class="input" value=(type_label(entry_type)) readonly=(true)>
                            } else {
                                <select
                                    id="entry_type"
                                    name="entry_type"
                                    class="select"
                                    autofocus=(first == Some("entry_type"))
                                    if errors.get("entry_type").is_some() { aria-invalid="true" }
                                    if errors.get("entry_type").is_some() { aria-describedby="entry_type-error" }
                                >
                                    for t in ENTRY_TYPES {
                                        <option value=(type_value(t)) selected=(t == entry_type)>(type_label(t))</option>
                                    }
                                </select>
                                field_error(id: "entry_type-error", message: errors.get("entry_type"))
                            }
                        </div>
                        <div class="field">
                            <label for="status">"Status"</label>
                            <select
                                id="status"
                                name="status"
                                class="select"
                                autofocus=(first == Some("status"))
                                if errors.get("status").is_some() { aria-invalid="true" }
                                if errors.get("status").is_some() { aria-describedby="status-error" }
                            >
                                for s in STATUSES {
                                    <option value=(status_value(s)) selected=(s == status)>(status_label(s))</option>
                                }
                            </select>
                            field_error(id: "status-error", message: errors.get("status"))
                        </div>
                        <div class="field">
                            <label for="tags">"Tags"</label>
                            <input
                                id="tags"
                                name="tags"
                                class="input"
                                value=(form.tags.as_str())
                                aria-describedby=(tags_described)
                                autocapitalize="off"
                                autofocus=(first == Some("tags"))
                                if errors.get("tags").is_some() { aria-invalid="true" }
                            >
                            field_error(id: "tags-error", message: errors.get("tags"))
                            <p class="field-hint" id="tags-hint">"Separate tags with commas. Quote a tag that contains a comma: " <code>"\"a,b\", c"</code></p>
                        </div>
                        <div class="field">
                            <label for="source_thread">"Source thread"</label>
                            <input id="source_thread" name="source_thread" class="input" value=(form.source_thread.as_str()) spellcheck="false" autocapitalize="off">
                        </div>
                        <div class="field">
                            <label for="skill_ref">"Skill reference"</label>
                            <input id="skill_ref" name="skill_ref" class="input" value=(form.skill_ref.as_str()) spellcheck="false" autocapitalize="off">
                        </div>
                    </div>
                    <div class="field">
                        <label for="summary">"Summary"</label>
                        <textarea id="summary" name="summary" class="textarea" rows="2">(textarea_text(&form.summary))</textarea>
                    </div>
                    <div class="field">
                        <label for="rationale">"Rationale"</label>
                        <textarea id="rationale" name="rationale" class="textarea" rows="4" aria-describedby="rationale-hint">(textarea_text(&form.rationale))</textarea>
                        <p class="field-hint" id="rationale-hint">"Why the entry exists or why you made the decision."</p>
                    </div>
                    <div class="field">
                        <label for="content">"Content"</label>
                        <textarea id="content" name="content" class="textarea t-mono" rows="10" aria-describedby="content-hint">(textarea_text(&form.content))</textarea>
                        <p class="field-hint" id="content-hint">"Plain text. Line breaks are kept."</p>
                    </div>
                    <div class="field">
                        <label for="change_note">"Change note"</label>
                        <input id="change_note" name="change_note" class="input" value=(form.change_note.as_str())>
                    </div>
                </div>
                <div class="form-actions" data-sticky="true">
                    <div class="form-actions-buttons">
                        <a href=(cancel) class="btn btn-ghost">"Cancel"</a>
                        <button type="submit" class="btn btn-primary">(submit)</button>
                    </div>
                </div>
            </form>
        </div>
    })
}

#[cfg(test)]
mod tests {
    use super::{format_tags, parse_tags};

    #[test]
    fn tags_survive_a_round_trip() {
        let tags = ["a,b", "c", "say \"hi\"", " padded ", "\"", "d e"].map(str::to_owned);
        assert_eq!(parse_tags(&format_tags(&tags)).unwrap(), tags);
        assert_eq!(
            format_tags(&["a,b".to_owned(), "c".to_owned()]),
            "\"a,b\", c"
        );
        assert_eq!(parse_tags(" a ,, \"\" , b").unwrap(), ["a", "b"]);
        assert!(parse_tags("\"open").is_none());
        assert!(parse_tags("\"a\" b").is_none());
    }
}
