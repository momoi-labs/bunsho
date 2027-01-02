mod common;

use std::net::SocketAddr;
use std::time::Duration;

use axum::http::{Method, header};
use bunsho::server;
use bunsho_core::entries;
use bunsho_core::operator;
use bunsho_core::tokens::{Scope, create_token, revoke_token};
use bunsho_core::users::{disable_user, enable_user};
use makami::axum::TrustedProxies;
use reqwest::{Client, RequestBuilder, Response};
use rmcp::model::{CallToolRequestParams, ProtocolVersion};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{ClientLifecycleMode, ClientServiceExt};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::net::TcpListener;

const LOCAL: &str = "http://localhost:3000";
const SECURE: &str = "https://bunsho.int.momoi.cloud";
const ACCEPT: &str = "application/json, text/event-stream";
const PASSWORD: &str = "correct horse battery";

struct Server {
    client: Client,
    base: String,
    secure: bool,
}

impl Server {
    async fn start(pool: &PgPool, origin: &str, proxies: &str) -> Self {
        let app = server::router(
            pool.clone(),
            &origin.parse().unwrap(),
            TrustedProxies::parse(proxies, None).unwrap(),
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Self {
            client,
            base,
            secure: origin.starts_with("https://"),
        }
    }

    fn request(&self, method: Method) -> RequestBuilder {
        self.client.request(method, format!("{}/mcp", self.base))
    }

    fn post(&self, token: &str) -> RequestBuilder {
        self.request(Method::POST)
            .bearer_auth(token)
            .header(header::ACCEPT, ACCEPT)
    }

    async fn send(&self, request: RequestBuilder, status: u16) -> Response {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), status);
        let headers = response.headers();
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert!(!headers.contains_key(header::SET_COOKIE));
        assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY));
        assert!(!headers.contains_key("mcp-session-id"));
        if self.secure {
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
        response
    }

    async fn rpc(&self, token: &str, method: &str, params: Value) -> Value {
        let response = self
            .send(self.post(token).json(&rpc(method, params)), 200)
            .await;
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        let value: Value = response.json().await.unwrap();
        assert_eq!(value["jsonrpc"], "2.0");
        assert_eq!(value["id"], 1);
        value
    }

    async fn call(&self, token: &str, name: &str, args: Value, error: bool) -> Value {
        let response = self
            .rpc(token, "tools/call", json!({"name": name, "arguments":args}))
            .await;
        let result = &response["result"];
        assert_eq!(result["isError"], error, "{response}");
        let data = &result["structuredContent"];
        assert!(data.is_object());
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":data.to_string()}])
        );
        data.clone()
    }

    async fn run(&self, token: &str, name: &str, args: Value) -> Value {
        self.call(token, name, args, false).await
    }
}

fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params})
}

async fn setup(pool: &PgPool) -> (Server, String) {
    operator::init(pool, "seba", PASSWORD).await.unwrap();
    let token = create_token(pool, "agent", &[Scope::Read, Scope::Write], None)
        .await
        .unwrap();
    (Server::start(pool, LOCAL, "").await, token)
}

