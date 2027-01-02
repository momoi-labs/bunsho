use bunsho_core::tokens::{
    MAX_EXPIRES_DAYS, Scope, TokenError, TokenInfo, create_token_for, list_tokens_for,
    revoke_token_for,
};
use makami::password::PasswordError;
use makami::postgres::StoreError;
use serde::Deserialize;
use sqlx::types::chrono::{DateTime, Utc};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::request::headers;
use topcoat::router::response::response_headers;
use topcoat::router::{StatusCode, header, href, page, path_param, query_params, route};
use topcoat::view::{View, component, view};

use super::shell::{Nav, confirm_dialog, console_shell, icon_ban};
use super::{LimitedForm, alert, auth, client_ip, operator, pool, rate_limited, timestamp, wait};
use crate::auth::PasswordChange;

path_param!(token_id);

#[query_params]
pub(super) struct SettingsQuery {
    password: Option<String>,
}

struct Notice {
    tone: &'static str,
    title: &'static str,
    detail: String,
}

struct Secret {
    name: String,
    value: String,
}

struct TokenDraft {
    name: String,
    read: bool,
    write: bool,
    expires_days: String,
    name_error: Option<&'static str>,
    scopes_error: Option<&'static str>,
    expires_error: Option<String>,
}

impl Default for TokenDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            read: true,
            write: false,
            expires_days: String::new(),
            name_error: None,
            scopes_error: None,
            expires_error: None,
        }
    }
}

#[derive(Default)]
struct PasswordErrors {
    current: Option<&'static str>,
    new: Option<String>,
    confirm: Option<&'static str>,
}

fn password_limited(seconds: u64) -> Notice {
    Notice {
        tone: "danger",
        title: "Too many password attempts",
        detail: format!(
            "Try again in {}. Other sessions were not signed out.",
            wait(seconds)
        ),
    }
}

#[page("/settings")]
pub(crate) async fn settings(cx: &Cx) -> Result<impl View> {
    let operator = operator(cx).await?;
    let updated = query_params::<SettingsQuery>(cx)
        .ok()
        .is_some_and(|q| q.password.as_deref() == Some("updated"));
    let mut status = StatusCode::OK;
    let mut token_notice = None;
    let mut password_notice = updated.then(|| Notice {
        tone: "success",
        title: "Password updated",
        detail: "Other sessions were signed out.".to_owned(),
    });
    if let Some(limited) = rate_limited(cx) {
        status = StatusCode::TOO_MANY_REQUESTS;
        if limited.form == LimitedForm::Password {
            password_notice = Some(password_limited(limited.retry_after));
        } else {
            token_notice = Some(Notice {
                tone: "danger",
                title: "Too many attempts",
                detail: format!(
                    "Wait {} before creating another token.",
                    wait(limited.retry_after)
                ),
            });
        }
    }
    let tokens = list_tokens_for(pool(cx), operator.id).await?;
    Ok(view! {
        (status)
        console_shell(username: &operator.username, active: Nav::Settings, page_title: "Settings",
            settings_view(
                tokens: tokens,
                token_notice: token_notice,
                password_notice: password_notice,
                draft: TokenDraft::default(),
            )
        )
    })
}

#[component]
async fn settings_view(
    cx: &Cx,
    tokens: Vec<TokenInfo>,
    #[default] secret: Option<Secret>,
    #[default] token_notice: Option<Notice>,
    #[default] password_notice: Option<Notice>,
    draft: TokenDraft,
    #[default] errors: PasswordErrors,
) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <div class="page-header" data-slot="page-header">
            <h1 class="t-h1" data-slot="page-header-title">"Settings"</h1>
        </div>
        <div class="settings-layout settings-split">
            <section class="settings-section" aria-labelledby="tokens-heading">
                <div class="settings-section-aside">
                    <h2 class="settings-section-title" id="tokens-heading">"API tokens"</h2>
                    <p class="settings-section-description">"Bearer tokens for the REST API and MCP. Revoking a token takes effect immediately."</p>
                </div>
                <div class="card settings-group" data-slot="card">
                    if let Some(secret) = secret {
                        secret_alert(secret: secret)
                    }
                    if let Some(notice) = token_notice {
                        alert(tone: notice.tone, title: notice.title, detail: Some(notice.detail), id: Some("token-error"), in_card: true)
                    }
                    token_table(tokens: &tokens)
                    token_form(draft: draft)
                    for token in tokens.iter().filter(|token| token.revoked_at.is_none()) {
                        revoke_dialog(token: token)
                    }
                </div>
            </section>
            <section class="settings-section" aria-labelledby="password-heading">
                <div class="settings-section-aside">
                    <h2 class="settings-section-title" id="password-heading">"Password"</h2>
                    <p class="settings-section-description">"Changing it signs out every other session. This one stays signed in."</p>
                </div>
                <div class="card settings-group" data-slot="card">
                    if let Some(notice) = password_notice {
                        alert(tone: notice.tone, title: notice.title, detail: Some(notice.detail), id: Some("password-notice"), in_card: true)
                    }
                    password_form(errors: errors)
                </div>
            </section>
        </div>
    })
}

