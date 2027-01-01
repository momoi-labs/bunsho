//! Browser UI in Topcoat styled with Kiso (`tokens.css` + `ui.css`).
//! The only module that imports Topcoat (ADR-0001), apart from the adapter
//! that mounts this router in `server`.

mod detail;
mod editor;
mod entries;
mod login;
mod settings;
mod shell;

use bunsho_core::entries::{EntryError, EntryType, Status};
use makami::axum::ClientIp;
use makami::postgres::AdminUser;
use sqlx::PgPool;
use sqlx::types::chrono::{DateTime, Utc};
use topcoat::Result;
use topcoat::context::{Cx, context};
use topcoat::router::content::Css;
use topcoat::router::error::{not_found, see_other};
use topcoat::router::request::{extensions, headers};
use topcoat::router::{Router, Slot, href, layout, path_param, route};
use topcoat::view::{View, component, view};

use crate::auth::Auth;

path_param!(pub(crate) slug);

#[derive(Clone, Copy)]
pub(crate) struct PasswordRateLimited;

pub(crate) fn router(auth: Auth, pool: PgPool) -> Router {
    Router::builder()
        .with(auth)
        .with(pool)
        .layout(document)
        .page(entries::home)
        .page(login::login_page)
        .page(login::login)
        .route(login::logout)
        .page(editor::new_entry)
        .page(editor::create_entry)
        .page(editor::edit_entry)
        .page(editor::update_entry)
        .page(detail::entry)
        .page(detail::add_link)
        .page(detail::remove_link)
        .route(detail::archive)
        .route(detail::unarchive)
        .page(detail::restore)
        .page(settings::settings)
        .page(settings::create_token)
        .route(settings::tokens_fallback)
        .route(settings::revoke_token)
        .page(settings::change_password)
        .route(settings::password_fallback)
        .route(stylesheet)
        .build()
}

fn auth(cx: &Cx) -> &Auth {
    context(cx)
}

fn pool(cx: &Cx) -> &PgPool {
    context(cx)
}

fn client_ip(cx: &Cx) -> Option<std::net::IpAddr> {
    extensions(cx).get::<ClientIp>().and_then(|ip| ip.0)
}

async fn operator(cx: &Cx) -> Result<AdminUser> {
    match auth(cx).operator(headers(cx)).await? {
        Some(operator) => Ok(operator),
        None => Err(see_other(href!(login::login_page).resolve(cx)).into()),
    }
}

fn missing(error: EntryError) -> topcoat::Error {
    match error {
        EntryError::NotFound | EntryError::RevisionNotFound => not_found().into(),
        other => {
            tracing::error!(error = %other, "entry store failed");
            other.into()
        }
    }
}

fn entry_error_message(error: &EntryError) -> String {
    match error {
        EntryError::BlankTitle => "Title cannot be blank.".to_owned(),
        EntryError::InvalidIdeaStatus => {
            "An idea cannot be active or superseded. Pick another status.".to_owned()
        }
        EntryError::ArchivedConflict => "This entry is archived. Unarchive it first.".to_owned(),
        EntryError::TypeConflict => {
            "An entry with this slug already exists with another type.".to_owned()
        }
        EntryError::TooLarge => "A field is too large.".to_owned(),
        other => {
            let text = other.to_string();
            let mut chars = text.chars();
            match chars.next() {
                Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
                None => text,
            }
        }
    }
}

const ENTRY_TYPES: [EntryType; 4] = [
    EntryType::Topic,
    EntryType::Decision,
    EntryType::Idea,
    EntryType::Learning,
];

const STATUSES: [Status; 6] = [
    Status::Spark,
    Status::Testing,
    Status::Active,
    Status::Validated,
    Status::Superseded,
    Status::Killed,
];

fn type_value(entry_type: EntryType) -> &'static str {
    match entry_type {
        EntryType::Topic => "topic",
        EntryType::Decision => "decision",
        EntryType::Idea => "idea",
        EntryType::Learning => "learning",
    }
}

fn type_label(entry_type: EntryType) -> &'static str {
    match entry_type {
        EntryType::Topic => "Topic",
        EntryType::Decision => "Decision",
        EntryType::Idea => "Idea",
        EntryType::Learning => "Learning",
    }
}

fn status_value(status: Status) -> &'static str {
    match status {
        Status::Spark => "spark",
        Status::Testing => "testing",
        Status::Active => "active",
        Status::Validated => "validated",
        Status::Superseded => "superseded",
        Status::Killed => "killed",
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Spark => "Spark",
        Status::Testing => "Testing",
        Status::Active => "Active",
        Status::Validated => "Validated",
        Status::Superseded => "Superseded",
        Status::Killed => "Killed",
    }
}

fn status_tone(status: Status) -> &'static str {
    match status {
        Status::Spark | Status::Testing => "badge badge-info",
        Status::Active | Status::Validated => "badge badge-success",
        Status::Superseded => "badge badge-neutral",
        Status::Killed => "badge badge-danger",
    }
}

fn parse_type(value: &str) -> Option<EntryType> {
    ENTRY_TYPES.into_iter().find(|t| type_value(*t) == value)
}

fn parse_status(value: &str) -> Option<Status> {
    STATUSES.into_iter().find(|s| status_value(*s) == value)
}

fn timestamp(time: &DateTime<Utc>) -> String {
    time.format("%Y-%m-%d %H:%M UTC").to_string()
}

#[layout("/")]
async fn document(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <title>"Bunsho"</title>
                <link rel="stylesheet" href=(href!(stylesheet))>
            </head>
            <body>(slot)</body>
        </html>
    })
}

#[component]
async fn type_badge(cx: &Cx, entry_type: EntryType) -> Result<impl View> {
    let _ = cx;
    Ok(view! { <span class="badge badge-outline">(type_label(entry_type))</span> })
}

#[component]
async fn status_badge(cx: &Cx, status: Status) -> Result<impl View> {
    let _ = cx;
    Ok(view! { <span class=(status_tone(status))>(status_label(status))</span> })
}

#[component]
async fn archived_badge(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! { <span class="badge badge-warning">"Archived"</span> })
}

#[component]
async fn alert(
    cx: &Cx,
    tone: &str,
    title: &str,
    #[default] detail: Option<String>,
) -> Result<impl View> {
    let _ = cx;
    let class = format!("alert alert-{tone}");
    let role = if tone == "danger" { "alert" } else { "status" };
    Ok(view! {
        <div class=(class) data-slot="alert" role=(role)>
            <div class="alert-content">
                <div class="alert-title">(title)</div>
                if let Some(detail) = detail {
                    <div class="alert-body">(detail)</div>
                }
            </div>
        </div>
    })
}

#[route(GET "/app.css")]
async fn stylesheet(cx: &Cx) -> Result<Css<&'static str>> {
    let _ = cx;
    Ok(Css(concat!(
        include_str!("../../assets/kiso/tokens.css"),
        "\n",
        include_str!("../../assets/kiso/ui.css"),
        "\n",
        include_str!("../../assets/app.css"),
    )))
}
