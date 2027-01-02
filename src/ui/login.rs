use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::request::headers;
use topcoat::router::response::response_headers;
use topcoat::router::{StatusCode, header, href, page, route};
use topcoat::view::{View, component, view};

use super::shell::brand_lockup;
use super::{LimitedForm, alert, auth, client_ip, document, home_href, rate_limited, wait};
use crate::auth::Login;

#[page("/login")]
pub(crate) async fn login_page(cx: &Cx) -> Result<impl View> {
    let limit = rate_limited(cx).filter(|limit| limit.form == LimitedForm::Login);
    let status = if limit.is_some() {
        StatusCode::TOO_MANY_REQUESTS
    } else {
        StatusCode::OK
    };
    let problem = limit.map(|limit| Problem::TryLater(limit.retry_after));
    Ok(view! {
        (status)
        login_form(username: "", problem: problem)
    })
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
    let (status, problem) = match auth(cx)
        .login(&username, password, client_ip, headers(cx))
        .await?
    {
        Login::Accepted {
            cookies,
            must_change_password,
        } => {
            response_headers(cx).extend(cookies);
            if must_change_password {
                return Err(see_other(href!(super::password_setup::setup).resolve(cx)).into());
            }
            return Err(see_other(home_href(cx)).into());
        }
        Login::Refused => (StatusCode::UNPROCESSABLE_ENTITY, Problem::Refused),
        Login::TryLater { seconds } => {
            response_headers(cx).append(header::RETRY_AFTER, seconds.into());
            (StatusCode::TOO_MANY_REQUESTS, Problem::TryLater(seconds))
        }
    };
    Ok(view! {
        (status)
        login_form(username: &username, problem: Some(problem))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Problem {
    Refused,
    TryLater(u64),
}

#[component]
async fn login_help(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <ul class="layout-login-help stack-sm">
            <li>
                <strong>"No admin yet?"</strong>
                " Run " <code>"bunsho operator init <username>"</code> " on the server."
            </li>
            <li>
                <strong>"Forgot your password?"</strong>
                " Ask an admin for a temporary password. On the server, run "
                <code>"bunsho operator reset-password <username>"</code>
            </li>
            <li>
                <strong>"Locked out?"</strong>
                " Wait up to 15 minutes after repeated attempts."
            </li>
        </ul>
    })
}

#[component]
async fn login_form(cx: &Cx, username: &str, problem: Option<Problem>) -> Result<impl View> {
    let refused = problem == Some(Problem::Refused);
    let retry = problem.is_some();
    let message = problem.map(|problem| match problem {
        Problem::Refused => (
            "Wrong username or password",
            "Check both and try again.".to_owned(),
        ),
        Problem::TryLater(seconds) => (
            "Too many sign-in attempts",
            format!(
                "Try again in {}. Your password was not checked.",
                wait(seconds)
            ),
        ),
    });
    Ok(view! {
        document(title: "Sign in",
        <div class="layout-login">
            <aside class="layout-login-context" aria-labelledby="login-context-heading">
                brand_lockup()
                <div class="stack-sm">
                    <h2 class="t-h1" id="login-context-heading">"Sign in to Bunsho"</h2>
                    <p class="muted">"Use your username and password."</p>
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
                                if let Some((title, detail)) = message {
                                    alert(tone: "danger", title: title, detail: Some(detail), id: Some("login-error"))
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
                                        if refused { aria-invalid="true" }
                                        if refused { aria-describedby="password-error" }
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
                                        if refused { aria-invalid="true" }
                                        if refused { aria-describedby="password-error" }
                                    >
                                    if refused {
                                        <p class="field-error" id="password-error">"Wrong username or password."</p>
                                    }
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
        )
    })
}

#[route(POST "/logout")]
pub(super) async fn logout(cx: &Cx) -> Result<SeeOther> {
    let cookies = auth(cx).logout(headers(cx)).await?;
    response_headers(cx).extend(cookies);
    Ok(see_other(href!(login_page).resolve(cx)))
}