#[component]
async fn secret_alert(cx: &Cx, secret: Secret) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <div class="alert alert-warning alert-rail settings-card-alert" data-slot="alert" role="status" id="token-created" tabindex="-1">
            <div class="alert-content">
                <div class="alert-title">"Token “" (secret.name) "” created. Copy it now."</div>
                <div class="alert-body stack-sm">
                    <p>"You won’t see it again after you leave this page."</p>
                    <code class="token-secret t-mono">(secret.value)</code>
                </div>
            </div>
        </div>
    })
}

#[component]
async fn token_table(cx: &Cx, tokens: &[TokenInfo]) -> Result<impl View> {
    let _ = cx;
    let now = Utc::now();
    Ok(view! {
        if tokens.is_empty() {
            <p class="muted settings-empty">"No tokens yet."</p>
        } else {
            <div class="table-wrap" data-frame="none">
                <div class="table-scroll" tabindex="0" role="region" aria-label="API tokens">
                    <table class="table" data-density="compact">
                        <caption class="sr-only">"API tokens"</caption>
                        <thead>
                            <tr>
                                <th scope="col">"Name"</th>
                                <th scope="col">"Status"</th>
                                <th scope="col">"Scopes"</th>
                                <th scope="col">"Created"</th>
                                <th scope="col">"Last used"</th>
                                <th scope="col">"Expires"</th>
                                <th scope="col" class="t-right"><span class="sr-only">"Actions"</span></th>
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
    })
}

#[component]
async fn token_row(cx: &Cx, token: &TokenInfo, now: DateTime<Utc>) -> Result<impl View> {
    let _ = cx;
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
    let expires = token.expires_at.as_ref().map_or_else(
        || "Never".to_owned(),
        |at| at.format("%Y-%m-%d").to_string(),
    );
    let revoked = token.revoked_at.is_some();
    let (status, tone) = if revoked {
        ("Revoked", "badge badge-neutral")
    } else if token.expires_at.is_some_and(|at| at <= now) {
        ("Expired", "badge badge-warning")
    } else {
        ("Active", "badge badge-success")
    };
    let dialog = format!("revoke-{}", token.id);
    let label = format!("Revoke {}", token.name);
    Ok(view! {
        <tr>
            <td class="nowrap">(token.name.as_str())</td>
            <td><span class=(tone)>(status)</span></td>
            <td class="t-metadata">(scopes)</td>
            <td class="t-metadata nowrap">(created)</td>
            <td class="t-metadata nowrap">(last_used)</td>
            <td class="t-metadata nowrap">(expires)</td>
            <td class="t-right nowrap">
                if !revoked {
                    <button type="button" class="btn btn-danger-ghost btn-sm" popovertarget=(dialog) aria-label=(label)>
                        icon_ban()
                        <span>"Revoke"</span>
                    </button>
                }
            </td>
        </tr>
    })
}

#[component]
async fn revoke_dialog(cx: &Cx, token: &TokenInfo) -> Result<impl View> {
    let token_id = token.id.to_string();
    let id = format!("revoke-{token_id}");
    let title = format!("Revoke token “{}”", token.name);
    let action = href!(revoke_token, token_id: token_id.as_str())
        .resolve(cx)
        .to_string();
    Ok(view! {
        confirm_dialog(id: &id, title: &title, action: &action, submit: "Revoke token",
            <p>"Revoking takes effect immediately and cannot be undone. Clients using “" (token.name.as_str()) "” stop working."</p>
        )
    })
}

#[component]
async fn token_form(cx: &Cx, draft: TokenDraft) -> Result<impl View> {
    let name_invalid = draft.name_error.is_some();
    let expires_invalid = draft.expires_error.is_some();
    let scopes_invalid = draft.scopes_error.is_some();
    let expires_described = if expires_invalid {
        "expires-days-hint expires-days-error"
    } else {
        "expires-days-hint"
    };
    let scopes_described = if scopes_invalid {
        "token-scopes-hint token-scopes-error"
    } else {
        "token-scopes-hint"
    };
    Ok(view! {
        <form class="form token-form settings-card-form" method="post" action=(href!(create_token)) aria-labelledby="create-token-heading">
            <div class="form-body">
                <h3 class="t-h3" id="create-token-heading">"Create a token"</h3>
                <div class="settings-fields token-fields">
                    <div class="field">
                        <label for="token-name">"Name"</label>
                        <input
                            id="token-name"
                            name="name"
                            class="input"
                            value=(draft.name)
                            required=(true)
                            maxlength="64"
                            autocapitalize="off"
                            spellcheck="false"
                            placeholder="e.g. laptop-mcp"
                            autofocus=(name_invalid)
                            if name_invalid { aria-invalid="true" }
                            if name_invalid { aria-describedby="token-name-error" }
                        >
                        if let Some(message) = draft.name_error {
                            <p class="field-error" id="token-name-error">(message)</p>
                        }
                    </div>
                    <div class="field">
                        <label for="expires-days">"Expires in days"</label>
                        <input
                            id="expires-days"
                            name="expires_days"
                            class="input"
                            type="number"
                            min="1"
                            max=(MAX_EXPIRES_DAYS.to_string())
                            inputmode="numeric"
                            placeholder="No expiry"
                            value=(draft.expires_days)
                            aria-describedby=(expires_described)
                            autofocus=(expires_invalid && !name_invalid)
                            if expires_invalid { aria-invalid="true" }
                        >
                        if let Some(message) = draft.expires_error {
                            <p class="field-error" id="expires-days-error">(message)</p>
                        }
                        <p class="field-hint" id="expires-days-hint">
                            "Leave blank for no expiry. "
                            <span class="nowrap">"Up to " (MAX_EXPIRES_DAYS.to_string()) "."</span>
                        </p>
                    </div>
                </div>
                <fieldset class="field token-scopes" aria-describedby=(scopes_described)>
                    <legend class="label">"Scopes"</legend>
                    <div class="token-scopes-options">
                        <label class="check">
                            <input
                                type="checkbox"
                                name="read"
                                value="on"
                                checked=(draft.read)
                                autofocus=(scopes_invalid && !name_invalid && !expires_invalid)
                                if scopes_invalid { aria-invalid="true" }
                            >
                            <span class="check-text">"Read"</span>
                        </label>
                        <label class="check">
                            <input type="checkbox" name="write" value="on" checked=(draft.write)>
                            <span class="check-text">"Write"</span>
                        </label>
                    </div>
                    if let Some(message) = draft.scopes_error {
                        <p class="field-error" id="token-scopes-error">(message)</p>
                    }
                    <p class="field-hint" id="token-scopes-hint">"Read searches and reads entries. Write creates, edits and archives them."</p>
                </fieldset>
            </div>
            <div class="form-actions">
                <div class="form-actions-buttons">
                    <button type="submit" class="btn btn-primary">"Create token"</button>
                </div>
            </div>
        </form>
    })
}

#[component]
async fn password_form(cx: &Cx, errors: PasswordErrors) -> Result<impl View> {
    let current_invalid = errors.current.is_some();
    let new_invalid = errors.new.is_some();
    let confirm_invalid = errors.confirm.is_some();
    let new_described = if new_invalid {
        "new_password-hint new_password-error"
    } else {
        "new_password-hint"
    };
    Ok(view! {
        <form class="form settings-card-form" method="post" action=(href!(change_password)) aria-labelledby="password-heading">
            <div class="form-body">
                <div class="settings-fields">
                    <div class="field">
                        <label for="current_password">"Current password"</label>
                        <input
                            id="current_password"
                            name="current_password"
                            class="input"
                            type="password"
                            autocomplete="current-password"
                            required=(true)
                            autofocus=(current_invalid)
                            if current_invalid { aria-invalid="true" }
                            if current_invalid { aria-describedby="current_password-error" }
                        >
                        if let Some(message) = errors.current {
                            <p class="field-error" id="current_password-error">(message)</p>
                        }
                    </div>
                </div>
                <hr class="separator">
                <div class="settings-fields">
                    <div class="field">
                        <label for="new_password">"New password"</label>
                        <input
                            id="new_password"
                            name="new_password"
                            class="input"
                            type="password"
                            autocomplete="new-password"
                            required=(true)
                            minlength="12"
                            aria-describedby=(new_described)
                            autofocus=(new_invalid)
                            if new_invalid { aria-invalid="true" }
                        >
                        if let Some(message) = errors.new {
                            <p class="field-error" id="new_password-error">(message)</p>
                        }
                        <p class="field-hint" id="new_password-hint">"At least 12 characters."</p>
                    </div>
                    <div class="field">
                        <label for="confirm_password">"Confirm new password"</label>
                        <input
                            id="confirm_password"
                            name="confirm_password"
                            class="input"
                            type="password"
                            autocomplete="new-password"
                            required=(true)
                            autofocus=(confirm_invalid)
                            if confirm_invalid { aria-invalid="true" }
                            if confirm_invalid { aria-describedby="confirm_password-error" }
                        >
                        if let Some(message) = errors.confirm {
                            <p class="field-error" id="confirm_password-error">(message)</p>
                        }
                    </div>
                </div>
            </div>
            <div class="form-actions">
                <div class="form-actions-buttons">
                    <button type="submit" class="btn btn-primary">"Change password"</button>
                </div>
            </div>
        </form>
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
    let mut draft = TokenDraft {
        name: name.clone(),
        read: form.read.is_some(),
        write: form.write.is_some(),
        expires_days: days.to_owned(),
        ..TokenDraft::default()
    };
    let outcome = match expires {
        Err(_) => Err(TokenError::InvalidExpiry),
        Ok(expires) => create_token_for(pool(cx), operator.id, &name, &scopes, expires).await,
    };
    let (status, secret, notice, draft) = match outcome {
        Ok(created) => (
            StatusCode::OK,
            Some(Secret {
                name: created.info.name,
                value: created.secret.expose().to_owned(),
            }),
            None,
            TokenDraft::default(),
        ),
        Err(error) => {
            let mut detail = "Fix the highlighted fields and try again.";
            match error {
                TokenError::BlankName => draft.name_error = Some("Name cannot be blank."),
                TokenError::DuplicateName => {
                    draft.name_error = Some(
                        "A token with this name is not revoked yet. Expired tokens keep their name until you revoke them.",
                    );
                }
                TokenError::InvalidScopes => draft.scopes_error = Some("Pick at least one scope."),
                TokenError::InvalidExpiry => {
                    draft.expires_error =
                        Some(format!("Enter a number from 1 to {MAX_EXPIRES_DAYS}."));
                }
                TokenError::Database(err) => return Err(TokenError::Database(err).into()),
                _ => detail = "Try again.",
            }
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                None,
                Some(Notice {
                    tone: "danger",
                    title: "The token was not created",
                    detail: detail.to_owned(),
                }),
                draft,
            )
        }
    };
    let tokens = list_tokens_for(pool(cx), operator.id).await?;
    Ok(view! {
        (status)
        console_shell(username: &operator.username, active: Nav::Settings, page_title: "Settings",
            settings_view(tokens: tokens, secret: secret, token_notice: notice, draft: draft)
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
    let refused = |errors| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Notice {
                tone: "danger",
                title: "The password was not changed",
                detail: "Fix the highlighted fields and try again.".to_owned(),
            },
            errors,
        )
    };
    let (status, notice, errors) = if form.new_password != form.confirm_password {
        refused(PasswordErrors {
            confirm: Some("Does not match the new password."),
            ..PasswordErrors::default()
        })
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
            Ok(PasswordChange::Refused) => refused(PasswordErrors {
                current: Some("Wrong current password."),
                ..PasswordErrors::default()
            }),
            Err(StoreError::RateLimited(limit)) => {
                let seconds = limit.retry_after_secs().max(1);
                response_headers(cx).append(header::RETRY_AFTER, seconds.into());
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    password_limited(seconds),
                    PasswordErrors::default(),
                )
            }
            Err(StoreError::Password(PasswordError::Busy { retry_after })) => {
                let seconds = retry_after.as_secs().max(1);
                response_headers(cx).append(header::RETRY_AFTER, seconds.into());
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    Notice {
                        tone: "danger",
                        title: "Server busy",
                        detail: format!("Try again in {}.", wait(seconds)),
                    },
                    PasswordErrors::default(),
                )
            }
            Err(StoreError::Password(policy)) => refused(PasswordErrors {
                new: Some(policy.to_string()),
                ..PasswordErrors::default()
            }),
            Err(other) => return Err(other.into()),
        }
    };
    let tokens = list_tokens_for(pool(cx), operator.id).await?;
    Ok(view! {
        (status)
        console_shell(username: &operator.username, active: Nav::Settings, page_title: "Settings",
            settings_view(
                tokens: tokens,
                password_notice: Some(notice),
                draft: TokenDraft::default(),
                errors: errors,
            )
        )
    })
}
