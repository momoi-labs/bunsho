//! The HTTP surface: health checks beside the protected browser UI.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::handler::Handler;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{MethodRouter, any_service, get};
use makami::axum::{
    CspPolicy, ProtectConfig, ProtectLayer, RouteLimits, RouteRule, TrustedProxies,
};
use makami::cookie::CookieError;
use sqlx::PgPool;
use topcoat::router::tower::TowerService;

use crate::auth::Auth;
use crate::config::PublicUrl;
use crate::{api, mcp, ui};

const CSP: &str = "default-src 'none'; style-src 'self'; img-src 'self' data:; form-action 'self'; \
                   base-uri 'none'; frame-ancestors 'none'";

/// Build the whole application.
///
/// Serve it with `into_make_service_with_connect_info::<SocketAddr>()`: the
/// per-address limits need the peer address.
pub fn router(
    pool: PgPool,
    public_url: &PublicUrl,
    trusted_proxies: TrustedProxies,
) -> Result<Router, CookieError> {
    let api = api::router(
        pool.clone(),
        trusted_proxies.clone(),
        public_url.is_secure(),
    );
    let mcp = mcp::router(pool.clone(), public_url, trusted_proxies.clone());
    let auth = Auth::new(pool.clone(), public_url.is_secure())?;
    let limits = RouteLimits::new(vec![
        RouteRule::new(Method::POST, "/login", 20, Duration::from_mins(15)),
        RouteRule::new(Method::POST, "/password/setup", 20, Duration::from_mins(15)),
        RouteRule::new(
            Method::POST,
            "/settings/password",
            20,
            Duration::from_mins(15),
        ),
        RouteRule::new(
            Method::POST,
            "/settings/tokens",
            30,
            Duration::from_mins(15),
        ),
    ]);
    let protect = ProtectConfig::new(
        [public_url.origin()],
        trusted_proxies,
        public_url.is_secure(),
    )
    // makami guards only these prefixes against CSRF. Forms post to any path here.
    .with_api_prefixes(["/"])
    .with_hsts(HeaderValue::from_static("max-age=31536000"))
    .with_csp(CspPolicy::enforced(HeaderValue::from_static(CSP)))
    .with_route_limits(Arc::new(limits));

    let protected = Router::new()
        .fallback_service(TowerService::new(ui::router(auth, pool.clone())))
        .layer(ProtectLayer::new(protect));
    let browser =
        Router::new()
            .fallback_service(protected.clone())
            .layer(middleware::from_fn_with_state(
                any_service(protected),
                limited_form_page,
            ));

    Ok(Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .with_state(pool)
        .merge(browser)
        .merge(api)
        .merge(mcp))
}

async fn limited_form_page(
    State(browser): State<MethodRouter>,
    request: Request,
    next: Next,
) -> Response {
    let form = match (request.method(), request.uri().path()) {
        (&Method::POST, "/login") => Some((ui::LimitedForm::Login, "/login")),
        (&Method::POST, "/password/setup") => Some((ui::LimitedForm::Setup, "/password/setup")),
        (&Method::POST, "/settings/tokens") => Some((ui::LimitedForm::Token, "/settings")),
        (&Method::POST, "/settings/password") => Some((ui::LimitedForm::Password, "/settings")),
        _ => None,
    };
    let parts = form.map(|form| {
        (
            form,
            request.headers().clone(),
            request.extensions().clone(),
        )
    });
    let limited = next.run(request).await;
    let Some(((form, page), headers, extensions)) = parts else {
        return limited;
    };
    if limited.status() != StatusCode::TOO_MANY_REQUESTS
        || limited
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|value| value.as_bytes().starts_with(b"text/html"))
    {
        return limited;
    }
    let retry = limited.headers().get(header::RETRY_AFTER).cloned();
    let retry_after = retry
        .as_ref()
        .and_then(|value| value.to_str().ok()?.parse().ok())
        .unwrap_or(15 * 60);
    let mut page = Request::get(page)
        .body(Body::empty())
        .expect("static request");
    *page.headers_mut() = headers;
    *page.extensions_mut() = extensions;
    page.headers_mut().remove(header::CONTENT_LENGTH);
    page.headers_mut().remove(header::CONTENT_TYPE);
    page.extensions_mut()
        .insert(ui::RateLimited { form, retry_after });
    let mut response = browser.call(page, ()).await;
    if response.status() != StatusCode::TOO_MANY_REQUESTS {
        return limited;
    }
    if let Some(retry) = retry {
        response.headers_mut().insert(header::RETRY_AFTER, retry);
    }
    response
}

/// Ready means PostgreSQL answers, and answers soon.
async fn readyz(State(pool): State<PgPool>) -> (StatusCode, &'static str) {
    let ping = sqlx::query("SELECT 1").execute(&pool);
    match tokio::time::timeout(Duration::from_secs(2), ping).await {
        Ok(Ok(_)) => (StatusCode::OK, "ok"),
        Ok(Err(err)) => {
            tracing::error!(error = %err, "database is unavailable");
            (StatusCode::SERVICE_UNAVAILABLE, "database unavailable")
        }
        Err(_) => {
            tracing::error!("database did not answer in time");
            (StatusCode::SERVICE_UNAVAILABLE, "database unavailable")
        }
    }
}
