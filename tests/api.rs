mod common;

use std::io::{Cursor, Read};
use std::net::SocketAddr;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, MatchedPath};
use axum::http::request::Builder;
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use bunsho::server;
use bunsho_core::operator;
use bunsho_core::tokens::{Scope, create_token, revoke_token};
use bunsho_core::users::{disable_user, enable_user};
use http_body_util::BodyExt;
use makami::axum::TrustedProxies;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use zip::ZipArchive;

const HTTPS: &str = "https://bunsho.int.momoi.cloud";
const PEER: &str = "8.8.8.8:40000";
const ENTRIES: &str = "/api/v1/entries";
const TOPIC: &str = "/api/v1/entries/orbit";
const REVISIONS: &str = "/api/v1/entries/orbit/revisions";
const RESTORE: &str = "/api/v1/entries/orbit/restore/1";
const LINKS: &str = "/api/v1/links";
const EXPORT: &str = "/api/v1/export.zip";

fn app(pool: &PgPool, url: &str, proxies: &str) -> Router {
    server::router(
        pool.clone(),
        &url.parse().unwrap(),
        TrustedProxies::parse(proxies, None).unwrap(),
    )
    .unwrap()
}

async fn token(pool: &PgPool, name: &str, scopes: &[Scope]) -> String {
    create_token(pool, name, scopes, None).await.unwrap()
}

async fn setup(pool: &PgPool) -> (Router, String) {
    operator::init(pool, "seba", "correct horse battery")
        .await
        .unwrap();
    let raw = token(pool, "agent", &[Scope::Read, Scope::Write]).await;
    (app(pool, HTTPS, ""), raw)
}

fn bearer(request: Builder, raw: &str) -> Builder {
    request.header(header::AUTHORIZATION, format!("Bearer {raw}"))
}

async fn send(app: &Router, peer: &str, request: Builder, body: impl Into<Body>) -> Response {
    let peer = ConnectInfo(peer.parse::<SocketAddr>().unwrap());
    let request = request.extension(peer).body(body.into()).unwrap();
    app.clone().oneshot(request).await.unwrap()
}

fn check_headers(response: &Response, status: u16, secure: bool) {
    assert_eq!(response.status(), status);
    let headers = response.headers();
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    assert!(!headers.contains_key(header::SET_COOKIE));
    assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY));
    if secure {
        assert_eq!(
            headers[header::STRICT_TRANSPORT_SECURITY],
            "max-age=31536000"
        );
    } else {
        assert!(!headers.contains_key(header::STRICT_TRANSPORT_SECURITY));
    }
    if status == 401 {
        assert_eq!(
            headers[header::WWW_AUTHENTICATE],
            r#"Bearer realm="bunsho""#
        );
    } else {
        assert!(!headers.contains_key(header::WWW_AUTHENTICATE));
    }
}

async fn bytes(response: Response) -> Bytes {
    response.into_body().collect().await.unwrap().to_bytes()
}

async fn expect(response: Response, status: u16) -> Value {
    check_headers(&response, status, true);
    if status == 204 {
        assert!(bytes(response).await.is_empty());
        return Value::Null;
    }
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    let value: Value = serde_json::from_slice(&bytes(response).await).unwrap();
    if status >= 400 {
        assert!(value["error"].is_string());
        assert_eq!(value.as_object().unwrap().len(), 1);
    }
    value
}

async fn call(app: &Router, raw: &str, request: Builder, body: Value, status: u16) -> Value {
    let request = bearer(request, raw);
    let response = if body.is_null() {
        send(app, PEER, request, Body::empty()).await
    } else {
        send(
            app,
            PEER,
            request.header(header::CONTENT_TYPE, "application/json"),
            body.to_string(),
        )
        .await
    };
    expect(response, status).await
}

async fn get(app: &Router, raw: &str, path: &str) -> Value {
    call(app, raw, Request::get(path), Value::Null, 200).await
}

