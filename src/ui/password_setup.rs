use makami::password::PasswordError;
use makami::postgres::StoreError;
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{forbidden, see_other};
use topcoat::router::request::{headers, method};
use topcoat::router::response::response_headers;
use topcoat::router::{Method, StatusCode, header, href, page};
use topcoat::view::{View, component, view};

use super::settings::new_password_fields;
use super::shell::brand_lockup;
use super::{
    LimitedForm, alert, auth, document, home_href, logout_href, rate_limited, session,
    signed_in_user, wait,
};
use crate::auth::{PasswordChange, SessionUser};

pub(super) async fn setup_user(cx: &Cx) -> Result<SessionUser> {
    let user = session(cx).await?;
    if user.must_change_password {
        return Ok(user);
    }
    if matches!(*method(cx), Method::GET | Method::HEAD) {
        return Err(see_other(home_href(cx)).into());
    }
    Err(forbidden().into())
}

#[page("/password/setup")]
pub(super) async fn setup(cx: &Cx) -> Result<impl View> {
    let retry = rate_limited(cx)
        .filter(|limit| limit.form == LimitedForm::Setup)
        .map(|limit| limit.retry_after);
    Ok(view! { setup_form(retry: retry) })
}

#[derive(Deserialize)]
pub(super) struct SetupForm {
    #[serde(default)]
    new_password: String,
    #[serde(default)]
    confirm_password: String,
}

#[page(POST "/password/setup")]
pub(super) async fn save(cx: &Cx, Form(form): Form<SetupForm>) -> Result<impl View> {
    let mut new_error = None;
    let mut confirm_error = None;
    let mut retry = None;
    if form.new_password != form.confirm_password {
        confirm_error = Some("Does not match the new password.");
    } else {
        match auth(cx)
            .set_initial_password(signed_in_user(cx).id, form.new_password, headers(cx))
            .await
        {
            Ok(PasswordChange::Changed) => return Err(see_other(home_href(cx)).into()),
            Ok(PasswordChange::Refused) => return Err(forbidden().into()),
            Err(StoreError::Password(PasswordError::Busy { retry_after })) => {
                let seconds = retry_after.as_secs().max(1);
                response_headers(cx).append(header::RETRY_AFTER, seconds.into());
                retry = Some(seconds);
            }
            Err(StoreError::Password(error)) => new_error = Some(error.to_string()),
            Err(other) => return Err(other.into()),
        }
    }
    Ok(view! { setup_form(new_error: new_error, confirm_error: confirm_error, retry: retry) })
}

#[component]
async fn setup_form(
    cx: &Cx,
    #[default] new_error: Option<String>,
    #[default] confirm_error: Option<&str>,
    #[default] retry: Option<u64>,
) -> Result<impl View> {
    let status = if retry.is_some() {
        StatusCode::TOO_MANY_REQUESTS
    } else if new_error.is_some() || confirm_error.is_some() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    Ok(view! {
        (status)
        document(title: "Set your password",
            <div class="layout-login">
                <aside class="layout-login-context">
                    brand_lockup()
                    <div class="stack-sm">
                        <h2 class="t-h1">"Finish signing in"</h2>
                        <p class="muted">"Your temporary password has been used. Choose a new one to continue."</p>
                    </div>
                </aside>
                <main class="layout-login-access" aria-labelledby="setup-title">
                    <div class="layout-login-panel stack">
                        <div class="layout-login-mobile">brand_lockup()</div>
                        <div class="card" data-slot="card">
                            <div class="card-header" data-slot="card-header">
                                <h1 class="t-h3" id="setup-title">"Set your password"</h1>
                            </div>
                            <div class="card-body stack" data-slot="card-content">
                                if let Some(seconds) = retry {
                                    alert(tone: "danger", title: "Please wait before trying again",
                                        detail: Some(format!("Try again in {}.", wait(seconds))))
                                }
                                <form class="stack" method="post" action=(href!(save))>
                                    new_password_fields(new_error: new_error, confirm_error: confirm_error, focus: true)
                                    <button type="submit" class="btn btn-primary btn-block">"Set password"</button>
                                </form>
                                <form class="stack-sm" method="post" action=(logout_href(cx))>
                                    <p class="field-hint">"If you sign out now, ask an admin for another temporary password."</p>
                                    <button type="submit" class="btn btn-ghost btn-block">"Sign out"</button>
                                </form>
                            </div>
                        </div>
                    </div>
                </main>
            </div>
        )
    })
}
