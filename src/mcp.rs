use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header, request::Parts};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post_service};
use bunsho_core::entries::{self, Actor, Entry, EntryError, Fields, Filters};
use bunsho_core::search::{self, Hit};
use bunsho_core::tokens::{Scope, VerifiedToken};
use makami::axum::{RouteLimits, RouteRule, TrustedProxies};
use rmcp::handler::server::common::reject_cursor;
use rmcp::handler::server::tool::{Extension, IntoCallToolResult, ToolCallContext, ToolRouter};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ErrorCode, Extensions, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use rmcp::{ErrorData, ServerHandler, schemars, tool, tool_router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use url::{Position, Url};

use crate::config::PublicUrl;
use crate::http::{ApiError, Limits, authenticate, not_found, secure_headers};

const PATH: &str = "/mcp";

pub(crate) fn router(pool: PgPool, public_url: &PublicUrl, proxies: TrustedProxies) -> Router {
    let secure = public_url.is_secure();
    let url = Url::parse(public_url.origin()).expect("validated public URL");
    let authority = &url[Position::BeforeHost..Position::AfterPort];
    let mut hosts = vec![authority.to_owned()];
    if !secure {
        hosts.extend(["localhost", "127.0.0.1", "[::1]"].map(String::from));
    } else if url.port().is_none() {
        hosts.push(format!("{authority}:443"));
    }
    let origin = match url.port() {
        Some(_) => public_url.origin().to_owned(),
        None => format!("{}:{}", public_url.origin(), if secure { 443 } else { 80 }),
    };
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(1024 * 1024)
        .with_allowed_hosts(hosts.clone())
        .with_allowed_origins([origin])
        .enforce_origin_validation();
    let service = StreamableHttpService::new(
        {
            let pool = pool.clone();
            move || Ok(Bunsho { pool: pool.clone() })
        },
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let rules = [(Method::POST, 300), (Method::GET, 60), (Method::DELETE, 60)]
        .map(|(method, count)| RouteRule::new(method, PATH, count, Duration::from_mins(1)));
    let limits = Limits::new(proxies, secure, RouteLimits::new(rules.into()));
    Router::new()
        .route(PATH, post_service(service))
        .layer(middleware::from_fn_with_state(
            secure.then(|| Arc::from(hosts)),
            validate_authority,
        ))
        .layer(middleware::from_fn_with_state(pool, authenticate))
        .layer(middleware::from_fn_with_state(limits, rate_limit))
        .route("/mcp/", any(not_found))
        .route("/mcp/{*rest}", any(not_found))
        .route("/.well-known/oauth-protected-resource", any(not_found))
        .route("/.well-known/oauth-authorization-server", any(not_found))
        .layer(middleware::map_response_with_state(secure, secure_headers))
}

async fn rate_limit(State(limits): State<Arc<Limits>>, req: Request, next: Next) -> Response {
    let method = match req.method() {
        &Method::POST | &Method::DELETE => req.method(),
        _ => &Method::GET,
    };
    if let Err(limit) = limits.check(PATH, method, &req) {
        return limit.into_response();
    }
    next.run(req).await
}

async fn validate_authority(
    State(hosts): State<Option<Arc<[String]>>>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if req.method() == Method::POST {
        let headers = req.headers();
        if [header::HOST, header::ORIGIN]
            .iter()
            .any(|key| headers.get_all(key).iter().nth(1).is_some())
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        if let Some(allowed) = hosts {
            let host = match headers.get(header::HOST) {
                Some(value) => value.to_str().ok(),
                None => req.uri().authority().map(|a| a.as_str()),
            }
            .ok_or(StatusCode::BAD_REQUEST)?;
            if !allowed.iter().any(|value| value.eq_ignore_ascii_case(host)) {
                return Err(StatusCode::FORBIDDEN);
            }
        }
    }
    Ok(next.run(req).await)
}

struct Bunsho {
    pool: PgPool,
}

fn scope(name: &str) -> Option<Scope> {
    match name {
        "bunsho_search" | "bunsho_get" | "bunsho_list" | "bunsho_recent" => Some(Scope::Read),
        "bunsho_upsert" | "bunsho_link" => Some(Scope::Write),
        _ => None,
    }
}

static TOOLS: LazyLock<ToolRouter<Bunsho>> = LazyLock::new(|| {
    let mut tools = Bunsho::tool_router();
    for route in tools.map.values_mut() {
        let read = scope(route.name()) == Some(Scope::Read);
        route.attr.annotations = Some(
            ToolAnnotations::new()
                .read_only(read)
                .destructive(!read)
                .idempotent(true)
                .open_world(false),
        );
    }
    tools
});

impl ServerHandler for Bunsho {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION")),
        )
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        TOOLS.get(name).cloned()
    }

    async fn list_tools(
        &self,
        params: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        reject_cursor(params.as_ref())?;
        Ok(ListToolsResult::with_all_items(TOOLS.list_all()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        mut context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let token = request_token(&context.extensions)?;
        let required =
            scope(&request.name).ok_or_else(|| ErrorData::invalid_params("unknown tool", None))?;
        if !token.allows(required) {
            return Ok(CallToolResult::structured_error(json!({
                "code": "insufficient_scope", "required_scope": required.as_str(),
                "message": format!("This tool requires the {} scope.", required.as_str()),
            }))
            .into());
        }
        context.extensions.insert(token);
        let route = TOOLS
            .map
            .get(request.name.as_ref())
            .ok_or_else(|| ErrorData::invalid_params("unknown tool", None))?;
        (route.call)(ToolCallContext::new(self, request, context))
            .await
            .map_err(|error| {
                if error.code == ErrorCode::INVALID_PARAMS {
                    ErrorData::invalid_params("invalid tool arguments", None)
                } else {
                    ErrorData::internal_error("internal error", None)
                }
            })
    }
}

fn request_token(extensions: &Extensions) -> Result<Arc<VerifiedToken>, ErrorData> {
    extensions
        .get::<Parts>()
        .and_then(|parts| parts.extensions.get::<Arc<VerifiedToken>>())
        .cloned()
        .ok_or_else(|| ErrorData::internal_error("internal error", None))
}

struct ToolError(EntryError);

impl From<EntryError> for ToolError {
    fn from(error: EntryError) -> Self {
        Self(error)
    }
}

impl IntoCallToolResult for ToolError {
    fn into_call_tool_result(self) -> Result<CallToolResponse, ErrorData> {
        if let EntryError::Database(error) = self.0 {
            tracing::error!(%error, "MCP database request failed");
            return Err(ErrorData::internal_error("internal error", None));
        }
        let message = self.0.to_string();
        let code = match self.0 {
            EntryError::TooLarge => "too_large",
            EntryError::LinkNotFound => "link_not_found",
            error => ApiError::from(error).1,
        };
        Ok(CallToolResult::structured_error(json!({"code":code, "message":message})).into())
    }
}

macro_rules! mirror_enum {
    ($name:ident { $($variant:ident),+ }) => {
        #[derive(Clone, Copy, Deserialize, Serialize, schemars::JsonSchema)]
        #[serde(rename_all = "snake_case")]
        enum $name { $($variant),+ }

        impl From<entries::$name> for $name {
            fn from(value: entries::$name) -> Self {
                match value { $(entries::$name::$variant => Self::$variant),+ }
            }
        }

        impl From<$name> for entries::$name {
            fn from(value: $name) -> Self {
                match value { $($name::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror_enum!(EntryType {
    Topic,
    Decision,
    Idea,
    Learning
});
mirror_enum!(Status {
    Spark,
    Testing,
    Active,
    Validated,
    Superseded,
    Killed
});
mirror_enum!(LinkKind {
    RelatesTo,
    Supersedes,
    OriginatedFrom,
    ImplementedBy
});

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum LinkAction {
    Add,
    Remove,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    entry_type: Option<EntryType>,
    status: Option<Status>,
    tag: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Get {
    slug: String,
    include_links: Option<bool>,
    revision_no: Option<i64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Upsert {
    slug: String,
    entry_type: EntryType,
    title: String,
    summary: String,
    content: String,
    rationale: String,
    status: Status,
    tags: Vec<String>,
    change_note: String,
    source_thread: Option<String>,
    skill_ref: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct List {
    entry_type: Option<EntryType>,
    status: Option<Status>,
    tag: Option<String>,
    limit: Option<u32>,
    include_archived: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Recent {
    limit: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct LinkChange {
    from_slug: String,
    to_slug: String,
    kind: LinkKind,
    action: Option<LinkAction>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct Hits {
    hits: Vec<SearchHit>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct SearchHit {
    slug: String,
    entry_type: EntryType,
    title: String,
    summary: String,
    status: Status,
    tags: Vec<String>,
    updated_at: String,
    rank: f32,
    snippet: String,
}

impl From<Hit> for SearchHit {
    fn from(hit: Hit) -> Self {
        Self {
            slug: hit.slug,
            entry_type: hit.entry_type.into(),
            title: hit.title,
            summary: compact(hit.summary),
            status: hit.status.into(),
            tags: hit.tags,
            updated_at: hit.updated_at.to_rfc3339(),
            rank: hit.rank,
            snippet: hit.snippet,
        }
    }
}

fn compact(mut summary: String) -> String {
    if let Some((end, _)) = summary.char_indices().nth(280) {
        summary.truncate(end);
    }
    summary
}

#[derive(Serialize, schemars::JsonSchema)]
struct Saved {
    slug: String,
    entry_type: EntryType,
    status: Status,
    revision_no: i64,
    updated_at: String,
}

#[derive(Serialize, schemars::JsonSchema)]
struct Summaries {
    entries: Vec<Summary>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct Summary {
    #[serde(flatten)]
    entry: Saved,
    title: String,
    summary: String,
    tags: Vec<String>,
    archived_at: Option<String>,
}

impl From<Entry> for Summary {
    fn from(entry: Entry) -> Self {
        Self {
            entry: Saved::from(&entry),
            title: entry.fields.title,
            summary: compact(entry.fields.summary),
            tags: entry.fields.tags,
            archived_at: entry.archived_at.map(|t| t.to_rfc3339()),
        }
    }
}

impl From<&Entry> for Saved {
    fn from(entry: &Entry) -> Self {
        Self {
            slug: entry.slug.clone(),
            entry_type: entry.entry_type.into(),
            status: entry.fields.status.into(),
            revision_no: entry.revision_no,
            updated_at: entry.updated_at.to_rfc3339(),
        }
    }
}

#[derive(Serialize, schemars::JsonSchema)]
struct Link {
    from_slug: String,
    to_slug: String,
    kind: LinkKind,
}

#[derive(Serialize, schemars::JsonSchema)]
struct LinkResult {
    #[serde(flatten)]
    link: Link,
    action: LinkAction,
    changed: bool,
}

#[derive(Serialize, schemars::JsonSchema)]
struct Detail {
    slug: String,
    entry_type: EntryType,
    revision_no: i64,
    title: String,
    summary: String,
    content: String,
    rationale: String,
    status: Status,
    tags: Vec<String>,
    source_thread: Option<String>,
    skill_ref: Option<String>,
    created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    archived_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    change_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    links: Option<Vec<Link>>,
}

#[tool_router]
impl Bunsho {
    #[tool(
        description = "Search unarchived entries by text and optional filters. Returns ranked snippets and summaries. Limit defaults to 10 and is clamped to 1-50."
    )]
    async fn bunsho_search(
        &self,
        Parameters(input): Parameters<Search>,
    ) -> Result<Json<Hits>, ToolError> {
        let filters = Filters {
            entry_type: input.entry_type.map(Into::into),
            status: input.status.map(Into::into),
            tag: input.tag.as_deref(),
            limit: Some(input.limit.unwrap_or(10).clamp(1, 50)),
            offset: None,
            include_archived: false,
        };
        let hits = search::search(&self.pool, &input.query, &filters).await?;
        Ok(Json(Hits {
            hits: hits.into_iter().map(Into::into).collect(),
        }))
    }

    #[tool(
        description = "Read a full entry with its rationale or fetch an immutable revision by revision_no. Links are always current and default to included for current entries and omitted for revisions."
    )]
    async fn bunsho_get(
        &self,
        Parameters(input): Parameters<Get>,
    ) -> Result<Json<Detail>, ToolError> {
        let entry = entries::get_entry(&self.pool, &input.slug).await?;
        let revision = match input.revision_no {
            Some(n) => Some(entries::get_revision(&self.pool, &input.slug, n).await?),
            None => None,
        };
        let links = if input.include_links.unwrap_or(revision.is_none()) {
            Some(
                entries::list_links(&self.pool, &input.slug)
                    .await?
                    .into_iter()
                    .map(|link| Link {
                        from_slug: link.from_slug,
                        to_slug: link.to_slug,
                        kind: link.kind.into(),
                    })
                    .collect(),
            )
        } else {
            None
        };
        let current = revision.is_none();
        let (fields, revision_no, created_at, change_note, actor_label) = match revision {
            Some(snapshot) => (
                snapshot.fields,
                snapshot.revision_no,
                snapshot.created_at,
                Some(snapshot.change_note),
                Some(snapshot.actor_label),
            ),
            None => (
                entry.fields,
                entry.revision_no,
                entry.created_at,
                None,
                None,
            ),
        };
        Ok(Json(Detail {
            slug: entry.slug,
            entry_type: entry.entry_type.into(),
            revision_no,
            created_at: created_at.to_rfc3339(),
            updated_at: current.then(|| entry.updated_at.to_rfc3339()),
            archived_at: entry
                .archived_at
                .filter(|_| current)
                .map(|t| t.to_rfc3339()),
            change_note,
            actor_label,
            links,
            title: fields.title,
            summary: fields.summary,
            content: fields.content,
            rationale: fields.rationale,
            status: fields.status.into(),
            tags: fields.tags,
            source_thread: fields.source_thread,
            skill_ref: fields.skill_ref,
        }))
    }

    #[tool(
        description = "Create or fully replace an entry. Call bunsho_get first before updating an existing slug. Omitted source_thread and skill_ref are cleared. Include change_note and source_thread when distilling a thread."
    )]
    async fn bunsho_upsert(
        &self,
        Parameters(input): Parameters<Upsert>,
        Extension(token): Extension<Arc<VerifiedToken>>,
    ) -> Result<Json<Saved>, ToolError> {
        let fields = Fields {
            title: input.title,
            summary: input.summary,
            content: input.content,
            rationale: input.rationale,
            status: input.status.into(),
            tags: input.tags,
            source_thread: input.source_thread,
            skill_ref: input.skill_ref,
        };
        let entry = entries::upsert_entry(
            &self.pool,
            &input.slug,
            input.entry_type.into(),
            &fields,
            Actor::Token {
                owner: &token.owner_username,
                name: &token.name,
            },
            &input.change_note,
        )
        .await?;
        Ok(Json(Saved::from(&entry)))
    }

    #[tool(
        description = "List compact entry summaries by last update, newest first. Archived entries are excluded by default. Limit defaults to 20 and is clamped to 1-100."
    )]
    async fn bunsho_list(
        &self,
        Parameters(input): Parameters<List>,
    ) -> Result<Json<Summaries>, ToolError> {
        self.summaries(Filters {
            entry_type: input.entry_type.map(Into::into),
            status: input.status.map(Into::into),
            tag: input.tag.as_deref(),
            limit: Some(input.limit.unwrap_or(20).clamp(1, 100)),
            offset: None,
            include_archived: input.include_archived.unwrap_or(false),
        })
        .await
    }

    #[tool(
        description = "List recently updated, unarchived entries, newest first. Limit defaults to 10 and is clamped to 1-50."
    )]
    async fn bunsho_recent(
        &self,
        Parameters(input): Parameters<Recent>,
    ) -> Result<Json<Summaries>, ToolError> {
        self.summaries(Filters {
            limit: Some(input.limit.unwrap_or(10).clamp(1, 50)),
            ..Default::default()
        })
        .await
    }

    async fn summaries(&self, filters: Filters<'_>) -> Result<Json<Summaries>, ToolError> {
        let entries = entries::list_entries(&self.pool, &filters).await?;
        Ok(Json(Summaries {
            entries: entries.into_iter().map(Into::into).collect(),
        }))
    }

    #[tool(
        description = "Add (default) or remove a directed link from from_slug to to_slug. For supersedes, from_slug supersedes to_slug. Repeating the same action returns changed=false."
    )]
    async fn bunsho_link(
        &self,
        Parameters(input): Parameters<LinkChange>,
    ) -> Result<Json<LinkResult>, ToolError> {
        let LinkChange {
            from_slug,
            to_slug,
            kind,
            action,
        } = input;
        let action = action.unwrap_or(LinkAction::Add);
        let result = match action {
            LinkAction::Add => {
                entries::add_link(&self.pool, &from_slug, &to_slug, kind.into()).await
            }
            LinkAction::Remove => {
                entries::remove_link(&self.pool, &from_slug, &to_slug, kind.into()).await
            }
        };
        let changed = match (&action, result) {
            (_, Ok(())) => true,
            (LinkAction::Add, Err(EntryError::LinkExists))
            | (LinkAction::Remove, Err(EntryError::LinkNotFound)) => false,
            (_, Err(error)) => return Err(error.into()),
        };
        Ok(Json(LinkResult {
            link: Link {
                from_slug,
                to_slug,
                kind,
            },
            action,
            changed,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_calls_require_authenticated_http_parts() {
        let mut extensions = Extensions::new();
        assert_eq!(
            request_token(&extensions).unwrap_err().code,
            ErrorCode::INTERNAL_ERROR
        );
        extensions.insert(Request::new(()).into_parts().0);
        assert_eq!(
            request_token(&extensions).unwrap_err().code,
            ErrorCode::INTERNAL_ERROR
        );
    }

    #[test]
    fn every_listed_tool_has_a_scope() {
        let tools = TOOLS.list_all();
        assert_eq!(tools.len(), 6);
        for tool in tools {
            assert!(scope(&tool.name).is_some(), "{}", tool.name);
        }
        assert_eq!(scope("unknown"), None);
    }
}