fn topic(title: &str) -> Value {
    json!({"entry_type":"topic", "title":title, "content":"About the moon", "status":"active"})
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn only_a_single_bearer_credential_authenticates(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    for scheme in ["Bearer", "bearer", "BEARER"] {
        let req = Request::get(ENTRIES).header(header::AUTHORIZATION, format!("{scheme} {raw}"));
        expect(send(&app, PEER, req, "").await, 200).await;
    }
    for value in [
        "Bearer".to_owned(),
        "Bearer invalid".to_owned(),
        format!("Basic {raw}"),
        format!("Bearer {raw} extra"),
        format!("Bearer {raw}, Bearer {raw}"),
        format!("Bearer  {raw}"),
    ] {
        let req = Request::get(ENTRIES).header(header::AUTHORIZATION, value);
        expect(send(&app, PEER, req, "").await, 401).await;
    }
    for req in [
        Request::get(ENTRIES),
        bearer(Request::get(ENTRIES), &raw).header(header::AUTHORIZATION, "Basic x"),
        bearer(
            Request::get(ENTRIES).header(header::AUTHORIZATION, "Basic x"),
            &raw,
        ),
        bearer(bearer(Request::get(ENTRIES), &raw), &raw),
    ] {
        expect(send(&app, PEER, req, "").await, 401).await;
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn browser_sessions_never_grant_api_access(pool: PgPool) {
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    for url in ["http://localhost:3000", HTTPS] {
        let app = app(&pool, url, "");
        let login = Request::post("/login")
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        let signed_in = send(
            &app,
            PEER,
            login,
            "username=seba&password=correct+horse+battery",
        )
        .await;
        assert_eq!(signed_in.status(), StatusCode::SEE_OTHER);
        let cookie = signed_in.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let page = send(
            &app,
            PEER,
            Request::get("/").header(header::COOKIE, cookie),
            "",
        )
        .await;
        assert_eq!(page.status(), StatusCode::OK);
        for req in [Request::get(ENTRIES), Request::delete(TOPIC)] {
            let res = send(&app, PEER, req.header(header::COOKIE, cookie), "").await;
            check_headers(&res, 401, url == HTTPS);
        }
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn revocation_expiry_and_disabling_take_effect_immediately(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    revoke_token(&pool, "agent").await.unwrap();
    call(&app, &raw, Request::get(ENTRIES), Value::Null, 401).await;
    let expired = token(&pool, "expired", &[Scope::Read]).await;
    sqlx::query("UPDATE api_tokens SET expires_at = now() WHERE name = 'expired'")
        .execute(&pool)
        .await
        .unwrap();
    call(&app, &expired, Request::get(ENTRIES), Value::Null, 401).await;
    let enabled = token(&pool, "enabled", &[Scope::Read]).await;
    get(&app, &enabled, ENTRIES).await;
    let owner = bunsho_core::tokens::resolve_cli_user_id(&pool, None)
        .await
        .unwrap();
    let (admin, hash) = common::admin_session(&pool).await;
    sqlx::query("UPDATE admin_users SET password_temporary = true WHERE id = $1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    call(&app, &enabled, Request::get(ENTRIES), Value::Null, 401).await;
    sqlx::query("UPDATE admin_users SET password_temporary = false WHERE id = $1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    get(&app, &enabled, ENTRIES).await;
    disable_user(&pool, admin, &hash, owner).await.unwrap();
    call(&app, &enabled, Request::get(ENTRIES), Value::Null, 401).await;
    enable_user(&pool, admin, &hash, owner).await.unwrap();
    call(&app, &enabled, Request::get(ENTRIES), Value::Null, 401).await;
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn scopes_are_independent_and_checked_before_body_parsing(pool: PgPool) {
    let (app, _) = setup(&pool).await;
    let read = token(&pool, "reader", &[Scope::Read]).await;
    let write = token(&pool, "writer", &[Scope::Write]).await;
    call(&app, &write, Request::put(TOPIC), topic("Orbit"), 200).await;
    assert_eq!(get(&app, &read, TOPIC).await["title"], "Orbit");
    for path in [
        ENTRIES,
        TOPIC,
        REVISIONS,
        "/api/v1/search?q=a",
        "/api/v1/recent",
        EXPORT,
    ] {
        call(&app, &write, Request::get(path), Value::Null, 403).await;
    }
    for req in [
        Request::put(TOPIC),
        Request::delete(TOPIC),
        Request::post(RESTORE),
        Request::post(LINKS),
        Request::delete(LINKS),
    ] {
        call(&app, &read, req, Value::Null, 403).await;
    }
    let res = send(&app, PEER, bearer(Request::head(EXPORT), &write), "").await;
    check_headers(&res, 403, true);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn api_root_and_unknown_routes_stay_inside_authentication(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    for path in [
        "/api/v1",
        "/api/v1/",
        "/api/v1/nope",
        "/api/v1/entries/one/unknown",
    ] {
        expect(send(&app, PEER, Request::get(path), "").await, 401).await;
        let body = call(&app, &raw, Request::get(path), Value::Null, 404).await;
        assert_eq!(body, json!({"error":"not_found"}));
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn internal_errors_are_logged_without_credentials(pool: PgPool) {
    use std::sync::Mutex;
    use tracing_subscriber::fmt::MakeWriter;

    static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    let (app, raw) = setup(&pool).await;
    let hash: String = sqlx::query_scalar("SELECT encode(token_hash, 'hex') FROM api_tokens")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE entries RENAME TO unavailable_entries")
        .execute(&pool)
        .await
        .unwrap();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_writer(|| LOG.make_writer())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    for path in [ENTRIES, EXPORT] {
        let error = call(&app, &raw, Request::get(path), Value::Null, 500).await;
        assert_eq!(error, json!({"error":"internal_error"}));
    }
    pool.close().await;
    let error = call(&app, &raw, Request::get(ENTRIES), Value::Null, 500).await;
    assert_eq!(error, json!({"error":"internal_error"}));
    let log = String::from_utf8(LOG.lock().unwrap().clone()).unwrap();
    assert_eq!(log.matches("API request failed").count(), 3);
    assert!(!log.contains(&raw));
    assert!(!log.contains(&hash));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn revisions_and_restore_use_the_verified_actor(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    let original = json!({
        "type":"topic", "title":"Orbit", "summary":"Lunar orbit", "content":"First",
        "rationale":"Gravity", "status":"active", "tags":["space"],
        "source_thread":"thread", "skill_ref":"astronomy", "change_note":"initial",
        "actor_label":"operator:forged"
    });
    let create = Request::put(TOPIC).header("x-actor", "operator:forged");
    let first = call(&app, &raw, create, original, 200).await;
    assert_eq!(first["revision_no"], 1);
    assert_eq!(first["entry_type"], "topic");
    assert!(first["created_by"].is_null());
    assert!(first.get("links").is_none());
    assert_eq!(get(&app, &raw, TOPIC).await, first);
    let updated = call(&app, &raw, Request::put(TOPIC), topic("New"), 200).await;
    assert_eq!(updated["revision_no"], 2);
    assert_eq!(updated["summary"], "");
    assert_eq!(updated["rationale"], "");
    assert_eq!(updated["tags"], json!([]));
    let history = get(&app, &raw, REVISIONS).await;
    assert_eq!(history[0]["revision_no"], 2);
    assert_eq!(history[0]["change_note"], "");
    let old = get(&app, &raw, &format!("{TOPIC}?revision_no=1")).await;
    assert_eq!(old, history[1]);
    assert_eq!(old["entry_id"], first["id"]);
    assert_eq!(old["change_note"], "initial");
    assert_eq!(old["actor_label"], "token:seba/agent");
    let note = json!({"change_note":"undo", "actor":"operator:fake"});
    let restored = call(&app, &raw, Request::post(RESTORE), note, 200).await;
    assert_eq!(restored["revision_no"], 3);
    for key in [
        "title",
        "summary",
        "rationale",
        "content",
        "status",
        "tags",
        "source_thread",
        "skill_ref",
    ] {
        assert_eq!(restored[key], first[key]);
        assert_eq!(old[key], first[key]);
    }
    let empty = Request::post(RESTORE).header(header::CONTENT_TYPE, "application/json");
    let again = call(&app, &raw, empty, Value::Null, 200).await;
    assert_eq!(again["revision_no"], 4);
    let history = get(&app, &raw, REVISIONS).await;
    assert_eq!(history[0]["change_note"], "");
    assert_eq!(history[1]["change_note"], "undo");
    assert_eq!(history[1]["actor_label"], "token:seba/agent");
    assert_eq!(history[3], old);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn typed_links_are_optional_on_current_and_historical_reads(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    let link = json!({"from_slug":"orbit","to_slug":"moon","kind":"relates_to"});
    call(&app, &raw, Request::put(TOPIC), topic("Orbit"), 200).await;
    call(&app, &raw, Request::post(LINKS), link.clone(), 404).await;
    call(
        &app,
        &raw,
        Request::put("/api/v1/entries/moon"),
        topic("Moon"),
        200,
    )
    .await;
    let created = call(&app, &raw, Request::post(LINKS), link.clone(), 201).await;
    assert_eq!(created, link);
    call(&app, &raw, Request::post(LINKS), link.clone(), 409).await;
    for path in [
        "/api/v1/entries/orbit?include_links=true",
        "/api/v1/entries/moon?include_links=true&revision_no=1",
    ] {
        assert_eq!(get(&app, &raw, path).await["links"], json!([link]));
    }
    call(&app, &raw, Request::delete(LINKS), link.clone(), 204).await;
    call(&app, &raw, Request::delete(LINKS), link, 404).await;
    let entry = get(&app, &raw, &format!("{TOPIC}?include_links=true")).await;
    assert_eq!(entry["links"], json!([]));
    for target in ["orbit", "Bad"] {
        let invalid = json!({"from_slug":"orbit", "to_slug":target, "kind":"supersedes"});
        call(&app, &raw, Request::post(LINKS), invalid.clone(), 400).await;
        call(&app, &raw, Request::delete(LINKS), invalid, 400).await;
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn filters_archive_recent_and_zip_agree_on_active_entries(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    let first = call(&app, &raw, Request::put(TOPIC), topic("Orbit"), 200).await;
    let idea = json!({"type":"idea", "title":"Lander", "status":"spark", "content":"On the moon", "tags":["space"]});
    let latest = call(
        &app,
        &raw,
        Request::put("/api/v1/entries/lander"),
        idea,
        200,
    )
    .await;
    assert_eq!(
        get(&app, &raw, "/api/v1/recent").await,
        json!([latest, first])
    );
    assert_eq!(
        get(&app, &raw, "/api/v1/recent?limit=1").await,
        json!([latest])
    );
    for filter in ["type=idea", "status=spark", "tag=space"] {
        let list = get(&app, &raw, &format!("{ENTRIES}?{filter}")).await;
        assert_eq!(list, json!([latest]));
        let hits = get(&app, &raw, &format!("/api/v1/search?q=moon&{filter}")).await;
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["slug"], "lander");
        assert!(hits[0]["snippet"].as_str().unwrap().contains("moon"));
        assert!(hits[0].get("snippet_segments").is_none());
        assert!(hits[0].get("revision_no").is_none());
    }
    call(&app, &raw, Request::delete(TOPIC), Value::Null, 204).await;
    assert_eq!(get(&app, &raw, ENTRIES).await, json!([latest]));
    assert_eq!(get(&app, &raw, "/api/v1/recent").await, json!([latest]));
    assert_eq!(get(&app, &raw, "/api/v1/search?q=orbit").await, json!([]));
    let all = get(&app, &raw, &format!("{ENTRIES}?include_archived=true")).await;
    assert_eq!(all[1]["slug"], "orbit");
    assert!(all[1]["archived_at"].is_string());
    call(&app, &raw, Request::put(TOPIC), topic("Orbit"), 409).await;
    call(&app, &raw, Request::delete(TOPIC), Value::Null, 409).await;
    call(&app, &raw, Request::post(RESTORE), Value::Null, 409).await;

    let response = send(&app, PEER, bearer(Request::get(EXPORT), &raw), "").await;
    check_headers(&response, 200, true);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/zip");
    assert_eq!(
        response.headers()[header::CONTENT_DISPOSITION],
        r#"attachment; filename="bunsho-export.zip""#
    );
    let mut zip = ZipArchive::new(Cursor::new(bytes(response).await)).unwrap();
    assert_eq!(zip.len(), 1);
    let mut markdown = String::new();
    zip.by_name("ideas/lander.md")
        .unwrap()
        .read_to_string(&mut markdown)
        .unwrap();
    assert!(markdown.contains("title: Lander"));
    assert!(markdown.ends_with("On the moon"));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn lists_and_search_apply_defaults_and_caps(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    sqlx::query(
        "INSERT INTO entries (slug, entry_type, title, status, content)
         SELECT 'item-' || n, 'topic', 'Moon', 'active', '' FROM generate_series(1, 205) n",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (path, count) in [
        (ENTRIES, 50),
        ("/api/v1/search?q=moon", 50),
        ("/api/v1/recent", 20),
        ("/api/v1/entries?limit=500", 200),
        ("/api/v1/search?q=moon&limit=500", 200),
        ("/api/v1/recent?limit=500", 200),
    ] {
        let items = get(&app, &raw, path).await;
        assert_eq!(items.as_array().unwrap().len(), count, "{path}");
        assert!(
            items
                .as_array()
                .unwrap()
                .windows(2)
                .all(|pair| pair[0]["id"].as_str() > pair[1]["id"].as_str())
        );
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn oversized_slugs_and_tags_are_bad_requests(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    let path = format!("{ENTRIES}/{}", "a".repeat(3000));
    let error = call(&app, &raw, Request::put(path), topic("Orbit"), 400).await;
    assert_eq!(error, json!({"error":"invalid_slug"}));
    for tags in [vec!["a".repeat(3000)], vec!["moon".into(); 51]] {
        let mut entry = topic("Orbit");
        entry["tags"] = json!(tags);
        let error = call(&app, &raw, Request::put(TOPIC), entry, 400).await;
        assert_eq!(error, json!({"error":"invalid_tags"}));
    }
    assert_eq!(get(&app, &raw, ENTRIES).await, json!([]));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn search_vector_overflow_below_the_body_limit_returns_413(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    let mut entry = topic("Orbit");
    let words: String = (0..120_000).map(|n| format!("{n:06} ")).collect();
    entry["content"] = Value::String(words);
    assert!(entry.to_string().len() < 1024 * 1024);
    let error = call(&app, &raw, Request::put(TOPIC), entry.clone(), 413).await;
    assert_eq!(error, json!({"error":"payload_too_large"}));
    assert_eq!(get(&app, &raw, ENTRIES).await, json!([]));
    let first = call(&app, &raw, Request::put(TOPIC), topic("Original"), 200).await;
    let error = call(&app, &raw, Request::put(TOPIC), entry, 413).await;
    assert_eq!(error, json!({"error":"payload_too_large"}));
    assert_eq!(get(&app, &raw, TOPIC).await, first);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn framework_rejections_use_snake_case_error_codes(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    for path in [
        "/api/v1/entries?q=moon",
        "/api/v1/search?q=moon&include_archived=true",
        "/api/v1/entries?limit=bad",
    ] {
        let error = call(&app, &raw, Request::get(path), Value::Null, 400).await;
        assert_eq!(error, json!({"error":"bad_request"}));
    }
    let error = call(&app, &raw, Request::post(ENTRIES), Value::Null, 405).await;
    assert_eq!(error, json!({"error":"method_not_allowed"}));
    let error = call(&app, &raw, Request::put(TOPIC), Value::Null, 415).await;
    assert_eq!(error, json!({"error":"unsupported_media_type"}));
    let error = call(&app, &raw, Request::put(TOPIC), json!({}), 422).await;
    assert_eq!(error, json!({"error":"unprocessable_entity"}));
    let large = topic(&"x".repeat(1024 * 1024));
    let error = call(&app, &raw, Request::put(TOPIC), large, 413).await;
    assert_eq!(error, json!({"error":"payload_too_large"}));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn invalid_input_and_missing_data_return_json_errors(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    for req in [
        Request::get(TOPIC),
        Request::get(REVISIONS),
        Request::post(RESTORE),
        Request::delete(TOPIC),
        Request::get(format!("{TOPIC}?revision_no=1")),
    ] {
        call(&app, &raw, req, Value::Null, 404).await;
    }
    for req in [
        Request::get("/api/v1/entries/Bad"),
        Request::delete("/api/v1/entries/Bad"),
        Request::get("/api/v1/entries/Bad/revisions"),
        Request::post("/api/v1/entries/Bad/restore/1"),
        Request::get("/api/v1/search?q=x%00y"),
        Request::get("/api/v1/search?q=x&tag=%00"),
        Request::get("/api/v1/entries?tag=%00"),
        Request::post("/api/v1/entries/orbit/restore/bad"),
    ] {
        call(&app, &raw, req, Value::Null, 400).await;
    }
    for q in ["", "%20%20", "!!!"] {
        assert_eq!(
            get(&app, &raw, &format!("/api/v1/search?q={q}")).await,
            json!([])
        );
    }
    call(
        &app,
        &raw,
        Request::put("/api/v1/entries/Bad"),
        topic("Orbit"),
        400,
    )
    .await;
    for invalid in [
        topic("  "),
        topic("x\0y"),
        json!({"entry_type":"idea", "title":"Bad", "content":"", "status":"active"}),
    ] {
        call(&app, &raw, Request::put(TOPIC), invalid, 400).await;
    }
    for req in [Request::put(TOPIC), Request::post(RESTORE)] {
        let req = bearer(req, &raw).header(header::CONTENT_TYPE, "application/json");
        expect(send(&app, PEER, req, "{").await, 400).await;
    }
    call(&app, &raw, Request::put(TOPIC), topic("Orbit"), 200).await;
    let mut changed = topic("Orbit");
    changed["entry_type"] = json!("decision");
    call(&app, &raw, Request::put(TOPIC), changed, 409).await;
    call(
        &app,
        &raw,
        Request::get(format!("{TOPIC}?revision_no=2")),
        Value::Null,
        404,
    )
    .await;
    call(
        &app,
        &raw,
        Request::post(format!("{TOPIC}/restore/2")),
        Value::Null,
        404,
    )
    .await;
    call(
        &app,
        &raw,
        Request::post(RESTORE),
        json!({"change_note":"\0"}),
        400,
    )
    .await;
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn nested_route_limits_share_slugs_but_separate_methods_and_peers(pool: PgPool) {
    let (app, raw) = setup(&pool).await;
    let app = app.layer(axum::middleware::map_response(
        |path: MatchedPath, response: Response| async move {
            assert_eq!(path.as_str(), "/api/v1/entries/{slug}");
            response
        },
    ));
    for n in 0..60 {
        let req = Request::delete(format!("{ENTRIES}/slug-{n}"));
        call(&app, &raw, req, Value::Null, 404).await;
    }
    let req = bearer(Request::delete(TOPIC), &raw).header("x-real-ip", "9.9.9.9");
    let capped = send(&app, PEER, req, "").await;
    assert!(
        capped.headers()[header::RETRY_AFTER]
            .to_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    assert_eq!(expect(capped, 429).await, json!({"error":"rate_limited"}));
    call(&app, &raw, Request::get(TOPIC), Value::Null, 404).await;
    let other = send(
        &app,
        "9.9.9.9:41000",
        bearer(Request::delete(TOPIC), &raw),
        "",
    )
    .await;
    expect(other, 404).await;
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn export_limit_uses_the_trusted_proxy_and_counts_head(pool: PgPool) {
    let (_, raw) = setup(&pool).await;
    let app = app(&pool, HTTPS, "8.8.8.8");
    let download = |ip: &str| bearer(Request::get(EXPORT), &raw).header("x-real-ip", ip);
    for _ in 0..20 {
        let req = bearer(Request::head(EXPORT), &raw).header("x-real-ip", "9.9.9.9");
        check_headers(&send(&app, PEER, req, "").await, 200, true);
    }
    expect(send(&app, PEER, download("9.9.9.9"), "").await, 429).await;
    check_headers(&send(&app, PEER, download("8.8.4.4"), "").await, 200, true);
}
