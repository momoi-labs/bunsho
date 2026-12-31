//! Browser UI in Topcoat styled with Kiso (`tokens.css` + `ui.css`).
//! The only module that imports Topcoat (ADR-0001), apart from the adapter
//! that mounts this router in `server`.

use makami::axum::ClientIp;
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, context};
use topcoat::router::content::{Css, Form};
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::request::{extensions, headers};
use topcoat::router::response::response_headers;
use topcoat::router::{Router, Slot, StatusCode, header, href, layout, page, route};
use topcoat::view::{View, component, view};

use crate::auth::{Auth, Login};

pub(crate) fn router(auth: Auth) -> Router {
    Router::builder()
        .with(auth)
        .layout(document)
        .page(home)
        .page(login_page)
        .page(login)
        .route(logout)
        .route(stylesheet)
        .build()
}

fn auth(cx: &Cx) -> &Auth {
    context(cx)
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
async fn brand_mark(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <span class="brand-mark" aria-hidden="true">"文"</span>
    })
}

#[component]
async fn brand_lockup(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <div class="brand">
            brand_mark()
            <div class="brand-copy">
                <span class="t-label">"Bunsho"</span>
                <span class="t-metadata muted">"Knowledge base"</span>
            </div>
        </div>
    })
}

#[component]
async fn icon_overview(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <rect width="7" height="7" x="3" y="3" rx="1"></rect>
            <rect width="7" height="7" x="14" y="3" rx="1"></rect>
            <rect width="7" height="7" x="14" y="14" rx="1"></rect>
            <rect width="7" height="7" x="3" y="14" rx="1"></rect>
        </svg>
    })
}

#[component]
async fn icon_account(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="12" cy="12" r="10"></circle>
            <circle cx="12" cy="10" r="3"></circle>
            <path d="M7 20.662V19a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v1.662"></path>
        </svg>
    })
}

#[component]
async fn icon_sign_out(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="m16 17 5-5-5-5"></path>
            <path d="M21 12H9"></path>
            <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"></path>
        </svg>
    })
}

#[page("/")]
async fn home(cx: &Cx) -> Result<impl View> {
    let Some(operator) = auth(cx).operator(headers(cx)).await? else {
        return Err(see_other(href!(login_page).resolve(cx)).into());
    };
    Ok(view! {
        <div
            class="app-shell"
            data-slot="app-shell"
            data-shell-layout="true"
            data-phone-drawer="true"
            data-phone-navigation="bottom"
        >
            <aside class="sidebar" data-slot="sidebar">
                <div class="sidebar-header" data-slot="sidebar-header">
                    brand_lockup()
                </div>
                <div class="sidebar-body" data-slot="sidebar-body">
                    <nav data-slot="navigation" aria-label="Primary">
                        <div class="nav-group" data-slot="navigation-group">
                            <p class="t-caps">"Knowledge"</p>
                            <ul data-slot="navigation-list">
                                <li data-slot="navigation-item">
                                    <a
                                        href=(href!(home))
                                        class="nav-item"
                                        data-slot="navigation-link"
                                        aria-current="page"
                                    >
                                        icon_overview()
                                        <span class="grow truncate">"Overview"</span>
                                    </a>
                                </li>
                            </ul>
                        </div>
                    </nav>
                </div>
            </aside>
            <main class="grow" data-slot="app-shell-main">
                <header class="topbar" data-slot="header" data-variant="default">
                    <div class="app-shell-phone-brand">
                        brand_mark()
                    </div>
                    <nav class="app-shell-breadcrumb" data-slot="breadcrumb" aria-label="Breadcrumb">
                        <ol class="breadcrumb" data-slot="breadcrumb-list">
                            <li data-slot="breadcrumb-item">
                                <a href=(href!(home)) data-slot="breadcrumb-link">"Bunsho"</a>
                            </li>
                            <li class="sep" data-slot="breadcrumb-separator" aria-hidden="true">"/"</li>
                            <li data-slot="breadcrumb-item">
                                <span data-slot="breadcrumb-page" aria-current="page">"Overview"</span>
                            </li>
                        </ol>
                    </nav>
                    <div class="grow"></div>
                    <button
                        type="button"
                        class="btn btn-ghost btn-sm btn-icon"
                        popovertarget="account-menu"
                        aria-label="Account"
                        title="Account"
                    >
                        icon_account()
                    </button>
                    <div
                        id="account-menu"
                        popover="auto"
                        data-slot="popover-content"
                        class="account-popover"
                    >
                        <div class="app-shell-account">
                            <p class="app-shell-account-identity">
                                "Signed in as " (operator.username)
                            </p>
                            <form method="post" action=(href!(logout))>
                                <button type="submit" class="btn btn-ghost btn-sm">
                                    icon_sign_out()
                                    <span>"Sign out"</span>
                                </button>
                            </form>
                        </div>
                    </div>
                </header>
                <div class="page">
                    <div class="page-header" data-slot="page-header">
                        <h1 class="t-h1" data-slot="page-header-title">"Overview"</h1>
                    </div>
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
                </div>
            </main>
            <nav class="bottom-nav" data-slot="bottom-nav" aria-label="Primary">
                <ul class="bottom-nav-list">
                    <li data-slot="bottom-nav-item">
                        <a
                            href=(href!(home))
                            class="bottom-nav-link"
                            data-slot="bottom-nav-link"
                            aria-current="page"
                        >
                            <span class="bottom-nav-icon" aria-hidden="true">
                                icon_overview()
                            </span>
                            <span>"Overview"</span>
                        </a>
                    </li>
                </ul>
            </nav>
        </div>
    })
}

