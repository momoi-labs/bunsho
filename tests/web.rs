mod common;

use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::{Command, Stdio};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::request::Builder;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::Response;
use bunsho::auth::{Auth, PasswordChange};
use bunsho::server;
use bunsho_core::operator;
use bunsho_core::users::{Role, create_user, disable_user, get_user, reset_user_password};
use http_body_util::BodyExt;
use makami::axum::TrustedProxies;
use makami::password::{DUMMY_HASH, PasswordError, generate_temp_password};
use makami::postgres::StoreError;
use sqlx::{ConnectOptions, PgPool, types::Uuid};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

const CSP: &str = "default-src 'none'; style-src 'self'; img-src 'self' data:; form-action 'self'; \
                   base-uri 'none'; frame-ancestors 'none'";

fn app(pool: &PgPool, public_url: &str) -> Router {
    let public_url = public_url.parse().unwrap();
    server::router(pool.clone(), &public_url, TrustedProxies::default()).unwrap()
}

async fn local_app(pool: &PgPool) -> Router {
    operator::init(pool, "seba", PASSWORD).await.unwrap();
    app(pool, "http://localhost:3000")
}

async fn send_from(app: &Router, peer_ip: IpAddr, request: Builder, body: String) -> Response {
    let peer = ConnectInfo(SocketAddr::new(peer_ip, 40000));
    let request = request.extension(peer).body(Body::from(body)).unwrap();
    app.clone().oneshot(request).await.unwrap()
}

async fn send(app: &Router, request: Builder, body: String) -> Response {
    send_from(app, LOCALHOST, request, body).await
}

async fn get(app: &Router, path: &str, cookie: &str) -> Response {
    let request = Request::get(path).header(header::COOKIE, cookie);
    send(app, request, String::new()).await
}

/// Submit a form the way a browser does from Bunsho's own page.
async fn submit_from(
    app: &Router,
    peer_ip: IpAddr,
    path: &str,
    cookie: &str,
    form: String,
) -> Response {
    let request = Request::post(path)
        .header("sec-fetch-site", "same-origin")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookie);
    send_from(app, peer_ip, request, form).await
}

async fn submit(app: &Router, path: &str, cookie: &str, form: String) -> Response {
    submit_from(app, LOCALHOST, path, cookie, form).await
}

async fn sign_in_from(app: &Router, peer_ip: IpAddr, password: &str) -> Response {
    let form = format!("username=seba&password={}", password.replace(' ', "+"));
    submit_from(app, peer_ip, "/login", "", form).await
}

async fn sign_in(app: &Router, password: &str) -> Response {
    sign_in_from(app, LOCALHOST, password).await
}

fn set_cookie(headers: &HeaderMap) -> &str {
    headers[header::SET_COOKIE].to_str().unwrap()
}

fn cookie_pair(headers: &HeaderMap) -> String {
    set_cookie(headers).split(';').next().unwrap().to_owned()
}

async fn limited_page(response: Response) -> String {
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let headers = response.headers();
    assert!(headers.contains_key(header::RETRY_AFTER));
    assert_eq!(headers[header::CONTENT_SECURITY_POLICY], CSP);
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    text(response).await
}

