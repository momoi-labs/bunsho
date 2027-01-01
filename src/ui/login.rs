use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::request::headers;
use topcoat::router::response::response_headers;
use topcoat::router::{StatusCode, header, href, page, route};
use topcoat::view::{View, component, view};

use super::entries::home;
use super::shell::brand_lockup;
use super::{auth, client_ip};
use crate::auth::Login;

#[page("/login")]
pub(crate) async fn login_page(cx: &Cx) -> Result<impl View> {
    if auth(cx).operator(headers(cx)).await?.is_some() {
        return Err(see_other(href!(home).resolve(cx)).into());
    }
    Ok(view! { login_form(username: "", title: None, detail: None) })
}

#[derive(Deserialize)]
pub(super) struct Credentials {
    username: String,
    password: String,
}

#[page(POST "/login")]
pub(super) async fn login(cx: &Cx, Form(credentials): Form<Credentials>) -> Result<impl View> {
    let Credentials { username, password } = credentials;
    let client_ip = client_ip(cx);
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
                "Run " <code>"bunsho operator reset-password <username>"</code> " on the server."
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
pub(super) async fn logout(cx: &Cx) -> Result<SeeOther> {
    let cookies = auth(cx).logout(headers(cx)).await?;
    response_headers(cx).extend(cookies);
    Ok(see_other(href!(login_page).resolve(cx)))
}