#[page("/login")]
async fn login_page(cx: &Cx) -> Result<impl View> {
    if auth(cx).operator(headers(cx)).await?.is_some() {
        return Err(see_other(href!(home).resolve(cx)).into());
    }
    Ok(view! { login_form(username: "", title: None, detail: None) })
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

#[page(POST "/login")]
async fn login(cx: &Cx, Form(credentials): Form<Credentials>) -> Result<impl View> {
    let Credentials { username, password } = credentials;
    let client_ip = extensions(cx).get::<ClientIp>().and_then(|ip| ip.0);
    let (status, title, detail) = match auth(cx)
        .login(&username, password, client_ip, headers(cx))
        .await?
    {
        Login::Accepted(cookies) => {
            response_headers(cx).extend(cookies);
            return Err(see_other(href!(home).resolve(cx)).into());
        }
        Login::Refused => (
            StatusCode::UNAUTHORIZED,
            "Wrong username or password".to_owned(),
            "Check both and try again.".to_owned(),
        ),
        Login::TryLater { seconds } => {
            response_headers(cx).append(header::RETRY_AFTER, seconds.into());
            (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many sign-in attempts".to_owned(),
                format!("Try again in {seconds} s."),
            )
        }
    };
    Ok(view! {
        (status)
        login_form(username: &username, title: Some(title), detail: Some(detail))
    })
}

#[component]
async fn login_help(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <ul class="layout-login-help stack-sm">
            <li>
                <strong>"No operator yet? "</strong>
                "Run " <code>"bunsho operator init <username>"</code> " on the server."
            </li>
            <li>
                <strong>"Forgot your password? "</strong>
                "Password recovery is not available yet."
            </li>
            <li>
                <strong>"Locked out? "</strong>
                "Wait up to 15 minutes after repeated attempts."
            </li>
        </ul>
    })
}

#[component]
async fn login_form(
    cx: &Cx,
    username: &str,
    title: Option<String>,
    detail: Option<String>,
) -> Result<impl View> {
    let retry = title.is_some();
    Ok(view! {
        <div class="layout-login">
            <aside class="layout-login-context" aria-labelledby="login-context-heading">
                brand_lockup()
                <div class="stack-sm">
                    <h2 class="t-h1" id="login-context-heading">"Sign in to Bunsho"</h2>
                    <p class="muted">"Use the operator credentials created with the CLI."</p>
                </div>
                <div class="layout-login-context-help stack-sm">
                    <h3 class="t-h3">"Trouble signing in?"</h3>
                    login_help()
                </div>
            </aside>
            <main class="layout-login-access" aria-labelledby="login-card-title">
                <div class="layout-login-panel stack">
                    <div class="layout-login-mobile">
                        brand_lockup()
                    </div>
                    <div class="card" data-slot="card">
                        <div class="card-header" data-slot="card-header">
                            <h1 class="t-h3" id="login-card-title">"Sign in"</h1>
                        </div>
                        <div class="card-body" data-slot="card-content">
                            <form class="stack" method="post" action=(href!(login))>
                                if let Some(alert_title) = title {
                                    <div class="alert alert-danger" data-slot="alert" data-variant="error" role="alert">
                                        <div class="alert-content">
                                            <div class="alert-title">(alert_title)</div>
                                            if let Some(alert_detail) = detail {
                                                <div class="alert-body">(alert_detail)</div>
                                            }
                                        </div>
                                    </div>
                                }
                                <div class="field">
                                    <label for="username">"Username"</label>
                                    <input
                                        id="username"
                                        name="username"
                                        class="input"
                                        value=(username)
                                        autocomplete="username"
                                        autocapitalize="none"
                                        spellcheck="false"
                                        required=(true)
                                        autofocus=(!retry)
                                    >
                                </div>
                                <div class="field">
                                    <label for="password">"Password"</label>
                                    <input
                                        id="password"
                                        name="password"
                                        class="input"
                                        type="password"
                                        autocomplete="current-password"
                                        required=(true)
                                        autofocus=(retry)
                                    >
                                </div>
                                <button type="submit" class="btn btn-primary btn-block">"Sign in"</button>
                                <details class="disclosure layout-login-mobile" data-slot="disclosure">
                                    <summary>"Trouble signing in?"</summary>
                                    <div class="disclosure-content">
                                        login_help()
                                    </div>
                                </details>
                            </form>
                        </div>
                    </div>
                </div>
            </main>
        </div>
    })
}

#[route(POST "/logout")]
async fn logout(cx: &Cx) -> Result<SeeOther> {
    let cookies = auth(cx).logout(headers(cx)).await?;
    response_headers(cx).extend(cookies);
    Ok(see_other(href!(login_page).resolve(cx)))
}

#[route(GET "/app.css")]
async fn stylesheet(cx: &Cx) -> Result<Css<&'static str>> {
    let _ = cx;
    Ok(Css(concat!(
        include_str!("../assets/kiso/tokens.css"),
        "\n",
        include_str!("../assets/kiso/ui.css"),
        "\n",
        include_str!("../assets/app.css"),
    )))
}
