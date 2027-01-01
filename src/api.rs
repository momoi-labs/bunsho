use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, MatchedPath, Path, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Extension, Json, Router};
use bunsho_core::entries::{
    self, Actor, Entry, EntryError, EntryType, Fields, Filters, Link, Revision, Status,
};
use bunsho_core::export::export_zip;
use bunsho_core::search::{self, Hit};
use bunsho_core::tokens::{Scope, VerifiedToken, verify_token};
use makami::axum::{RouteLimits, RouteRule, TrustedProxies, resolve_client_ip, single_header};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

const PREFIX: &str = "/api/v1";
const ENTRY: &str = "/entries/{slug}";
const REVISIONS: &str = "/entries/{slug}/revisions";
const RESTORE: &str = "/entries/{slug}/restore/{revision_no}";

pub(crate) fn router(pool: PgPool, proxies: TrustedProxies, secure: bool) -> Router {
    let routes = Router::new()
        .route("/entries", get(list))
        .route(ENTRY, get(detail).put(upsert).delete(archive))
        .route(REVISIONS, get(revisions))
        .route(RESTORE, post(restore))
        .route("/links", post(add_link).delete(remove_link))
        .route("/search", get(search_entries))
        .route("/recent", get(recent))
        .route("/export.zip", get(export))
        .route_layer(middleware::from_fn(require_scope))
        .fallback(not_found);

    let limits = Arc::new(Limits {
        proxies,
        secure,
        routes: route_limits(),
    });
    Router::new()
        .nest(PREFIX, routes)
        .route("/api/v1/", any(not_found))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(middleware::from_fn_with_state(pool.clone(), authenticate))
        .route_layer(middleware::from_fn_with_state(limits, rate_limit))
        .layer(middleware::map_response_with_state(secure, secure_response))
        .with_state(pool)
}

struct Limits {
    proxies: TrustedProxies,
    secure: bool,
    routes: RouteLimits,
}

fn route_limits() -> RouteLimits {
    let rules = [
        (Method::GET, "/entries", 120),
        (Method::GET, ENTRY, 120),
        (Method::PUT, ENTRY, 60),
        (Method::DELETE, ENTRY, 60),
        (Method::GET, REVISIONS, 120),
        (Method::POST, RESTORE, 60),
        (Method::POST, "/links", 60),
        (Method::DELETE, "/links", 60),
        (Method::GET, "/search", 120),
        (Method::GET, "/recent", 120),
        (Method::GET, "/export.zip", 20),
    ]
    .map(|(method, path, count)| {
        RouteRule::new(
            method,
            format!("{PREFIX}{path}"),
            count,
            Duration::from_mins(1),
        )
    });
    RouteLimits::new(rules.into())
}

async fn rate_limit(
    State(limits): State<Arc<Limits>>,
    path: MatchedPath,
    req: Request,
    next: Next,
) -> Response {
    let method = match req.method() {
        &Method::HEAD => &Method::GET,
        other => other,
    };
    if let Some(peer) = req.extensions().get::<ConnectInfo<SocketAddr>>()
        && let Some(ip) =
            resolve_client_ip(peer.0.ip(), req.headers(), &limits.proxies, limits.secure)
        && let Err(limit) = limits.routes.check(path.as_str(), method, ip)
    {
        return limit.into_response();
    }
    next.run(req).await
}

async fn authenticate(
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
        .map_err(|_| ApiError::INTERNAL)?
        .ok_or(ApiError::UNAUTHORIZED)?;
    req.extensions_mut().insert(Arc::new(token));
    Ok(next.run(req).await)
}

async fn require_scope(
    Extension(token): Extension<Arc<VerifiedToken>>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let scope = match *req.method() {
        Method::GET | Method::HEAD => Scope::Read,
        _ => Scope::Write,
    };
    if !token.allows(scope) {
        return Err(ApiError(StatusCode::FORBIDDEN, "insufficient_scope"));
    }
    Ok(next.run(req).await)
}

async fn secure_response(State(secure): State<bool>, mut response: Response) -> Response {
    let status = response.status();
    if (status.is_client_error() || status.is_server_error())
        && !response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|value| value == "application/json")
    {
        let error = ApiError(status, status.canonical_reason().unwrap_or("error")).into_response();
        *response.body_mut() = error.into_body();
        response.headers_mut().remove(header::CONTENT_LENGTH);
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
    }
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

struct ApiError(StatusCode, &'static str);

impl ApiError {
    const UNAUTHORIZED: Self = Self(StatusCode::UNAUTHORIZED, "unauthorized");
    const INTERNAL: Self = Self(StatusCode::INTERNAL_SERVER_ERROR, "internal_error");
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
            InvalidText => Self(StatusCode::BAD_REQUEST, "invalid_text"),
            BlankTitle => Self(StatusCode::BAD_REQUEST, "blank_title"),
            InvalidIdeaStatus => Self(StatusCode::BAD_REQUEST, "invalid_idea_status"),
            SelfLink => Self(StatusCode::BAD_REQUEST, "self_link"),
            NotFound | RevisionNotFound | LinkNotFound => Self(StatusCode::NOT_FOUND, "not_found"),
            TypeConflict => Self(StatusCode::CONFLICT, "type_conflict"),
            ArchivedConflict => Self(StatusCode::CONFLICT, "archived"),
            LinkExists => Self(StatusCode::CONFLICT, "link_exists"),
            Database(_) => Self::INTERNAL,
        }
    }
}

async fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "not_found")
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(alias = "type")]
    entry_type: Option<EntryType>,
    status: Option<Status>,
    tag: Option<String>,
    limit: Option<u32>,
    #[serde(default)]
    include_archived: bool,
    #[serde(default)]
    q: String,
}

impl ListQuery {
    fn filters(&self) -> Filters<'_> {
        Filters {
            entry_type: self.entry_type,
            status: self.status,
            tag: self.tag.as_deref(),
            limit: self.limit,
            include_archived: self.include_archived,
        }
    }
}

async fn list(
    State(pool): State<PgPool>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Vec<Entry>>, ApiError> {
    Ok(Json(entries::list_entries(&pool, &query.filters()).await?))
}

async fn search_entries(
    State(pool): State<PgPool>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Vec<Hit>>, ApiError> {
    Ok(Json(
        search::search(&pool, &query.q, &query.filters()).await?,
    ))
}

#[derive(Deserialize)]
struct RecentQuery {
    limit: Option<u32>,
}

async fn recent(
    State(pool): State<PgPool>,
    Query(query): Query<RecentQuery>,
) -> Result<Json<Vec<Entry>>, ApiError> {
    let filters = Filters {
        limit: Some(query.limit.unwrap_or(20)),
        ..Default::default()
    };
    Ok(Json(entries::list_entries(&pool, &filters).await?))
}

#[derive(Deserialize)]
struct Upsert {
    #[serde(alias = "type")]
    entry_type: EntryType,
    #[serde(flatten)]
    fields: Fields,
    #[serde(default)]
    change_note: String,
}

async fn upsert(
    State(pool): State<PgPool>,
    Extension(token): Extension<Arc<VerifiedToken>>,
    Path(slug): Path<String>,
    Json(input): Json<Upsert>,
) -> Result<Json<Entry>, ApiError> {
    let entry = entries::upsert_entry(
        &pool,
        &slug,
        input.entry_type,
        &input.fields,
        Actor::Token(&token.name),
        &input.change_note,
    )
    .await?;
    Ok(Json(entry))
}

#[derive(Deserialize)]
struct DetailQuery {
    #[serde(default)]
    include_links: bool,
    revision_no: Option<i64>,
}

#[derive(Serialize)]
struct Detail<T> {
    #[serde(flatten)]
    entry: T,
    #[serde(skip_serializing_if = "Option::is_none")]
    links: Option<Vec<Link>>,
}

async fn detail(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<DetailQuery>,
) -> Result<Response, ApiError> {
    let links = if query.include_links {
        Some(entries::list_links(&pool, &slug).await?)
    } else {
        None
    };
    if let Some(number) = query.revision_no {
        let entry = entries::get_revision(&pool, &slug, number).await?;
        Ok(Json(Detail { entry, links }).into_response())
    } else {
        let entry = entries::get_entry(&pool, &slug).await?;
        Ok(Json(Detail { entry, links }).into_response())
    }
}

async fn archive(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    entries::archive_entry(&pool, &slug).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revisions(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
) -> Result<Json<Vec<Revision>>, ApiError> {
    Ok(Json(entries::list_revisions(&pool, &slug).await?))
}

#[derive(Deserialize)]
struct Restore {
    #[serde(default)]
    change_note: String,
}

async fn restore(
    State(pool): State<PgPool>,
    Extension(token): Extension<Arc<VerifiedToken>>,
    Path((slug, number)): Path<(String, i64)>,
    body: Bytes,
) -> Result<Json<Entry>, ApiError> {
    let note = if body.is_empty() {
        String::new()
    } else {
        Json::<Restore>::from_bytes(&body)
            .map_err(|err| ApiError(err.status(), "invalid_json"))?
            .0
            .change_note
    };
    let entry =
        entries::restore_revision(&pool, &slug, number, Actor::Token(&token.name), &note).await?;
    Ok(Json(entry))
}

async fn add_link(
    State(pool): State<PgPool>,
    Json(link): Json<Link>,
) -> Result<(StatusCode, Json<Link>), ApiError> {
    entries::add_link(&pool, &link.from_slug, &link.to_slug, link.kind).await?;
    Ok((StatusCode::CREATED, Json(link)))
}

async fn remove_link(
    State(pool): State<PgPool>,
    Json(link): Json<Link>,
) -> Result<StatusCode, ApiError> {
    entries::remove_link(&pool, &link.from_slug, &link.to_slug, link.kind).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn export(State(pool): State<PgPool>) -> Result<impl IntoResponse, ApiError> {
    let bytes = export_zip(&pool).await.map_err(|_| ApiError::INTERNAL)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                r#"attachment; filename="bunsho-export.zip""#,
            ),
        ],
        bytes,
    ))
}
