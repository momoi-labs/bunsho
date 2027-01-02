//! Browser UI in Topcoat styled with Kiso (`tokens.css` + `ui.css`).
//! The only module that imports Topcoat (ADR-0001), apart from the adapter
//! that mounts this router in `server`.

mod detail;
mod editor;
mod entries;
mod login;
mod password_setup;
mod settings;
mod shell;

use std::ops::ControlFlow;

use bunsho_core::entries::{EntryError, EntryType, Status};
use bunsho_core::users::Role;
use makami::axum::ClientIp;
use sqlx::PgPool;
use sqlx::types::chrono::{DateTime, Utc};
use topcoat::Result;
use topcoat::context::{Cx, context};
use topcoat::router::content::{Css, Html};
use topcoat::router::error::{forbidden, not_found, see_other};
use topcoat::router::request::{extensions, headers, method};
use topcoat::router::response::{IntoResponse, Response};
use topcoat::router::{
    Body, LayerFn, LayerFuture, Method, Next, Path, Router, RouterBuilder, StatusCode, href,
    path_param, route,
};
use topcoat::view::{Child, View, ViewExt, component, view};

use crate::auth::{Auth, SessionUser};
use shell::{Nav, console_shell};

path_param!(pub(crate) slug);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitedForm {
    Login,
    Setup,
    Token,
    Password,
}

#[derive(Clone, Copy)]
pub(crate) struct RateLimited {
    pub(crate) form: LimitedForm,
    pub(crate) retry_after: u64,
}

pub(crate) fn router(auth: Auth, pool: PgPool) -> Router {
    routes(auth, pool).build()
}

fn routes(auth: Auth, pool: PgPool) -> RouterBuilder {
    Router::builder()
        .with(auth)
        .with(pool)
        .layer(LayerFn::new(Some("/"), authorize))
        .page(entries::home)
        .page(login::login_page)
        .page(login::login)
        .route(login::logout)
        .page(password_setup::setup)
        .page(password_setup::save)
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
}

fn home_href(cx: &Cx) -> String {
    href!(entries::home).resolve(cx)
}

fn entry_href(cx: &Cx, slug_value: &str) -> String {
    href!(detail::entry, slug: slug_value).resolve(cx)
}

fn settings_href(cx: &Cx) -> String {
    href!(settings::settings).resolve(cx)
}

