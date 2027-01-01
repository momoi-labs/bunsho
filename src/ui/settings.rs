use bunsho_core::tokens::{
    Scope, TokenError, TokenInfo, create_token_for, list_tokens_for, revoke_token_for,
};
use makami::password::PasswordError;
use makami::postgres::StoreError;
use serde::Deserialize;
use sqlx::types::chrono::Utc;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::request::{extensions, headers};
use topcoat::router::response::response_headers;
use topcoat::router::{StatusCode, header, href, page, path_param, query_params, route};
use topcoat::view::{View, component, view};

use super::shell::{Nav, console_shell};
use super::{PasswordRateLimited, alert, auth, client_ip, operator, pool, timestamp};
use crate::auth::PasswordChange;

path_param!(token_id);

#[query_params]
pub(super) struct SettingsQuery {
    password: Option<String>,
}

struct Notice {
    tone: &'static str,
    title: String,
    detail: Option<String>,
}

#[derive(Default)]
struct TokenDraft {
    name: String,
    read: bool,
    write: bool,
    expires_days: String,
}

#[page("/settings")]
pub(crate) async fn settings(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let updated = query_params::<SettingsQuery>(cx)
        .ok()
        .is_some_and(|q| q.password.as_deref() == Some("updated"));
    let limited = extensions(cx).get::<PasswordRateLimited>().is_some();
    let (status, password_notice) = if limited {
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some(Notice {
                tone: "danger",
                title: "Too many attempts".to_owned(),
                detail: Some("Wait a few minutes and try again.".to_owned()),
            }),
        )
    } else {
        (
            StatusCode::OK,
            updated.then(|| Notice {
                tone: "success",
                title: "Password updated".to_owned(),
                detail: Some("Other sessions were signed out.".to_owned()),
            }),
        )
    };
    let tokens = list_tokens_for(pool(cx), operator.id).await?;
    Ok(view! {
        (status)
        console_shell(username: &operator.username, active: Nav::Settings, page_title: "Settings",
            settings_view(tokens: tokens, secret: None, token_notice: None, password_notice: password_notice,
                draft: TokenDraft { read: true, ..TokenDraft::default() })
        )
    })
}

#[component]
async fn settings_view(
    cx: &Cx,
    tokens: Vec<TokenInfo>,
    secret: Option<String>,
    token_notice: Option<Notice>,
    password_notice: Option<Notice>,
    draft: TokenDraft,
) -> Result<impl View> {
    let now = Utc::now();
    Ok(view! {
        <div class="page-header" data-slot="page-header">
            <h1 class="t-h1" data-slot="page-header-title">"Settings"</h1>
        </div>
        <div class="settings-layout stack">
            <section class="card" data-slot="card" aria-labelledby="tokens-heading">
                <div class="card-header" data-slot="card-header">
                    <h2 class="t-h3" id="tokens-heading">"API tokens"</h2>
                    <p class="muted">"Bearer tokens for the REST API and MCP. Revoking a token takes effect immediately."</p>
                </div>
                <div class="card-body stack" data-slot="card-content">
                    if let Some(secret) = secret {
                        <div class="alert alert-warning" data-slot="alert" role="status">
                            <div class="alert-content">
                                <div class="alert-title">"Copy this token now"</div>
                                <div class="alert-body stack-sm">
                                    <p>"It will not be shown again."</p>
                                    <code class="token-secret t-mono">(secret)</code>
                                </div>
                            </div>
                        </div>
                    }
                    if let Some(notice) = token_notice {
                        alert(tone: notice.tone, title: &notice.title, detail: notice.detail)
                    }
                    if tokens.is_empty() {
                        <p class="muted">"No tokens yet."</p>
                    } else {
                        <div class="table-wrap">
                            <div class="table-scroll">
                                <table class="table" data-density="compact">
                                    <thead>
                                        <tr>
                                            <th scope="col">"Name"</th>
                                            <th scope="col">"Scopes"</th>
                                            <th scope="col">"Created"</th>
                                            <th scope="col">"Last used"</th>
                                            <th scope="col">"Expires"</th>
                                            <th scope="col">"Status"</th>
                                        </tr>
                                    </thead>
                                    <tbody>
                                        for token in tokens {
                                            token_row(token: token, now: now)
                                        }
                                    </tbody>
                                </table>
                            </div>
                        </div>
                    }
                    <form class="form stack-sm token-form" method="post" action=(href!(create_token))>
                        <h3 class="t-label">"Create a token"</h3>
                        <div class="field">
                            <label for="token-name">"Name"</label>
                            <input id="token-name" name="name" class="input" value=(draft.name.as_str()) required=(true)>
                        </div>
                        <fieldset class="field token-scopes">
                            <legend>"Scopes"</legend>
                            <label class="check">
                                <input type="checkbox" name="read" value="on" checked=(draft.read)>
                                <span class="check-text">"Read"</span>
                            </label>
                            <label class="check">
                                <input type="checkbox" name="write" value="on" checked=(draft.write)>
                                <span class="check-text">"Write"</span>
                            </label>
                        </fieldset>
                        <div class="field">
                            <label for="expires-days">"Expires in days"</label>
                            <input id="expires-days" name="expires_days" class="input" type="number" min="1" inputmode="numeric" value=(draft.expires_days.as_str())>
                            <p class="field-hint">"Leave blank for no expiry."</p>
                        </div>
                        <div class="form-actions">
                            <button type="submit" class="btn btn-primary">"Create token"</button>
                        </div>
                    </form>
                </div>
            </section>
            <section class="card" data-slot="card" aria-labelledby="password-heading">
                <div class="card-header" data-slot="card-header">
                    <h2 class="t-h3" id="password-heading">"Password"</h2>
                    <p class="muted">"Changing it keeps this session and signs out every other one."</p>
                </div>
                <div class="card-body" data-slot="card-content">
                    <form class="form stack-sm" method="post" action=(href!(change_password))>
                        if let Some(notice) = password_notice {
                            alert(tone: notice.tone, title: &notice.title, detail: notice.detail)
                        }
                        <div class="field">
                            <label for="current_password">"Current password"</label>
                            <input id="current_password" name="current_password" class="input" type="password" autocomplete="current-password" required=(true)>
                        </div>
                        <div class="field">
                            <label for="new_password">"New password"</label>
                            <input id="new_password" name="new_password" class="input" type="password" autocomplete="new-password" required=(true)>
                        </div>
                        <div class="field">
                            <label for="confirm_password">"Confirm new password"</label>
                            <input id="confirm_password" name="confirm_password" class="input" type="password" autocomplete="new-password" required=(true)>
                        </div>
                        <div class="form-actions">
                            <button type="submit" class="btn btn-primary">"Change password"</button>
                        </div>
                    </form>
                </div>
            </section>
        </div>
    })
}

