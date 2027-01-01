use std::net::SocketAddr;
use std::sync::Arc;

use axum::Json;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bunsho_core::entries::EntryError;
use bunsho_core::tokens::verify_token;
use makami::axum::{LimitExceeded, RouteLimits, TrustedProxies, resolve_client_ip, single_header};
use serde::Serialize;
use sqlx::PgPool;

pub(crate) struct Limits {
    proxies: TrustedProxies,
    secure: bool,
    routes: RouteLimits,
}

impl Limits {
    pub(crate) fn new(proxies: TrustedProxies, secure: bool, routes: RouteLimits) -> Arc<Self> {
        Arc::new(Self {
            proxies,
            secure,
            routes,
        })
    }

    pub(crate) fn check(
        &self,
        path: &str,
        method: &Method,
        req: &Request,
    ) -> Result<(), LimitExceeded> {
        if let Some(peer) = req.extensions().get::<ConnectInfo<SocketAddr>>()
            && let Some(ip) =
                resolve_client_ip(peer.0.ip(), req.headers(), &self.proxies, self.secure)
        {
            self.routes.check(path, method, ip)?;
        }
        Ok(())
    }
}

pub(crate) async fn authenticate(
    State(pool): State<PgPool>,
    mut req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let raw = single_header(req.headers(), header::AUTHORIZATION.as_str())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, raw)| raw)
        .ok_or(ApiError::UNAUTHORIZED)?;
    let token = verify_token(&pool, raw)
        .await
        .map_err(ApiError::internal)?
        .ok_or(ApiError::UNAUTHORIZED)?;
    req.headers_mut().remove(header::AUTHORIZATION);
    req.extensions_mut().insert(Arc::new(token));
    Ok(next.run(req).await)
}

pub(crate) async fn secure_headers(State(secure): State<bool>, mut response: Response) -> Response {
    let status = response.status();
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    if secure {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    if status == StatusCode::UNAUTHORIZED {
        headers.insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static(r#"Bearer realm="bunsho""#),
        );
    }
    response
}

pub(crate) struct ApiError(pub(crate) StatusCode, pub(crate) &'static str);

impl ApiError {
    const UNAUTHORIZED: Self = Self(StatusCode::UNAUTHORIZED, "unauthorized");
    pub(crate) const TOO_LARGE: Self = Self(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large");

    pub(crate) fn internal(err: impl std::fmt::Display) -> Self {
        tracing::error!(error = %err, "API request failed");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        #[derive(Serialize)]
        struct ErrorBody {
            error: &'static str,
        }
        (self.0, Json(ErrorBody { error: self.1 })).into_response()
    }
}

impl From<EntryError> for ApiError {
    fn from(error: EntryError) -> Self {
        use EntryError::*;
        match error {
            InvalidSlug => Self(StatusCode::BAD_REQUEST, "invalid_slug"),
            InvalidTags => Self(StatusCode::BAD_REQUEST, "invalid_tags"),
            TooLarge => Self::TOO_LARGE,
            InvalidText => Self(StatusCode::BAD_REQUEST, "invalid_text"),
            BlankTitle => Self(StatusCode::BAD_REQUEST, "blank_title"),
            InvalidIdeaStatus => Self(StatusCode::BAD_REQUEST, "invalid_idea_status"),
            SelfLink => Self(StatusCode::BAD_REQUEST, "self_link"),
            NotFound | RevisionNotFound | LinkNotFound => Self(StatusCode::NOT_FOUND, "not_found"),
            TypeConflict => Self(StatusCode::CONFLICT, "type_conflict"),
            ArchivedConflict => Self(StatusCode::CONFLICT, "archived"),
            LinkExists => Self(StatusCode::CONFLICT, "link_exists"),
            SlugExists => Self(StatusCode::CONFLICT, "slug_exists"),
            Database(err) => Self::internal(err),
        }
    }
}

pub(crate) async fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "not_found")
}