fn topic(slug: &str) -> Value {
    json!({
        "slug":slug, "entry_type":"topic", "title":"Telescope", "summary":"A view of the sky",
        "content":"Use a reflector", "rationale":"Larger aperture per dollar", "status":"active",
        "tags":["optics"], "change_note":"First comparison", "source_thread":"thread-one", "skill_ref":"observe"
    })
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn stateless_initialize_notification_list_and_call(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let init = app.rpc(&token, "initialize", json!({
        "protocolVersion":"2025-03-26", "capabilities":{}, "clientInfo":{"name":"client","version":"1"}
    })).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "bunsho");
    assert_eq!(init["result"]["capabilities"]["tools"], json!({}));
    let notice = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    app.send(app.post(&token).json(&notice), 202).await;
    let list = app.rpc(&token, "tools/list", json!({})).await;
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 6);
    let result = app.run(&token, "bunsho_recent", json!({})).await;
    assert_eq!(result, json!({"entries":[]}));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn rmcp_client_writes_and_recalls_an_entry(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let config = StreamableHttpClientTransportConfig::with_uri(format!("{}/mcp", app.base))
        .auth_header(token);
    let client = ()
        .serve_with_lifecycle(
            StreamableHttpClientTransport::from_config(config),
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();
    assert_eq!(client.list_all_tools().await.unwrap().len(), 6);
    let args = topic("optics");
    let write = client
        .call_tool(
            CallToolRequestParams::new("bunsho_upsert")
                .with_arguments(args.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_eq!(write.structured_content.unwrap()["revision_no"], 1);
    let read = client
        .call_tool(
            CallToolRequestParams::new("bunsho_get")
                .with_arguments(serde_json::from_value(json!({"slug":"optics"})).unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(
        read.structured_content.unwrap()["rationale"],
        args["rationale"]
    );
    client.cancel().await.unwrap();
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn only_post_and_exact_paths_reach_the_transport(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    for method in [
        Method::GET,
        Method::DELETE,
        Method::PUT,
        Method::HEAD,
        Method::OPTIONS,
    ] {
        app.send(app.request(method.clone()), 401).await;
        let response = app.send(app.request(method).bearer_auth(&token), 405).await;
        assert_eq!(response.headers()[header::ALLOW], "POST");
    }
    let delete = app
        .request(Method::DELETE)
        .bearer_auth(&token)
        .header("mcp-session-id", "legacy");
    assert_eq!(app.send(delete, 405).await.headers()[header::ALLOW], "POST");
    for path in [
        "/mcp/",
        "/mcp/extra",
        "/mcp/sub/path",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
    ] {
        for method in [Method::GET, Method::POST] {
            let response = app
                .send(
                    app.client.request(method, format!("{}{path}", app.base)),
                    404,
                )
                .await;
            assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":"not_found"})
            );
        }
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn transport_errors_keep_their_original_bodies(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let list = rpc("tools/list", json!({}));
    for accept in ["application/json", "text/event-stream", "*/*"] {
        let request = app
            .request(Method::POST)
            .header(header::ACCEPT, accept)
            .bearer_auth(&token)
            .json(&list);
        let body = app.send(request, 406).await.text().await.unwrap();
        assert!(body.contains("text/event-stream"));
    }
    let wrong = app
        .post(&token)
        .header(header::CONTENT_TYPE, "text/plain")
        .body(list.to_string());
    assert!(
        app.send(wrong, 415)
            .await
            .text()
            .await
            .unwrap()
            .contains("application/json")
    );
    let malformed = app
        .post(&token)
        .header(header::CONTENT_TYPE, "application/json")
        .body("{");
    let parse_error = app
        .send(malformed, 400)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(parse_error["error"]["code"], -32700);
    let large = app
        .post(&token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(" ".repeat(1024 * 1024 + 1));
    app.send(large, 413).await;
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn a_live_browser_session_never_authenticates_mcp(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let login = app
        .client
        .post(format!("{}/login", app.base))
        .header("sec-fetch-site", "same-origin")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!(
            "username=seba&password={}",
            PASSWORD.replace(' ', "+")
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), 303);
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let home = app
        .client
        .get(&app.base)
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(home.status(), 200);
    let list = rpc("tools/list", json!({}));
    let request = || {
        app.request(Method::POST)
            .header(header::ACCEPT, ACCEPT)
            .json(&list)
    };
    app.send(request(), 401).await;
    app.send(request().header(header::COOKIE, cookie), 401)
        .await;
    let duplicate = request().bearer_auth(&token).bearer_auth(&token);
    app.send(duplicate, 401).await;
    for value in [
        "Bearer".into(),
        "Bearer invalid".into(),
        format!("Basic {token}"),
        format!("Bearer  {token}"),
        format!("Bearer {token} extra"),
        format!("Bearer {token}, Bearer {token}"),
    ] {
        app.send(request().header(header::AUTHORIZATION, value), 401)
            .await;
    }
    app.send(
        request().header(header::AUTHORIZATION, format!("bEaReR {token}")),
        200,
    )
    .await;
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn every_request_rechecks_the_token_and_owner(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let list = rpc("tools/list", json!({}));
    app.send(app.post(&token).json(&list), 200).await;
    revoke_token(&pool, "agent").await.unwrap();
    app.send(app.post(&token).json(&list), 401).await;
    let expiring = create_token(&pool, "expiring", &[Scope::Read], Some(1))
        .await
        .unwrap();
    app.send(app.post(&expiring).json(&list), 200).await;
    sqlx::query("UPDATE api_tokens SET expires_at = now() WHERE name = 'expiring'")
        .execute(&pool)
        .await
        .unwrap();
    app.send(app.post(&expiring).json(&list), 401).await;
    let active = create_token(&pool, "active", &[Scope::Read], None)
        .await
        .unwrap();
    app.send(app.post(&active).json(&list), 200).await;
    let owner = bunsho_core::tokens::resolve_cli_user_id(&pool, None)
        .await
        .unwrap();
    let (admin, hash) = common::admin_session(&pool).await;
    sqlx::query("UPDATE admin_users SET password_temporary = true WHERE id = $1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    app.send(app.post(&active).json(&list), 401).await;
    sqlx::query("UPDATE admin_users SET password_temporary = false WHERE id = $1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    app.send(app.post(&active).json(&list), 200).await;
    disable_user(&pool, admin, &hash, owner).await.unwrap();
    app.send(app.post(&active).json(&list), 401).await;
    enable_user(&pool, admin, &hash, owner).await.unwrap();
    app.send(app.post(&active).json(&list), 401).await;
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn secure_authorities_and_origins_match_the_public_url(pool: PgPool) {
    let (_, token) = setup(&pool).await;
    let list = rpc("tools/list", json!({}));
    for (origin, host, wrong) in [
        (
            SECURE,
            "bunsho.int.momoi.cloud",
            "bunsho.int.momoi.cloud:8443",
        ),
        (
            "https://bunsho.int.momoi.cloud:8443",
            "bunsho.int.momoi.cloud:8443",
            "bunsho.int.momoi.cloud",
        ),
    ] {
        let app = Server::start(&pool, origin, "").await;
        let post = |authority: &str| app.post(&token).header(header::HOST, authority).json(&list);
        app.send(post(host), 200).await;
        app.send(post(host).header(header::ORIGIN, origin), 200)
            .await;
        app.send(post(host).header("x-forwarded-host", "foreign.test"), 200)
            .await;
        if origin == SECURE {
            app.send(
                post("BUNSHO.INT.MOMOI.CLOUD:443")
                    .header(header::ORIGIN, "https://bunsho.int.momoi.cloud:443"),
                200,
            )
            .await;
        }
        for denied in [wrong, "localhost", "127.0.0.1", "[::1]", "foreign.test"] {
            app.send(post(denied).header("x-forwarded-host", host), 403)
                .await;
        }
        for denied in [
            "null",
            "https://foreign.test",
            "http://bunsho.int.momoi.cloud",
            "https://bunsho.int.momoi.cloud:9999",
        ] {
            app.send(post(host).header(header::ORIGIN, denied), 403)
                .await;
        }
        app.send(
            post(host)
                .header(header::ORIGIN, origin)
                .header(header::ORIGIN, "null"),
            400,
        )
        .await;
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn development_accepts_loopback_hosts_but_only_the_configured_origin(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let list = rpc("tools/list", json!({}));
    for host in ["localhost:3000", "127.0.0.1", "[::1]:3000"] {
        app.send(
            app.post(&token)
                .header(header::HOST, host)
                .header(header::ORIGIN, LOCAL)
                .json(&list),
            200,
        )
        .await;
    }
    app.send(
        app.post(&token)
            .header(header::HOST, "foreign.test")
            .json(&list),
        403,
    )
    .await;
    app.send(
        app.post(&token)
            .header(header::ORIGIN, "http://localhost:3001")
            .json(&list),
        403,
    )
    .await;
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn unauthenticated_requests_consume_per_method_and_client_limits(pool: PgPool) {
    let app = Server::start(&pool, SECURE, "127.0.0.1").await;
    for (method, count) in [(Method::POST, 300), (Method::GET, 60), (Method::DELETE, 60)] {
        let request = |ip: &str| app.request(method.clone()).header("x-real-ip", ip);
        for _ in 0..count {
            app.send(request("8.8.8.8"), 401).await;
        }
        let limited = app.send(request("8.8.8.8"), 429).await;
        assert!(limited.headers().contains_key(header::RETRY_AFTER));
        app.send(request("9.9.9.9"), 401).await;
    }
    app.send(app.request(Method::PUT).header("x-real-ip", "8.8.8.8"), 429)
        .await;
    let local = Server::start(&pool, LOCAL, "").await;
    for _ in 0..60 {
        local.send(local.request(Method::GET), 401).await;
    }
    local
        .send(
            local.request(Method::GET).header("x-real-ip", "8.8.4.4"),
            429,
        )
        .await;
}

fn link(kind: &str) -> Value {
    json!({"from_slug":"reflector","to_slug":"refractor","kind":kind})
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn discovery_is_identical_but_all_six_calls_check_their_own_scope(pool: PgPool) {
    let (app, both) = setup(&pool).await;
    let read = create_token(&pool, "reader", &[Scope::Read], None)
        .await
        .unwrap();
    let write = create_token(&pool, "writer", &[Scope::Write], None)
        .await
        .unwrap();
    let golden: Value = serde_json::from_str(TOOLS_LIST).unwrap();
    for slug in ["reflector", "refractor"] {
        app.run(&both, "bunsho_upsert", topic(slug)).await;
    }
    let mut update = topic("reflector");
    update["title"] = json!("New title");
    for (token, can_read, can_write) in [
        (&read, true, false),
        (&write, false, true),
        (&both, true, true),
    ] {
        let list = app.rpc(token, "tools/list", json!({})).await;
        assert_eq!(list["result"], golden);
        for (name, args, scope) in [
            ("bunsho_search", json!({"query":"telescope"}), "read"),
            ("bunsho_get", json!({"slug":"reflector"}), "read"),
            ("bunsho_list", json!({}), "read"),
            ("bunsho_recent", json!({}), "read"),
            ("bunsho_upsert", update.clone(), "write"),
            ("bunsho_link", link("supersedes"), "write"),
        ] {
            let denied = if scope == "read" {
                !can_read
            } else {
                !can_write
            };
            let result = app.call(token, name, args, denied).await;
            if denied {
                assert_eq!(result["code"], "insufficient_scope");
                assert_eq!(result["required_scope"], scope);
                assert!(result["message"].is_string());
            }
        }
        if !can_write {
            assert_eq!(
                entries::list_revisions(&pool, "reflector")
                    .await
                    .unwrap()
                    .len(),
                1
            );
            assert!(
                entries::list_links(&pool, "reflector")
                    .await
                    .unwrap()
                    .is_empty()
            );
        }
    }
    assert_eq!(
        entries::list_revisions(&pool, "reflector")
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        entries::list_links(&pool, "reflector").await.unwrap().len(),
        1
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn recall_returns_ranked_summaries_then_full_rationale(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let mut entry = topic("reflector");
    entry["summary"] = json!("あ".repeat(281));
    app.run(&token, "bunsho_upsert", entry.clone()).await;
    let mut secondary = topic("mount");
    secondary["title"] = json!("Equatorial mount");
    secondary["content"] = json!("Tracks a telescope");
    secondary["entry_type"] = json!("idea");
    secondary["status"] = json!("testing");
    secondary["tags"] = json!(["tripod"]);
    app.run(&token, "bunsho_upsert", secondary).await;
    for query in ["", "??!"] {
        let empty = app
            .run(&token, "bunsho_search", json!({"query":query}))
            .await;
        assert_eq!(empty, json!({"hits":[]}));
    }
    let search = app
        .run(&token, "bunsho_search", json!({"query":"telescope"}))
        .await;
    let hits = search["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["slug"], "reflector");
    assert!(hits[0]["rank"].as_f64().unwrap() > hits[1]["rank"].as_f64().unwrap());
    let snippet = hits[0]["snippet"].as_str().unwrap();
    assert!(snippet.contains("Telescope"));
    assert!(!snippet.contains("<b>"));
    assert_eq!(hits[0]["summary"], "あ".repeat(280));
    assert!(hits[0].get("id").is_none());
    assert!(hits[0].get("content").is_none());
    for filter in [
        json!({"entry_type":"idea"}),
        json!({"status":"testing"}),
        json!({"tag":"tripod"}),
    ] {
        let mut args = filter;
        args["query"] = json!("telescope");
        args["limit"] = json!(1);
        let found = app.run(&token, "bunsho_search", args).await;
        assert_eq!(found["hits"], json!([hits[1]]));
    }
    let full = app
        .run(&token, "bunsho_get", json!({"slug":hits[0]["slug"]}))
        .await;
    assert_eq!(full["summary"], entry["summary"]);
    assert_eq!(full["rationale"], entry["rationale"]);
    assert_eq!(full["content"], entry["content"]);
    assert!(full["updated_at"].is_string());
    assert_eq!(full["links"], json!([]));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn replacing_an_entry_keeps_immutable_revisions_separate_from_live_links(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let first = topic("reflector");
    let saved = app.run(&token, "bunsho_upsert", first.clone()).await;
    assert_eq!(saved["revision_no"], 1);
    assert_eq!(saved.as_object().unwrap().len(), 5);
    let mut next = first.clone();
    next["content"] = json!("Compare mirror coatings");
    next["rationale"] = json!("Reflectivity differs");
    next["source_thread"] = json!("thread-two");
    next["change_note"] = json!("Revised after a field test");
    next.as_object_mut().unwrap().remove("skill_ref");
    for _ in 0..2 {
        let updated = app.run(&token, "bunsho_upsert", next.clone()).await;
        assert_eq!(updated["revision_no"], 2);
    }
    app.run(&token, "bunsho_upsert", topic("refractor")).await;
    let relation = link("supersedes");
    app.run(&token, "bunsho_link", relation.clone()).await;
    let current = app
        .run(&token, "bunsho_get", json!({"slug":"reflector"}))
        .await;
    assert_eq!(current["links"], json!([relation]));
    assert_eq!(current["revision_no"], 2);
    assert!(current["skill_ref"].is_null());
    assert_eq!(current["content"], next["content"]);
    let plain = app
        .run(
            &token,
            "bunsho_get",
            json!({"slug":"reflector","include_links":false}),
        )
        .await;
    assert!(plain.get("links").is_none());
    for (number, expected) in [(1, first), (2, next)] {
        let mut input = json!({"slug":"reflector","revision_no":number});
        let historical = app.run(&token, "bunsho_get", input.clone()).await;
        for (key, value) in expected.as_object().unwrap() {
            assert_eq!(&historical[key], value, "{key}");
        }
        assert_eq!(historical["revision_no"], number);
        assert_eq!(historical["actor_label"], "token:seba/agent");
        assert!(historical["created_at"].is_string());
        for key in ["updated_at", "links", "id", "entry_id"] {
            assert!(historical.get(key).is_none());
        }
        input["include_links"] = json!(true);
        let linked = app.run(&token, "bunsho_get", input).await;
        assert_eq!(linked["links"], json!([relation]));
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn all_link_kinds_are_directed_and_idempotent(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    for slug in ["reflector", "refractor"] {
        app.run(&token, "bunsho_upsert", topic(slug)).await;
    }
    for kind in [
        "relates_to",
        "supersedes",
        "originated_from",
        "implemented_by",
    ] {
        for (action, changed) in [
            ("add", true),
            ("add", false),
            ("remove", true),
            ("remove", false),
        ] {
            let mut args = link(kind);
            if action != "add" || !changed {
                args["action"] = json!(action);
            }
            let result = app.run(&token, "bunsho_link", args).await;
            assert_eq!(
                result,
                json!({"from_slug":"reflector","to_slug":"refractor","kind":kind,"action":action,"changed":changed})
            );
            let links = entries::list_links(&pool, "refractor").await.unwrap();
            assert_eq!(links.len(), usize::from(action == "add"));
        }
    }
    for (slug, code) in [("reflector", "self_link"), ("missing", "not_found")] {
        for action in ["add", "remove"] {
            let mut args = link("relates_to");
            args["action"] = json!(action);
            args["to_slug"] = json!(slug);
            assert_eq!(
                app.call(&token, "bunsho_link", args, true).await["code"],
                code
            );
        }
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn summaries_are_ordered_filtered_and_bounded(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    sqlx::query("INSERT INTO entries (slug, title, summary, content, entry_type, status, updated_at)
        SELECT 'star-' || n, 'Telescope', repeat('星', 281), 'Body', 'topic', 'active', now() - n * interval '1 day'
        FROM generate_series(1, 101) n")
        .execute(&pool).await.unwrap();
    let mut idea = topic("mount");
    idea["entry_type"] = json!("idea");
    idea["status"] = json!("spark");
    app.run(&token, "bunsho_upsert", idea).await;
    let filters = json!({"tag":"optics","entry_type":"idea","status":"spark"});
    let found = app.run(&token, "bunsho_list", filters.clone()).await;
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);
    assert_eq!(found["entries"][0]["slug"], "mount");
    entries::archive_entry(&pool, "mount").await.unwrap();
    assert_eq!(
        app.run(&token, "bunsho_list", filters).await,
        json!({"entries":[]})
    );
    let archived = app
        .run(&token, "bunsho_list", json!({"include_archived":true}))
        .await;
    assert!(archived["entries"][0]["archived_at"].is_string());
    let list = app.run(&token, "bunsho_list", json!({"limit":2})).await;
    let recent = app.run(&token, "bunsho_recent", json!({"limit":2})).await;
    assert_eq!(list, recent);
    for (index, slug) in ["star-1", "star-2"].into_iter().enumerate() {
        let entry = &list["entries"][index];
        assert_eq!(entry["slug"], slug);
        assert_eq!(entry["summary"], "星".repeat(280));
        assert!(entry.get("content").is_none());
        assert!(entry.get("id").is_none());
        assert_eq!(entry["archived_at"], Value::Null);
    }
    for (tool, key, default, max) in [
        ("bunsho_list", "entries", 20, 100),
        ("bunsho_recent", "entries", 10, 50),
        ("bunsho_search", "hits", 10, 50),
    ] {
        for (limit, count) in [(None, default), (Some(0), 1), (Some(999), max)] {
            let mut args = if key == "hits" {
                json!({"query":"telescope"})
            } else {
                json!({})
            };
            if let Some(limit) = limit {
                args["limit"] = json!(limit);
            }
            let data = app.run(&token, tool, args).await;
            assert_eq!(data[key].as_array().unwrap().len(), count, "{tool}");
        }
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn invalid_arguments_are_protocol_errors_and_cannot_erase_fields(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let original = topic("reflector");
    app.run(&token, "bunsho_upsert", original.clone()).await;
    let mut invalid = vec![
        ("unknown", json!({})),
        ("bunsho_search", json!({"query":"sky","type":"idea"})),
        ("bunsho_list", json!({"type":"topic"})),
        ("bunsho_recent", json!({"limit":-1})),
        ("bunsho_get", json!({"slug":"reflector","revision_no":"1"})),
        (
            "bunsho_link",
            json!({"from_slug":"a","to_slug":"b","kind":"unknown"}),
        ),
    ];
    for field in [
        "slug",
        "entry_type",
        "title",
        "summary",
        "content",
        "rationale",
        "status",
        "tags",
        "change_note",
    ] {
        let mut incomplete = original.clone();
        incomplete.as_object_mut().unwrap().remove(field);
        invalid.push(("bunsho_upsert", incomplete));
    }
    let mut extra = original.clone();
    extra["type"] = json!("topic");
    invalid.push(("bunsho_upsert", extra));
    for (name, arguments) in invalid {
        let error = app
            .rpc(
                &token,
                "tools/call",
                json!({"name":name,"arguments":arguments}),
            )
            .await;
        assert_eq!(error["error"]["code"], -32602, "{error}");
        assert!(error.get("result").is_none());
    }
    let stored = entries::get_entry(&pool, "reflector").await.unwrap();
    assert_eq!(stored.revision_no, 1);
    assert_eq!(stored.fields.rationale, original["rationale"]);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn domain_errors_are_structured_and_database_errors_are_private(pool: PgPool) {
    let (app, token) = setup(&pool).await;
    let words: String = (0..120_000).map(|n| format!("{n:06} ")).collect();
    for (field, value, code) in [
        ("slug", json!("Bad slug"), "invalid_slug"),
        ("title", json!(" "), "blank_title"),
        ("entry_type", json!("idea"), "invalid_idea_status"),
        ("tags", json!(["x".repeat(65)]), "invalid_tags"),
        ("content", json!("\u{0}"), "invalid_text"),
        ("content", json!(words), "too_large"),
    ] {
        let mut entry = topic("reflector");
        entry[field] = value;
        let result = app.call(&token, "bunsho_upsert", entry, true).await;
        assert_eq!(result["code"], code);
        assert!(result["message"].is_string());
    }
    app.run(&token, "bunsho_upsert", topic("reflector")).await;
    let mut conflict = topic("reflector");
    conflict["entry_type"] = json!("decision");
    assert_eq!(
        app.call(&token, "bunsho_upsert", conflict, true).await["code"],
        "type_conflict"
    );
    entries::archive_entry(&pool, "reflector").await.unwrap();
    assert_eq!(
        app.call(&token, "bunsho_upsert", topic("reflector"), true)
            .await["code"],
        "archived"
    );
    let missing = json!({"slug":"reflector","revision_no":10});
    assert_eq!(
        app.call(&token, "bunsho_get", missing, true).await["code"],
        "not_found"
    );
    use std::sync::Mutex;
    use tracing_subscriber::fmt::MakeWriter;

    static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(|| LOG.make_writer())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let private = "private-tool-argument";
    app.run(&token, "bunsho_search", json!({"query":private}))
        .await;
    let invalid = json!({"name":"bunsho_list","arguments":{"status":private}});
    assert_eq!(
        app.rpc(&token, "tools/call", invalid).await["error"]["code"],
        -32602
    );
    sqlx::query("ALTER TABLE entries RENAME TO unavailable")
        .execute(&pool)
        .await
        .unwrap();
    let error = app
        .rpc(&token, "tools/call", json!({"name":"bunsho_recent"}))
        .await;
    assert_eq!(
        error["error"],
        json!({"code":-32603,"message":"internal error"})
    );
    let log = String::from_utf8(LOG.lock().unwrap().clone()).unwrap();
    assert!(log.contains("MCP database request failed"));
    assert!(!log.contains(&token));
    assert!(!log.contains(private));
}

const TOOLS_LIST: &str = r##"
{
  "tools": [
    {
      "annotations": {"destructiveHint": false, "idempotentHint": true, "openWorldHint": false, "readOnlyHint": true},
      "description": "Read a full entry with its rationale or fetch an immutable revision by revision_no. Links are always current and default to included for current entries and omitted for revisions.",
      "inputSchema": {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "additionalProperties": false,
        "properties": {
          "include_links": {"type": ["boolean", "null"]},
          "revision_no": {"format": "int64", "type": ["integer", "null"]},
          "slug": {"type": "string"}
        },
        "required": ["slug"],
        "type": "object"
      },
      "name": "bunsho_get",
      "outputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "Link": {
            "properties": {
              "from_slug": {"type": "string"},
              "kind": {"$ref": "#/$defs/LinkKind"},
              "to_slug": {"type": "string"}
            },
            "required": ["from_slug", "to_slug", "kind"],
            "type": "object"
          },
          "LinkKind": {
            "enum": ["relates_to", "supersedes", "originated_from", "implemented_by"],
            "type": "string"
          },
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {
          "actor_label": {"type": ["string", "null"]},
          "archived_at": {"type": ["string", "null"]},
          "change_note": {"type": ["string", "null"]},
          "content": {"type": "string"},
          "created_at": {"type": "string"},
          "entry_type": {"$ref": "#/$defs/EntryType"},
          "links": {"items": {"$ref": "#/$defs/Link"}, "type": ["array", "null"]},
          "rationale": {"type": "string"},
          "revision_no": {"format": "int64", "type": "integer"},
          "skill_ref": {"type": ["string", "null"]},
          "slug": {"type": "string"},
          "source_thread": {"type": ["string", "null"]},
          "status": {"$ref": "#/$defs/Status"},
          "summary": {"type": "string"},
          "tags": {"items": {"type": "string"}, "type": "array"},
          "title": {"type": "string"},
          "updated_at": {"type": ["string", "null"]}
        },
        "required": [
          "slug",
          "entry_type",
          "revision_no",
          "title",
          "summary",
          "content",
          "rationale",
          "status",
          "tags",
          "source_thread",
          "skill_ref",
          "created_at"
        ],
        "type": "object"
      }
    },
    {
      "annotations": {"destructiveHint": true, "idempotentHint": true, "openWorldHint": false, "readOnlyHint": false},
      "description": "Add (default) or remove a directed link from from_slug to to_slug. For supersedes, from_slug supersedes to_slug. Repeating the same action returns changed=false.",
      "inputSchema": {
        "$defs": {
          "LinkAction": {"enum": ["add", "remove"], "type": "string"},
          "LinkKind": {
            "enum": ["relates_to", "supersedes", "originated_from", "implemented_by"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "additionalProperties": false,
        "properties": {
          "action": {"anyOf": [{"$ref": "#/$defs/LinkAction"}, {"type": "null"}]},
          "from_slug": {"type": "string"},
          "kind": {"$ref": "#/$defs/LinkKind"},
          "to_slug": {"type": "string"}
        },
        "required": ["from_slug", "to_slug", "kind"],
        "type": "object"
      },
      "name": "bunsho_link",
      "outputSchema": {
        "$defs": {
          "LinkAction": {"enum": ["add", "remove"], "type": "string"},
          "LinkKind": {
            "enum": ["relates_to", "supersedes", "originated_from", "implemented_by"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {
          "action": {"$ref": "#/$defs/LinkAction"},
          "changed": {"type": "boolean"},
          "from_slug": {"type": "string"},
          "kind": {"$ref": "#/$defs/LinkKind"},
          "to_slug": {"type": "string"}
        },
        "required": ["from_slug", "to_slug", "kind", "action", "changed"],
        "type": "object"
      }
    },
    {
      "annotations": {"destructiveHint": false, "idempotentHint": true, "openWorldHint": false, "readOnlyHint": true},
      "description": "List compact entry summaries by last update, newest first. Archived entries are excluded by default. Limit defaults to 20 and is clamped to 1-100.",
      "inputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "additionalProperties": false,
        "properties": {
          "entry_type": {"anyOf": [{"$ref": "#/$defs/EntryType"}, {"type": "null"}]},
          "include_archived": {"type": ["boolean", "null"]},
          "limit": {"format": "uint32", "minimum": 0, "type": ["integer", "null"]},
          "status": {"anyOf": [{"$ref": "#/$defs/Status"}, {"type": "null"}]},
          "tag": {"type": ["string", "null"]}
        },
        "type": "object"
      },
      "name": "bunsho_list",
      "outputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          },
          "Summary": {
            "properties": {
              "archived_at": {"type": ["string", "null"]},
              "entry_type": {"$ref": "#/$defs/EntryType"},
              "revision_no": {"format": "int64", "type": "integer"},
              "slug": {"type": "string"},
              "status": {"$ref": "#/$defs/Status"},
              "summary": {"type": "string"},
              "tags": {"items": {"type": "string"}, "type": "array"},
              "title": {"type": "string"},
              "updated_at": {"type": "string"}
            },
            "required": [
              "slug",
              "entry_type",
              "status",
              "revision_no",
              "updated_at",
              "title",
              "summary",
              "tags",
              "archived_at"
            ],
            "type": "object"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {"entries": {"items": {"$ref": "#/$defs/Summary"}, "type": "array"}},
        "required": ["entries"],
        "type": "object"
      }
    },
    {
      "annotations": {"destructiveHint": false, "idempotentHint": true, "openWorldHint": false, "readOnlyHint": true},
      "description": "List recently updated, unarchived entries, newest first. Limit defaults to 10 and is clamped to 1-50.",
      "inputSchema": {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "additionalProperties": false,
        "properties": {"limit": {"format": "uint32", "minimum": 0, "type": ["integer", "null"]}},
        "type": "object"
      },
      "name": "bunsho_recent",
      "outputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          },
          "Summary": {
            "properties": {
              "archived_at": {"type": ["string", "null"]},
              "entry_type": {"$ref": "#/$defs/EntryType"},
              "revision_no": {"format": "int64", "type": "integer"},
              "slug": {"type": "string"},
              "status": {"$ref": "#/$defs/Status"},
              "summary": {"type": "string"},
              "tags": {"items": {"type": "string"}, "type": "array"},
              "title": {"type": "string"},
              "updated_at": {"type": "string"}
            },
            "required": [
              "slug",
              "entry_type",
              "status",
              "revision_no",
              "updated_at",
              "title",
              "summary",
              "tags",
              "archived_at"
            ],
            "type": "object"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {"entries": {"items": {"$ref": "#/$defs/Summary"}, "type": "array"}},
        "required": ["entries"],
        "type": "object"
      }
    },
    {
      "annotations": {"destructiveHint": false, "idempotentHint": true, "openWorldHint": false, "readOnlyHint": true},
      "description": "Search unarchived entries by text and optional filters. Returns ranked snippets and summaries. Limit defaults to 10 and is clamped to 1-50.",
      "inputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "additionalProperties": false,
        "properties": {
          "entry_type": {"anyOf": [{"$ref": "#/$defs/EntryType"}, {"type": "null"}]},
          "limit": {"format": "uint32", "minimum": 0, "type": ["integer", "null"]},
          "query": {"type": "string"},
          "status": {"anyOf": [{"$ref": "#/$defs/Status"}, {"type": "null"}]},
          "tag": {"type": ["string", "null"]}
        },
        "required": ["query"],
        "type": "object"
      },
      "name": "bunsho_search",
      "outputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "SearchHit": {
            "properties": {
              "entry_type": {"$ref": "#/$defs/EntryType"},
              "rank": {"format": "float", "type": "number"},
              "slug": {"type": "string"},
              "snippet": {"type": "string"},
              "status": {"$ref": "#/$defs/Status"},
              "summary": {"type": "string"},
              "tags": {"items": {"type": "string"}, "type": "array"},
              "title": {"type": "string"},
              "updated_at": {"type": "string"}
            },
            "required": [
              "slug",
              "entry_type",
              "title",
              "summary",
              "status",
              "tags",
              "updated_at",
              "rank",
              "snippet"
            ],
            "type": "object"
          },
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {"hits": {"items": {"$ref": "#/$defs/SearchHit"}, "type": "array"}},
        "required": ["hits"],
        "type": "object"
      }
    },
    {
      "annotations": {"destructiveHint": true, "idempotentHint": true, "openWorldHint": false, "readOnlyHint": false},
      "description": "Create or fully replace an entry. Call bunsho_get first before updating an existing slug. Omitted source_thread and skill_ref are cleared. Include change_note and source_thread when distilling a thread.",
      "inputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "additionalProperties": false,
        "properties": {
          "change_note": {"type": "string"},
          "content": {"type": "string"},
          "entry_type": {"$ref": "#/$defs/EntryType"},
          "rationale": {"type": "string"},
          "skill_ref": {"type": ["string", "null"]},
          "slug": {"type": "string"},
          "source_thread": {"type": ["string", "null"]},
          "status": {"$ref": "#/$defs/Status"},
          "summary": {"type": "string"},
          "tags": {"items": {"type": "string"}, "type": "array"},
          "title": {"type": "string"}
        },
        "required": [
          "slug",
          "entry_type",
          "title",
          "summary",
          "content",
          "rationale",
          "status",
          "tags",
          "change_note"
        ],
        "type": "object"
      },
      "name": "bunsho_upsert",
      "outputSchema": {
        "$defs": {
          "EntryType": {"enum": ["topic", "decision", "idea", "learning"], "type": "string"},
          "Status": {
            "enum": ["spark", "testing", "active", "validated", "superseded", "killed"],
            "type": "string"
          }
        },
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {
          "entry_type": {"$ref": "#/$defs/EntryType"},
          "revision_no": {"format": "int64", "type": "integer"},
          "slug": {"type": "string"},
          "status": {"$ref": "#/$defs/Status"},
          "updated_at": {"type": "string"}
        },
        "required": ["slug", "entry_type", "status", "revision_no", "updated_at"],
        "type": "object"
      }
    }
  ]
}
"##;