#[component]
async fn token_row(
    cx: &Cx,
    token: TokenInfo,
    now: sqlx::types::chrono::DateTime<Utc>,
) -> Result<impl View> {
    let scopes = token
        .scopes
        .iter()
        .map(Scope::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let created = timestamp(&token.created_at);
    let last_used = token
        .last_used_at
        .as_ref()
        .map_or_else(|| "Never".to_owned(), timestamp);
    let expires = token
        .expires_at
        .as_ref()
        .map_or_else(|| "Never".to_owned(), timestamp);
    let revoked = token.revoked_at.is_some();
    let (status, tone) = if revoked {
        ("Revoked", "badge badge-neutral")
    } else if token.expires_at.is_some_and(|at| at <= now) {
        ("Expired", "badge badge-warning")
    } else {
        ("Active", "badge badge-success")
    };
    let id = token.id.to_string();
    let label = format!("Revoke {}", token.name);
    let warning = format!(
        "Revoking “{}” takes effect immediately and cannot be undone.",
        token.name
    );
    Ok(view! {
        <tr>
            <td>(token.name.as_str())</td>
            <td class="t-metadata">(scopes)</td>
            <td class="t-metadata nowrap">(created)</td>
            <td class="t-metadata nowrap">(last_used)</td>
            <td class="t-metadata nowrap">(expires)</td>
            <td><span class=(tone)>(status)</span></td>
        </tr>
        if !revoked {
            <tr class="confirm-row">
                <td colspan="6">
                    <details class="disclosure" data-slot="disclosure">
                        <summary>(label.as_str())</summary>
                        <div class="disclosure-content stack-sm">
                            <p>(warning)</p>
                            <form method="post" action=(href!(revoke_token, token_id: id.as_str()))>
                                <button type="submit" class="btn btn-danger btn-sm">(label.as_str())</button>
                            </form>
                        </div>
                    </details>
                </td>
            </tr>
        }
    })
}

#[derive(Deserialize)]
pub(super) struct TokenForm {
    #[serde(default)]
    name: String,
    read: Option<String>,
    write: Option<String>,
    #[serde(default)]
    expires_days: String,
}

#[page(POST "/settings/tokens")]
pub(super) async fn create_token(cx: &Cx, Form(form): Form<TokenForm>) -> Result<impl View> {
    let operator = operator(cx).await?;
    let mut scopes = Vec::new();
    if form.read.is_some() {
        scopes.push(Scope::Read);
    }
    if form.write.is_some() {
        scopes.push(Scope::Write);
    }
    let days = form.expires_days.trim();
    let expires = if days.is_empty() {
        Ok(None)
    } else {
        days.parse::<i32>().map(Some)
    };
    let name = form.name.trim().to_owned();
    let draft = TokenDraft {
        name: name.clone(),
        read: form.read.is_some(),
        write: form.write.is_some(),
        expires_days: days.to_owned(),
    };
    let outcome = match expires {
        Err(_) => Err(TokenError::InvalidExpiry),
        Ok(expires) => create_token_for(pool(cx), operator.id, &name, &scopes, expires).await,
    };
    let (status, secret, notice, draft) = match outcome {
        Ok(created) => (
            StatusCode::OK,
            Some(created.secret.expose().to_owned()),
            Some(Notice {
                tone: "success",
                title: format!("Token “{}” created", created.info.name),
                detail: None,
            }),
            TokenDraft {
                read: true,
                ..TokenDraft::default()
            },
        ),
        Err(TokenError::Database(err)) => return Err(TokenError::Database(err).into()),
        Err(error) => {
            let detail = match error {
                TokenError::BlankName => "Give the token a name.",
                TokenError::InvalidScopes => "Pick at least one scope.",
                TokenError::InvalidExpiry => "Expiry must be between 1 and 3650 days.",
                TokenError::DuplicateName => {
                    "A token with this name is not revoked yet. Expired tokens keep their name until you revoke them."
                }
                _ => "Try again.",
            };
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                None,
                Some(Notice {
                    tone: "danger",
                    title: "The token was not created".to_owned(),
                    detail: Some(detail.to_owned()),
                }),
                draft,
            )
        }
    };
    let tokens = list_tokens_for(pool(cx), operator.id).await?;
    Ok(view! {
        (status)
        console_shell(username: &operator.username, active: Nav::Settings, page_title: "Settings",
            settings_view(tokens: tokens, secret: secret, token_notice: notice, password_notice: None, draft: draft)
        )
    })
}