async fn text(response: Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn signs_in_and_out_over_plain_http_on_localhost(pool: PgPool) {
    let app = local_app(&pool).await;

    let anonymous = get(&app, "/", "").await;
    assert_eq!(anonymous.status(), StatusCode::SEE_OTHER);
    assert_eq!(anonymous.headers()[header::LOCATION], "/login");

    let accepted = sign_in(&app, PASSWORD).await;
    assert_eq!(accepted.status(), StatusCode::SEE_OTHER);
    assert_eq!(accepted.headers()[header::LOCATION], "/");
    let issued = set_cookie(accepted.headers());
    assert!(issued.starts_with("bunsho_session="), "{issued}");
    assert!(
        issued.contains("; HttpOnly; SameSite=Lax; Path=/"),
        "{issued}"
    );
    assert!(!issued.contains("Secure"), "{issued}");

    let session = cookie_pair(accepted.headers());
    let home = get(&app, "/", &session).await;
    assert_eq!(home.status(), StatusCode::OK);
    assert!(text(home).await.contains("Signed in as seba"));
    let login = get(&app, "/login", &session).await;
    assert_eq!(login.headers()[header::LOCATION], "/");

    let out = submit(&app, "/logout", &session, String::new()).await;
    assert_eq!(out.headers()[header::LOCATION], "/login");
    assert!(set_cookie(out.headers()).starts_with("bunsho_session=; "));
    // Revoked on the server too, not only cleared in the browser.
    let replayed = get(&app, "/", &session).await;
    assert_eq!(replayed.status(), StatusCode::SEE_OTHER);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn https_hardens_the_session_cookie(pool: PgPool) {
    operator::init(&pool, "seba", PASSWORD).await.unwrap();
    let accepted = sign_in(&app(&pool, "https://bunsho.int.momoi.cloud"), PASSWORD).await;
    let issued = set_cookie(accepted.headers());
    assert!(issued.starts_with("__Host-bunsho_session="), "{issued}");
    assert!(issued.ends_with("; Secure"), "{issued}");
    assert!(
        accepted
            .headers()
            .contains_key(header::STRICT_TRANSPORT_SECURITY)
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn wrong_password_is_refused_then_slowed_down(pool: PgPool) {
    let app = local_app(&pool).await;

    let refused = sign_in(&app, "wrong password").await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!refused.headers().contains_key(header::SET_COOKIE));
    assert!(text(refused).await.contains("Wrong username or password"));

    // Even the right password has to wait from the same client IP.
    let limited = sign_in(&app, PASSWORD).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers().contains_key(header::RETRY_AFTER));

    // A distinct client IP is tracked separately, proving ClientIp crosses Topcoat's TowerService.
    let other_ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    let other = sign_in_from(&app, other_ip, "wrong password").await;
    assert_eq!(other.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn login_route_limit_caps_bursts_per_client_ip(pool: PgPool) {
    let app = local_app(&pool).await;
    let ip_a = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 3));
    let ip_b = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 4));
    let invalid = "username=x&password=y".to_owned();

    for attempt in 1..=20 {
        let resp = submit_from(&app, ip_a, "/login", "", invalid.clone()).await;
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "attempt {attempt}"
        );
    }

    let capped = submit_from(&app, ip_a, "/login", "", invalid.clone()).await;
    let html = limited_page(capped).await;
    assert!(html.contains("Too many"), "{html}");

    let unaffected = submit_from(&app, ip_b, "/login", "", invalid).await;
    assert_eq!(unaffected.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn forms_from_another_site_are_rejected(pool: PgPool) {
    let app = local_app(&pool).await;
    for path in ["/login", "/logout"] {
        let cross_site = Request::post(path)
            .header("sec-fetch-site", "cross-site")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        let form = format!("username=seba&password={}", PASSWORD.replace(' ', "+"));
        let response = send(&app, cross_site, form).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn pages_carry_security_headers_and_escape_input(pool: PgPool) {
    let app = local_app(&pool).await;
    let form = "username=%22%3E%3Cscript%3E&password=x".to_owned();
    let page = submit(&app, "/login", "", form).await;
    let headers = page.headers().clone();
    assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));
    assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    // The quote cannot close the attribute it is echoed into.
    let html = text(page).await;
    assert!(html.contains(r#"value="&quot;"#), "{html}");

    // NUL bytes in username must be refused cleanly rather than failing inside PostgreSQL.
    let nul = submit(&app, "/login", "", "username=a%00b&password=x".to_owned()).await;
    assert_eq!(nul.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let css = get(&app, "/app.css", "").await;
    assert_eq!(css.status(), StatusCode::OK);
    assert!(
        css.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/css")
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn readiness_follows_the_database(pool: PgPool) {
    let app = app(&pool, "http://localhost:3000");
    assert_eq!(get(&app, "/healthz", "").await.status(), StatusCode::OK);
    assert_eq!(get(&app, "/readyz", "").await.status(), StatusCode::OK);

    pool.close().await;
    let status = get(&app, "/readyz", "").await.status();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(get(&app, "/healthz", "").await.status(), StatusCode::OK);
}

async fn session(app: &Router) -> HeaderMap {
    let response = sign_in(app, PASSWORD).await;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        cookie_pair(response.headers()).parse().unwrap(),
    );
    headers
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn password_change_checks_current_password_and_backs_off(pool: PgPool) {
    let app = local_app(&pool).await;
    let auth = Auth::new(pool, false).unwrap();
    let headers = session(&app).await;
    let id = auth.session_user(&headers).await.unwrap().unwrap().id;
    let new = generate_temp_password();
    assert_eq!(
        auth.change_password(id, "wrong".into(), new.clone(), &headers, Some(LOCALHOST))
            .await
            .unwrap(),
        PasswordChange::Refused
    );
    assert!(matches!(
        auth.change_password(id, PASSWORD.into(), new, &headers, Some(LOCALHOST))
            .await,
        Err(StoreError::RateLimited(_))
    ));
    let other = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    assert!(matches!(
        auth.change_password(
            id,
            PASSWORD.into(),
            "12345678901".into(),
            &headers,
            Some(other)
        )
        .await,
        Err(StoreError::Password(PasswordError::TooShort {
            min_len: 12
        }))
    ));
    assert!(auth.session_user(&headers).await.unwrap().is_some());
    assert_eq!(
        sign_in(&app, PASSWORD).await.status(),
        StatusCode::SEE_OTHER
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn password_change_requires_and_keeps_only_the_callers_live_session(pool: PgPool) {
    let app = local_app(&pool).await;
    let auth = Auth::new(pool, false).unwrap();
    let current = session(&app).await;
    let second = session(&app).await;
    let id = auth.session_user(&current).await.unwrap().unwrap().id;
    let new = generate_temp_password();
    for (owner, headers) in [(Uuid::nil(), &current), (id, &HeaderMap::new())] {
        assert_eq!(
            auth.change_password(owner, PASSWORD.into(), new.clone(), headers, None)
                .await
                .unwrap(),
            PasswordChange::Refused
        );
    }
    assert_eq!(
        auth.change_password(id, PASSWORD.into(), new.clone(), &current, None)
            .await
            .unwrap(),
        PasswordChange::Changed
    );
    assert_eq!(auth.session_user(&current).await.unwrap().unwrap().id, id);
    assert!(auth.session_user(&second).await.unwrap().is_none());
    assert_eq!(
        auth.change_password(id, new.clone(), PASSWORD.into(), &second, None)
            .await
            .unwrap(),
        PasswordChange::Refused
    );
    assert_eq!(sign_in(&app, &new).await.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        sign_in(&app, PASSWORD).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn reset_password_reads_one_line_and_revokes_every_session(pool: PgPool) {
    let app = local_app(&pool).await;
    let auth = Auth::new(pool.clone(), false).unwrap();
    let sessions = [session(&app).await, session(&app).await];
    let mut child = Command::new(env!("CARGO_BIN_EXE_bunsho"))
        .args(["operator", "reset-password", "Seba", "--password-stdin"])
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .env("RUST_LOG", "trace")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let new = format!(" {} ", generate_temp_password());
    write!(child.stdin.take().unwrap(), "{new}\r\nignored\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains(&new));
    }
    for headers in sessions {
        assert!(auth.session_user(&headers).await.unwrap().is_none());
    }
    assert_eq!(sign_in(&app, &new).await.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        sign_in(&app, PASSWORD).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

fn location(response: &Response) -> &str {
    response.headers()[header::LOCATION].to_str().unwrap()
}

const XSS: &str = "%3Cscript%3Ealert(1)%3C%2Fscript%3E%3Cimg+src%3Dx+onerror%3Dalert(1)%3E";

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn entries_flow_through_create_edit_history_and_restore(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());

    let home = get(&app, "/", &cookie).await;
    assert_eq!(home.headers()[header::CONTENT_SECURITY_POLICY], CSP);
    let html = text(home).await;
    assert!(html.contains("No entries yet"), "{html}");
    assert!(!html.contains("<table"));
    assert!(!html.contains("<script"));
    assert!(!html.contains("style="));

    let blank = format!("slug=first&entry_type=topic&title=+&status=spark&content={XSS}");
    let refused = submit(&app, "/entries/new", &cookie, blank).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(refused).await;
    assert!(html.contains("Title cannot be blank."), "{html}");
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
    assert!(!html.contains("<script>"));

    let reserved = "slug=new&entry_type=topic&title=T&status=spark&content=x".to_owned();
    let refused = submit(&app, "/entries/new", &cookie, reserved).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let form = format!(
        "slug=first&entry_type=topic&title=Primeiro+tema&status=spark&rationale=Porque+sim\
         &content={XSS}&tags=a%2C+b%2C+&change_note=created"
    );
    let created = submit(&app, "/entries/new", &cookie, form).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&created), "/entries/first");

    let detail = text(get(&app, "/entries/first", &cookie).await).await;
    assert!(detail.contains("Porque sim"));
    assert!(
        detail.contains("&lt;img src=x onerror=alert(1)&gt;"),
        "{detail}"
    );
    assert!(detail.contains("aria-current=\"page\""));

    let edit = "title=Primeiro+tema&status=testing&rationale=Porque+sim&content=new+body\
                &tags=a&change_note=second"
        .to_owned();
    let edited = submit(&app, "/entries/first/edit", &cookie, edit).await;
    assert_eq!(edited.status(), StatusCode::SEE_OTHER);

    let history = text(get(&app, "/entries/first?tab=history", &cookie).await).await;
    assert!(history.contains("user:seba"), "{history}");
    assert!(!history.contains("diff-viewer"), "{history}");
    assert!(history.find("id=\"rev-2\"") < history.find("id=\"rev-1\""));
    for query in [
        "action=compare",
        "action=compare&rev=1",
        "action=compare&rev=1&rev=9",
        "action=restore",
        "action=restore&rev=2",
        "action=restore&rev=1&rev=2",
    ] {
        let path = format!("/entries/first?tab=history&{query}");
        let hint = text(get(&app, &path, &cookie).await).await;
        assert!(hint.contains("id=\"history-hint\""), "{query}: {hint}");
        assert!(!hint.contains("/revisions/"), "{query}: {hint}");
    }
    let confirm = "/entries/first?tab=history&action=restore&rev=1";
    let confirm = text(get(&app, confirm, &cookie).await).await;
    assert!(
        confirm.contains("action=\"/entries/first/revisions/1/restore\""),
        "{confirm}"
    );
    assert!(confirm.contains("name=\"change_note\""));
    let backwards = text(get(&app, "/entries/first?from=2&to=1", &cookie).await).await;
    assert!(backwards.contains("Changes from r2 to r1"), "{backwards}");
    let compare = "/entries/first?tab=history&action=compare&rev=2&rev=1";
    let history = text(get(&app, compare, &cookie).await).await;
    assert!(history.contains("popovertarget=\"restore-r1\""));
    assert!(history.contains("data-change=\"added\""), "{history}");
    assert!(history.contains("Changes from r1 to r2"));

    let restored = submit(
        &app,
        "/entries/first/revisions/1/restore",
        &cookie,
        "change_note=back".to_owned(),
    )
    .await;
    assert_eq!(restored.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&restored), "/entries/first?tab=history");
    let revisions = bunsho_core::entries::list_revisions(&pool, "first")
        .await
        .unwrap();
    assert_eq!(revisions.len(), 3);

    let search = text(get(&app, "/?q=primeiro", &cookie).await).await;
    assert!(search.contains("<mark>"), "{search}");
    let empty = text(get(&app, "/?q=zzzzqqq", &cookie).await).await;
    assert!(empty.contains("No entries match your filters."));
    assert!(empty.contains("Clear"));

    let archived = submit(&app, "/entries/first/archive", &cookie, String::new()).await;
    assert_eq!(archived.status(), StatusCode::SEE_OTHER);
    let guard = text(get(&app, "/entries/first/edit", &cookie).await).await;
    assert!(guard.contains("alert-rail"), "{guard}");
    assert!(guard.contains("Go to Unarchive"), "{guard}");
    assert!(!guard.contains("name=\"title\""), "{guard}");
    let compare = "/entries/first?tab=history&action=compare&rev=1&rev=2";
    let compare = text(get(&app, compare, &cookie).await).await;
    assert!(compare.contains("diff-viewer"));
    assert!(!compare.contains("/restore\""), "{compare}");
    let refused = submit(
        &app,
        "/entries/first/edit",
        &cookie,
        "title=X&status=spark".to_owned(),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let unarchived = submit(&app, "/entries/first/unarchive", &cookie, String::new()).await;
    assert_eq!(unarchived.status(), StatusCode::SEE_OTHER);
    let editable = text(get(&app, "/entries/first/edit", &cookie).await).await;
    assert!(editable.contains("name=\"title\""), "{editable}");

    let token = bunsho_core::tokens::create_token_for(
        &pool,
        operator_id(&pool).await,
        "csrf",
        &[bunsho_core::tokens::Scope::Read],
        None,
    )
    .await
    .unwrap();
    for path in [
        "/entries/new".to_owned(),
        "/entries/first/edit".to_owned(),
        "/entries/first/archive".to_owned(),
        "/entries/first/unarchive".to_owned(),
        "/entries/first/links".to_owned(),
        "/entries/first/links/remove".to_owned(),
        "/entries/first/revisions/1/restore".to_owned(),
        "/settings/tokens".to_owned(),
        format!("/settings/tokens/{}/revoke", token.info.id),
        "/settings/password".to_owned(),
        "/password/setup".to_owned(),
    ] {
        let cross_site = Request::post(&path)
            .header("sec-fetch-site", "cross-site")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, &cookie);
        let response = send(&app, cross_site, String::new()).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        let foreign = Request::post(&path)
            .header(header::ORIGIN, "https://evil.example")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, &cookie);
        let response = send(&app, foreign, String::new()).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
    assert!(
        bunsho_core::tokens::list_tokens(&pool).await.unwrap()[0]
            .revoked_at
            .is_none()
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn settings_show_a_token_once_and_revoke_it(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());

    for path in ["/settings/tokens", "/settings/password"] {
        let fallback = get(&app, path, &cookie).await;
        assert_eq!(fallback.status(), StatusCode::SEE_OTHER, "{path}");
        assert_eq!(location(&fallback), "/settings");
    }

    let created = submit(
        &app,
        "/settings/tokens",
        &cookie,
        "name=ci&read=on".to_owned(),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let cache: Vec<_> = created
        .headers()
        .get_all(header::CACHE_CONTROL)
        .iter()
        .collect();
    assert_eq!(cache, ["private, no-store"]);
    let html = text(created).await;
    let start = html.find("bnsh_").expect("secret shown");
    let secret: String = html[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let again = text(get(&app, "/settings", &cookie).await).await;
    assert!(!again.contains(&secret));

    let duplicate = submit(
        &app,
        "/settings/tokens",
        &cookie,
        "name=ci&read=on".to_owned(),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let bearer = |secret: &str| {
        Request::get("/api/v1/entries").header(header::AUTHORIZATION, format!("Bearer {secret}"))
    };
    assert_eq!(
        send(&app, bearer(&secret), String::new()).await.status(),
        StatusCode::OK
    );

    let id = bunsho_core::tokens::list_tokens(&pool).await.unwrap()[0].id;
    let revoked = submit(
        &app,
        &format!("/settings/tokens/{id}/revoke"),
        &cookie,
        String::new(),
    )
    .await;
    assert_eq!(revoked.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        send(&app, bearer(&secret), String::new()).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let recreated = submit(
        &app,
        "/settings/tokens",
        &cookie,
        "name=ci&write=on".to_owned(),
    )
    .await;
    assert_eq!(recreated.status(), StatusCode::OK);

    let other = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    let mismatch = "current_password=x&new_password=abc&confirm_password=abd".to_owned();
    let refused = submit(&app, "/settings/password", &cookie, mismatch).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!text(refused).await.contains("abd"));

    let change = format!(
        "current_password={}&new_password=another+long+password&confirm_password=another+long+password",
        PASSWORD.replace(' ', "+")
    );
    let changed = submit(&app, "/settings/password", &cookie, change).await;
    assert_eq!(changed.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&changed), "/settings?password=updated");
    assert_eq!(
        get(&app, "/settings", &cookie).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        get(&app, "/settings", &other).await.status(),
        StatusCode::SEE_OTHER
    );
    let wrong = "current_password=nope&new_password=another+long+password&confirm_password=another+long+password".to_owned();
    let refused = submit(&app, "/settings/password", &cookie, wrong).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

async fn operator_id(pool: &PgPool) -> Uuid {
    sqlx::query_scalar("SELECT id FROM admin_users WHERE username = 'seba'")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn seed(pool: &PgPool, slug: &str, fields: bunsho_core::entries::Fields) {
    bunsho_core::entries::upsert_entry(
        pool,
        slug,
        bunsho_core::entries::EntryType::Topic,
        &fields,
        bunsho_core::entries::Actor::Token {
            owner: "seba",
            name: "api",
        },
        "",
    )
    .await
    .unwrap();
}

fn topic(title: &str) -> bunsho_core::entries::Fields {
    bunsho_core::entries::Fields {
        title: title.to_owned(),
        summary: String::new(),
        content: String::new(),
        rationale: String::new(),
        status: bunsho_core::entries::Status::Active,
        tags: vec![],
        source_thread: None,
        skill_ref: None,
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn creating_a_taken_slug_is_refused_inline(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    seed(&pool, "taken", topic("Original")).await;
    let form = "slug=taken&entry_type=decision&title=Impostor&status=spark".to_owned();
    let refused = submit(&app, "/entries/new", &cookie, form).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(refused).await;
    assert!(
        html.contains("An entry with this slug already exists."),
        "{html}"
    );
    assert!(html.contains("value=\"Impostor\""));
    let entry = bunsho_core::entries::get_entry(&pool, "taken")
        .await
        .unwrap();
    assert_eq!(entry.fields.title, "Original");
    assert_eq!(entry.revision_no, 1);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn huge_token_expiry_is_refused_and_settings_keep_working(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    for days in ["100000000", "3651", "0", "-1", "soon"] {
        let form = format!("name=far&read=on&expires_days={days}");
        let refused = submit(&app, "/settings/tokens", &cookie, form).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "{days}");
        assert!(
            text(refused)
                .await
                .contains("Enter a number from 1 to 3650.")
        );
    }
    let decade = "name=far&read=on&expires_days=3650".to_owned();
    assert_eq!(
        submit(&app, "/settings/tokens", &cookie, decade)
            .await
            .status(),
        StatusCode::OK
    );
    let settings = get(&app, "/settings", &cookie).await;
    assert_eq!(settings.status(), StatusCode::OK);
    let html = text(settings).await;
    assert!(html.contains("Clients using “far” stop working."));
    assert!(!html.contains("confirm-row"));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn search_can_include_archived_entries(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    seed(&pool, "lamp", topic("Lantern live")).await;
    seed(&pool, "old-lamp", topic("Lantern retired")).await;
    bunsho_core::entries::archive_entry(&pool, "old-lamp")
        .await
        .unwrap();
    let live = text(get(&app, "/?q=lantern", &cookie).await).await;
    assert!(live.contains("/entries/lamp"));
    assert!(!live.contains("/entries/old-lamp"));
    let all = text(get(&app, "/?q=lantern&include_archived=on", &cookie).await).await;
    assert!(all.contains("/entries/old-lamp"), "{all}");
    assert!(all.contains(">Archived<"), "{all}");
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn unchanged_tags_with_commas_survive_an_edit(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    let mut fields = topic("Tags");
    fields.tags = vec!["a,b".to_owned(), "c".to_owned()];
    seed(&pool, "tagged", fields).await;
    let edit = text(get(&app, "/entries/tagged/edit", &cookie).await).await;
    assert!(edit.contains("value=\"&quot;a,b&quot;, c\""), "{edit}");
    let form = "title=Tags+renamed&status=active&tags=%22a%2Cb%22%2C+c".to_owned();
    let saved = submit(&app, "/entries/tagged/edit", &cookie, form).await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let entry = bunsho_core::entries::get_entry(&pool, "tagged")
        .await
        .unwrap();
    assert_eq!(entry.fields.title, "Tags renamed");
    assert_eq!(entry.fields.tags, ["a,b", "c"]);
    let form = "title=Tags+renamed&status=active&tags=a%2C+b".to_owned();
    submit(&app, "/entries/tagged/edit", &cookie, form).await;
    let entry = bunsho_core::entries::get_entry(&pool, "tagged")
        .await
        .unwrap();
    assert_eq!(entry.fields.tags, ["a", "b"]);
    let compare = "/entries/tagged?tab=history&action=compare&rev=2&rev=3";
    let diff = text(get(&app, compare, &cookie).await).await;
    assert!(diff.contains("&quot;a,b&quot;, c") || diff.contains("\"a,b\", c"));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn history_diff_search_and_references_stay_inert(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    let mut fields = topic("Beacon <script>alert(1)</script>");
    fields.content = "beacon <img src=x onerror=alert(1)>".to_owned();
    fields.source_thread = Some("https://example.com/thread".to_owned());
    fields.skill_ref = Some("javascript:alert(1)".to_owned());
    seed(&pool, "beacon", fields.clone()).await;
    fields.content = "beacon <script>alert(2)</script>".to_owned();
    fields.skill_ref = Some("http://example.com/skill".to_owned());
    seed(&pool, "beacon", fields).await;

    let detail = text(get(&app, "/entries/beacon", &cookie).await).await;
    assert!(
        detail.contains("<a href=\"https://example.com/thread\""),
        "{detail}"
    );
    assert!(!detail.contains("href=\"http://example.com/skill\""));
    assert!(detail.contains("http://example.com/skill"));
    assert!(!detail.contains("href=\"javascript:"));
    for scheme in [
        "javascript:alert(1)",
        "data:text/html,x",
        "JaVaScRiPt:alert(1)",
    ] {
        let mut unsafe_links = topic("Unsafe");
        unsafe_links.source_thread = Some(scheme.to_owned());
        unsafe_links.skill_ref = Some(scheme.to_owned());
        seed(&pool, "unsafe", unsafe_links).await;
        let page = text(get(&app, "/entries/unsafe", &cookie).await).await;
        assert_eq!(page.matches(scheme).count(), 2, "{page}");
        assert!(!page.contains(&format!("href=\"{scheme}")), "{page}");
    }
    let compare = "/entries/beacon?tab=history&action=compare&rev=1&rev=2";
    let first = text(get(&app, compare, &cookie).await).await;
    assert!(!first.contains("href=\"javascript:"));
    assert!(first.contains("javascript:alert(1)"));

    for page in [
        text(get(&app, "/entries/beacon?tab=history", &cookie).await).await,
        text(get(&app, "/?q=beacon", &cookie).await).await,
    ] {
        assert!(!page.contains("<script"), "{page}");
        assert!(!page.contains("<img"), "{page}");
        assert!(page.contains("&lt;script&gt;alert("), "{page}");
    }
    let search = text(get(&app, "/?q=beacon", &cookie).await).await;
    assert!(search.contains("<mark>"), "{search}");
    let history = text(get(&app, compare, &cookie).await).await;
    assert!(
        history.contains("&lt;img src=x onerror=alert(1)&gt;"),
        "{history}"
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn links_noop_edits_pagination_and_archived_restore(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    for i in 0..30 {
        seed(
            &pool,
            &format!("note-{i:02}"),
            topic(&format!("Note {i:02}")),
        )
        .await;
    }

    let link = "to=note-01&kind=relates_to".to_owned();
    let added = submit(&app, "/entries/note-00/links", &cookie, link.clone()).await;
    assert_eq!(added.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&added), "/entries/note-00");
    let detail = text(get(&app, "/entries/note-00", &cookie).await).await;
    assert!(detail.contains("href=\"/entries/note-01\""), "{detail}");
    let removed = submit(&app, "/entries/note-00/links/remove", &cookie, link).await;
    assert_eq!(removed.status(), StatusCode::SEE_OTHER);
    let detail = text(get(&app, "/entries/note-00", &cookie).await).await;
    assert!(!detail.contains("href=\"/entries/note-01\""));

    let unknown = "to=ghost&kind=supersedes".to_owned();
    let refused = submit(&app, "/entries/note-00/links", &cookie, unknown).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(refused).await;
    assert!(html.contains("No entry with slug ghost."), "{html}");
    assert!(html.contains("value=\"ghost\""), "{html}");
    assert!(
        html.contains("aria-describedby=\"link-to-error\""),
        "{html}"
    );

    let same = "title=Note+00&status=active&change_note=nothing".to_owned();
    let saved = submit(&app, "/entries/note-00/edit", &cookie, same).await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let entry = bunsho_core::entries::get_entry(&pool, "note-00")
        .await
        .unwrap();
    assert_eq!(entry.revision_no, 1);

    let first = text(get(&app, "/", &cookie).await).await;
    assert!(first.contains("href=\"/?offset=25\""), "{first}");
    assert!(!first.contains(">Previous<"));
    let second = text(get(&app, "/?offset=25", &cookie).await).await;
    assert!(second.contains(">Previous<"), "{second}");
    assert!(!second.contains(">Next<"));
    assert_eq!(second.matches("href=\"/entries/note-").count(), 5);

    seed(&pool, "note-00", topic("Note zero")).await;
    bunsho_core::entries::archive_entry(&pool, "note-00")
        .await
        .unwrap();
    let refused = submit(
        &app,
        "/entries/note-00/revisions/1/restore",
        &cookie,
        String::new(),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(refused)
            .await
            .contains("Unarchive it before restoring.")
    );
    let revisions = bunsho_core::entries::list_revisions(&pool, "note-00")
        .await
        .unwrap();
    assert_eq!(revisions.len(), 2);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn settings_route_limits_cap_bursts_per_client_ip(pool: PgPool) {
    let app = local_app(&pool).await;
    let cookie = cookie_pair(sign_in(&app, PASSWORD).await.headers());
    let ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 5));
    let mismatch = "current_password=x&new_password=abc&confirm_password=abd".to_owned();
    for attempt in 1..=20 {
        let resp = submit_from(&app, ip, "/settings/password", &cookie, mismatch.clone()).await;
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "attempt {attempt}"
        );
    }
    let capped = submit_from(&app, ip, "/settings/password", &cookie, mismatch.clone()).await;
    let html = limited_page(capped).await;
    assert!(html.contains("Too many password attempts"), "{html}");
    assert!(!html.contains("abd"));

    for attempt in 1..=30 {
        let resp = submit_from(&app, ip, "/settings/tokens", &cookie, "name=+".to_owned()).await;
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "attempt {attempt}"
        );
    }
    let capped = submit_from(
        &app,
        ip,
        "/settings/tokens",
        &cookie,
        "name=x&read=on".to_owned(),
    )
    .await;
    let html = limited_page(capped).await;
    assert!(html.contains("Too many attempts"), "{html}");
    assert!(
        bunsho_core::tokens::list_tokens(&pool)
            .await
            .unwrap()
            .is_empty()
    );

    let other = submit(&app, "/settings/password", &cookie, mismatch).await;
    assert_eq!(other.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

const SETUP: &str = "/password/setup";

async fn temporary_user(pool: &PgPool) -> (Router, String) {
    let auth = Auth::new(pool.clone(), false).unwrap();
    let (actor, hash) = common::admin_session(pool).await;
    let created = create_user(pool, auth.passwords(), actor, &hash, "seba", Role::Member)
        .await
        .unwrap();
    (
        app(pool, "http://localhost:3000"),
        created.temporary_password.expose().to_owned(),
    )
}

async fn temporary_session(pool: &PgPool) -> (Router, String) {
    let (app, password) = temporary_user(pool).await;
    let response = sign_in(&app, &password).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&response), SETUP);
    (app, cookie_pair(response.headers()))
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn only_one_login_can_consume_a_temporary_password(pool: PgPool) {
    let (first, password) = temporary_user(&pool).await;
    let second = app(&pool, "http://localhost:3000");
    let (a, b) = tokio::join!(sign_in(&first, &password), sign_in(&second, &password));
    let (winner, loser) = if a.status() == StatusCode::SEE_OTHER {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(winner.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&winner), SETUP);
    assert_eq!(loser.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!loser.headers().contains_key(header::SET_COOKIE));
    let used: bool = sqlx::query_scalar(
        "SELECT password_temporary AND password_hash = $1 FROM admin_users WHERE username = 'seba'",
    )
    .bind(DUMMY_HASH)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(used);
    let replay = sign_in(&app(&pool, "http://localhost:3000"), &password).await;
    assert_eq!(replay.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        get_user(&pool, operator_id(&pool).await)
            .await
            .unwrap()
            .active_sessions,
        1
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn temporary_sessions_can_only_set_a_password_or_sign_out(pool: PgPool) {
    let (app, cookie) = temporary_session(&pool).await;
    seed(&pool, "first", topic("Original")).await;
    seed(&pool, "second", topic("Second")).await;
    for path in [
        "/",
        "/login",
        "/settings",
        "/settings/tokens",
        "/settings/password",
        "/entries/new",
        "/entries/first",
        "/entries/first/edit",
    ] {
        for method in ["GET", "HEAD"] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header(header::COOKIE, &cookie);
            let response = send(&app, request, String::new()).await;
            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{method} {path}");
            assert_eq!(location(&response), SETUP);
        }
    }
    for (path, body) in [
        ("/login", "username=seba&password=guess"),
        (
            "/entries/new",
            "slug=third&entry_type=topic&title=Third&status=active",
        ),
        ("/entries/first/edit", "title=Changed&status=active"),
        ("/entries/first/archive", ""),
        ("/entries/first/unarchive", ""),
        ("/entries/first/links", "to=second&kind=relates_to"),
        ("/entries/first/links/remove", "to=second&kind=relates_to"),
        ("/entries/first/revisions/1/restore", ""),
        ("/settings/tokens", "name=test&read=on"),
        ("/settings/tokens/test/revoke", ""),
        (
            "/settings/password",
            "new_password=changed&confirm_password=changed",
        ),
    ] {
        let response = submit(&app, path, &cookie, body.to_owned()).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM entries WHERE archived_at IS NULL),
         (SELECT count(*) FROM entry_revisions), (SELECT count(*) FROM entry_links),
         (SELECT count(*) FROM api_tokens)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(counts, (2, 2, 0, 0));
    let page = get(&app, SETUP, &cookie).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(page.headers()[header::CONTENT_SECURITY_POLICY], CSP);
    let html = text(page).await;
    assert!(html.contains("action=\"/logout\""));
    assert!(html.contains("action=\"/password/setup\""));
    assert!(!html.contains("current_password") && !html.contains("<script"));
    let logout = submit(&app, "/logout", &cookie, String::new()).await;
    assert_eq!(location(&logout), "/login");
    assert_eq!(location(&get(&app, SETUP, &cookie).await), "/login");
    assert_eq!(
        location(&submit(&app, SETUP, &cookie, String::new()).await),
        "/login"
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn setup_validates_and_retains_only_the_calling_session(pool: PgPool) {
    let (app, cookie) = temporary_session(&pool).await;
    let target = operator_id(&pool).await;
    sqlx::query(
        "INSERT INTO admin_sessions (admin_user_id, token_hash, expires_at)
                 VALUES ($1, 'other', now() + interval '1 hour')",
    )
    .bind(target)
    .execute(&pool)
    .await
    .unwrap();
    for (password, confirm, field) in [
        ("too-short", "too-short", "new_password"),
        ("long-enough-to-use", "different", "confirm_password"),
    ] {
        let form = format!("new_password={password}&confirm_password={confirm}");
        let response = submit(&app, SETUP, &cookie, form).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let html = text(response).await;
        assert!(html.contains("class=\"field-error\""));
        assert!(html.contains("aria-invalid=\"true\""));
        assert!(html.contains("aria-describedby="));
        assert!(html.contains(&format!("id=\"{field}-error\"")));
        assert!(!html.contains(password));
    }
    let new = generate_temp_password();
    let body = format!("new_password={new}&confirm_password={new}");
    let saved = submit(&app, SETUP, &cookie, body.clone()).await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&saved), "/");
    let detail = get_user(&pool, target).await.unwrap();
    assert_eq!(detail.active_sessions, 1);
    assert!(!detail.user.password_temporary);
    assert_eq!(get(&app, "/", &cookie).await.status(), StatusCode::OK);
    let page = get(&app, SETUP, &cookie).await;
    assert_eq!(page.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&page), "/");
    assert_eq!(
        submit(&app, SETUP, &cookie, body).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(location(&sign_in(&app, &new).await), "/");
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn stale_setup_cannot_overwrite_a_newer_temporary_password(pool: PgPool) {
    let auth = Auth::new(pool.clone(), false).unwrap();
    let (actor, hash) = common::admin_session(&pool).await;
    let created = create_user(&pool, auth.passwords(), actor, &hash, "seba", Role::Member)
        .await
        .unwrap();
    let app = app(&pool, "http://localhost:3000");
    let response = sign_in(&app, created.temporary_password.expose()).await;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        cookie_pair(response.headers()).parse().unwrap(),
    );
    let target = created.user.id;
    let next = reset_user_password(&pool, auth.passwords(), actor, &hash, target)
        .await
        .unwrap();
    assert_eq!(
        auth.set_initial_password(target, generate_temp_password(), &headers)
            .await
            .unwrap(),
        PasswordChange::Refused
    );
    assert!(auth.session_user(&headers).await.unwrap().is_none());
    assert_eq!(location(&sign_in(&app, next.expose()).await), SETUP);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn a_login_racing_disable_or_reset_leaves_no_live_session(pool: PgPool) {
    let app = local_app(&pool).await;
    let target = operator_id(&pool).await;
    let auth = Auth::new(pool.clone(), false).unwrap();
    let (actor, hash) = common::admin_session(&pool).await;
    let (login, reset) = tokio::join!(
        sign_in(&app, PASSWORD),
        reset_user_password(&pool, auth.passwords(), actor, &hash, target)
    );
    let temp = reset.unwrap();
    assert!(matches!(
        login.status(),
        StatusCode::SEE_OTHER | StatusCode::UNPROCESSABLE_ENTITY
    ));
    assert_eq!(get_user(&pool, target).await.unwrap().active_sessions, 0);
    let (login, disable) = tokio::join!(
        sign_in_from(&app, IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)), temp.expose()),
        disable_user(&pool, actor, &hash, target)
    );
    disable.unwrap();
    assert!(matches!(
        login.status(),
        StatusCode::SEE_OTHER | StatusCode::UNPROCESSABLE_ENTITY
    ));
    assert_eq!(get_user(&pool, target).await.unwrap().active_sessions, 0);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn setup_limit_renders_the_password_page_with_retry_after(pool: PgPool) {
    let (app, cookie) = temporary_session(&pool).await;
    for _ in 0..20 {
        let response = submit(&app, SETUP, &cookie, "new_password=mismatch".to_owned()).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    let capped = submit(&app, SETUP, &cookie, String::new()).await;
    let html = limited_page(capped).await;
    assert!(html.contains("alert-danger"));
    assert!(html.contains("action=\"/password/setup\""));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn only_one_session_can_change_the_same_password(pool: PgPool) {
    let app = local_app(&pool).await;
    let first = session(&app).await;
    let second = session(&app).await;
    let id = operator_id(&pool).await;
    let auth = Auth::new(pool.clone(), false).unwrap();
    let other = Auth::new(pool.clone(), false).unwrap();
    let (a, b) = tokio::join!(
        auth.change_password(id, PASSWORD.into(), generate_temp_password(), &first, None),
        other.change_password(id, PASSWORD.into(), generate_temp_password(), &second, None)
    );
    let (kept, revoked) = match (a.unwrap(), b.unwrap()) {
        (PasswordChange::Changed, PasswordChange::Refused) => (&first, &second),
        (PasswordChange::Refused, PasswordChange::Changed) => (&second, &first),
        result => panic!("expected one password change, got {result:?}"),
    };
    assert!(auth.session_user(kept).await.unwrap().is_some());
    assert!(auth.session_user(revoked).await.unwrap().is_none());
}