fn logout_href(cx: &Cx) -> String {
    href!(login::logout).resolve(cx)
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

fn authorize<'a>(cx: &'a Cx, body: Body, next: Next<'a>) -> LayerFuture<'a> {
    Box::pin(async move {
        let path = route(cx).path();
        let user = match path.as_str() {
            "/app.css" | "/logout" => return next.run(cx, body).await,
            "/login" => {
                if let Some(user) = auth(cx).session_user(headers(cx)).await? {
                    if user.must_change_password {
                        return Err(setup_required(cx));
                    }
                    if matches!(*method(cx), Method::GET | Method::HEAD)
                        && rate_limited(cx).is_none()
                    {
                        return Err(see_other(home_href(cx)).into());
                    }
                }
                return next.run(cx, body).await;
            }
            "/password/setup" => password_setup::setup_user(cx).await?,
            _ if path.starts_with(Path::new("/admin")) => match require_admin(cx).await? {
                ControlFlow::Continue(user) => user,
                ControlFlow::Break(response) => return Ok(response),
            },
            _ => current_user(cx).await?,
        };
        next.run(&cx.with(user), body).await
    })
}

fn signed_in_user(cx: &Cx) -> &SessionUser {
    context(cx)
}

async fn session(cx: &Cx) -> Result<SessionUser> {
    auth(cx)
        .session_user(headers(cx))
        .await?
        .ok_or_else(|| see_other(href!(login::login_page).resolve(cx)).into())
}

fn setup_required(cx: &Cx) -> topcoat::Error {
    if matches!(*method(cx), Method::GET | Method::HEAD) {
        see_other(href!(password_setup::setup).resolve(cx)).into()
    } else {
        forbidden().into()
    }
}

async fn current_user(cx: &Cx) -> Result<SessionUser> {
    let user = session(cx).await?;
    if user.must_change_password {
        return Err(setup_required(cx));
    }
    Ok(user)
}

async fn require_admin(cx: &Cx) -> Result<ControlFlow<Response, SessionUser>> {
    let user = current_user(cx).await?;
    if user.role == Role::Admin {
        return Ok(ControlFlow::Continue(user));
    }
    let page = view! {
        console_shell(username: &user.username, active: Nav::Settings, page_title: "Admin",
            <div class="card" data-slot="card">
                alert(tone: "info", title: "Only admins can open this page",
                    detail: Some("Ask an admin if you need access.".to_owned()), in_card: true)
            </div>
        )
    };
    let html = page.single().await?.render(cx);
    Ok(ControlFlow::Break(
        (StatusCode::FORBIDDEN, Html(html)).into_response(cx)?,
    ))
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
        EntryError::SlugExists => "An entry with this slug already exists.".to_owned(),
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

fn rate_limited(cx: &Cx) -> Option<RateLimited> {
    extensions(cx).get::<RateLimited>().copied()
}

fn wait(seconds: u64) -> String {
    match seconds {
        0..=1 => "1 second".to_owned(),
        2..60 => format!("{seconds} seconds"),
        60 => "1 minute".to_owned(),
        _ => format!("{} minutes", seconds.div_ceil(60)),
    }
}

#[component]
async fn document(cx: &Cx, title: &str, #[default] child: Child<'_>) -> Result<impl View> {
    let _ = cx;
    let title = format!("{title} · Bunsho");
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <title>(title)</title>
                <link rel="stylesheet" href=(href!(stylesheet))>
            </head>
            <body>(child)</body>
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
    Ok(view! { <span class="badge badge-neutral">"Archived"</span> })
}

#[component]
async fn alert(
    cx: &Cx,
    tone: &str,
    title: &str,
    #[default] detail: Option<String>,
    #[default] id: Option<&str>,
    #[default] in_card: bool,
) -> Result<impl View> {
    let _ = cx;
    let card = if in_card { " settings-card-alert" } else { "" };
    let class = format!("alert alert-{tone} alert-rail{card}");
    let role = if tone == "danger" { "alert" } else { "status" };
    Ok(view! {
        <div class=(class) data-slot="alert" role=(role) id=(id) tabindex=(id.map(|_| "-1"))>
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

#[cfg(test)]
mod tests {
    use super::*;
    use makami::token::{hash_token, new_token};
    use topcoat::router::request::Request;
    use topcoat::router::{Body, header, to_bytes};

    #[route(GET "/admin/probe")]
    async fn probe(cx: &Cx) -> Result<String> {
        Ok(signed_in_user(cx).username.clone())
    }

    #[route(POST "/admin/probe")]
    async fn mutate(cx: &Cx) -> Result<String> {
        Ok(signed_in_user(cx).username.clone())
    }

    #[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
    async fn admin_gate_checks_the_live_role_before_serving_any_handler(pool: PgPool) {
        let router = routes(Auth::new(pool.clone(), false).unwrap(), pool.clone())
            .route(probe)
            .route(mutate)
            .build();
        let token = new_token();
        let cookie = format!("bunsho_session={token}");
        let request = |method: Method, cookie: &str| {
            Request::builder()
                .method(method)
                .uri("/admin/probe")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap()
        };
        let anonymous = router.handle(request(Method::GET, "")).await;
        assert_eq!(anonymous.status(), StatusCode::SEE_OTHER);
        assert_eq!(anonymous.headers()[header::LOCATION], "/login");
        sqlx::query(
            "WITH actor AS (
                INSERT INTO admin_users (username, password_hash, role)
                VALUES ('seba', 'unused', 'admin') RETURNING id
             )
             INSERT INTO admin_sessions (admin_user_id, token_hash, expires_at)
             SELECT id, $1, now() + interval '1 hour' FROM actor",
        )
        .bind(hash_token(&token).as_slice())
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            router.handle(request(Method::GET, &cookie)).await.status(),
            StatusCode::OK
        );
        sqlx::query("UPDATE admin_users SET role = 'member'")
            .execute(&pool)
            .await
            .unwrap();
        for method in [Method::GET, Method::POST] {
            let response = router.handle(request(method, &cookie)).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            let bytes = to_bytes(response.into_body(), 100_000).await.unwrap();
            let html = std::str::from_utf8(&bytes).unwrap();
            assert!(html.contains("app-shell"));
            assert!(html.contains("alert-info"));
            assert!(!html.contains("alert-danger"));
        }
        sqlx::query("UPDATE admin_users SET password_temporary = true")
            .execute(&pool)
            .await
            .unwrap();
        let setup = router.handle(request(Method::GET, &cookie)).await;
        assert_eq!(setup.status(), StatusCode::SEE_OTHER);
        assert_eq!(setup.headers()[header::LOCATION], "/password/setup");
        assert_eq!(
            router.handle(request(Method::POST, &cookie)).await.status(),
            StatusCode::FORBIDDEN
        );
    }
}