#[route(GET "/settings/tokens")]
pub(super) async fn tokens_fallback(cx: &Cx) -> Result<SeeOther> {
    Ok(see_other(href!(settings).resolve(cx)))
}

#[route(GET "/settings/password")]
pub(super) async fn password_fallback(cx: &Cx) -> Result<SeeOther> {
    Ok(see_other(href!(settings).resolve(cx)))
}

#[route(POST "/settings/tokens/{token_id}/revoke")]
pub(super) async fn revoke_token(cx: &Cx) -> Result<SeeOther> {
    let operator = operator(cx).await?;
    match revoke_token_for(pool(cx), operator.id, token_id(cx)).await {
        Ok(()) | Err(TokenError::NotFound) => Ok(see_other(href!(settings).resolve(cx))),
        Err(other) => Err(other.into()),
    }
}

#[derive(Deserialize)]
pub(super) struct PasswordForm {
    #[serde(default)]
    current_password: String,
    #[serde(default)]
    new_password: String,
    #[serde(default)]
    confirm_password: String,
}

#[page(POST "/settings/password")]
pub(super) async fn change_password(cx: &Cx, Form(form): Form<PasswordForm>) -> Result<impl View> {
    let operator = operator(cx).await?;
    let (status, title, detail) = if form.new_password != form.confirm_password {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Passwords do not match",
            "Type the same new password twice.".to_owned(),
        )
    } else {
        match auth(cx)
            .change_password(
                operator.id,
                form.current_password,
                form.new_password,
                headers(cx),
                client_ip(cx),
            )
            .await
        {
            Ok(PasswordChange::Changed) => {
                return Err(
                    see_other(format!("{}?password=updated", href!(settings).resolve(cx))).into(),
                );
            }
            Ok(PasswordChange::Refused) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Wrong current password",
                "Check it and try again.".to_owned(),
            ),
            Err(StoreError::RateLimited(limit)) => {
                let seconds = limit.retry_after_secs().max(1);
                response_headers(cx).append(header::RETRY_AFTER, seconds.into());
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    "Too many attempts",
                    format!("Try again in {seconds} s."),
                )
            }
            Err(StoreError::Password(PasswordError::Busy { retry_after })) => {
                let seconds = retry_after.as_secs().max(1);
                response_headers(cx).append(header::RETRY_AFTER, seconds.into());
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    "Server busy",
                    format!("Try again in {seconds} s."),
                )
            }
            Err(StoreError::Password(policy)) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "New password rejected",
                policy.to_string(),
            ),
            Err(other) => return Err(other.into()),
        }
    };
    let tokens = list_tokens_for(pool(cx), operator.id).await?;
    Ok(view! {
        (status)
        console_shell(username: &operator.username, active: Nav::Settings, page_title: "Settings",
            settings_view(tokens: tokens, secret: None, token_notice: None,
                password_notice: Some(Notice { tone: "danger", title: title.to_owned(), detail: Some(detail) }),
                draft: TokenDraft { read: true, ..TokenDraft::default() })
        )
    })
}
