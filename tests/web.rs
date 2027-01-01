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
use http_body_util::BodyExt;
use makami::axum::TrustedProxies;
use makami::password::{PasswordError, generate_temp_password};
use makami::postgres::StoreError;
use sqlx::{ConnectOptions, PgPool, types::Uuid};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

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
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(!refused.headers().contains_key(header::SET_COOKIE));
    assert!(text(refused).await.contains("Wrong username or password"));

    // Even the right password has to wait from the same client IP.
    let limited = sign_in(&app, PASSWORD).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers().contains_key(header::RETRY_AFTER));

    // A distinct client IP is tracked separately, proving ClientIp crosses Topcoat's TowerService.
    let other_ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    let other = sign_in_from(&app, other_ip, "wrong password").await;
    assert_eq!(other.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn login_route_limit_caps_bursts_per_client_ip(pool: PgPool) {
    let app = local_app(&pool).await;
    let ip_a = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 3));
    let ip_b = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 4));
    let invalid = "username=x&password=y".to_owned();

    for attempt in 1..=20 {
        let resp = submit_from(&app, ip_a, "/login", "", invalid.clone()).await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "attempt {attempt}");
    }

    let capped = submit_from(&app, ip_a, "/login", "", invalid.clone()).await;
    assert_eq!(capped.status(), StatusCode::TOO_MANY_REQUESTS);

    let unaffected = submit_from(&app, ip_b, "/login", "", invalid).await;
    assert_eq!(unaffected.status(), StatusCode::UNAUTHORIZED);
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
    assert_eq!(nul.status(), StatusCode::UNAUTHORIZED);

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
    let id = auth.operator(&headers).await.unwrap().unwrap().id;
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
    assert!(auth.operator(&headers).await.unwrap().is_some());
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
    let id = auth.operator(&current).await.unwrap().unwrap().id;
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
    assert_eq!(auth.operator(&current).await.unwrap().unwrap().id, id);
    assert!(auth.operator(&second).await.unwrap().is_none());
    assert_eq!(
        auth.change_password(id, new.clone(), PASSWORD.into(), &second, None)
            .await
            .unwrap(),
        PasswordChange::Refused
    );
    assert_eq!(sign_in(&app, &new).await.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        sign_in(&app, PASSWORD).await.status(),
        StatusCode::UNAUTHORIZED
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
        assert!(auth.operator(&headers).await.unwrap().is_none());
    }
    assert_eq!(sign_in(&app, &new).await.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        sign_in(&app, PASSWORD).await.status(),
        StatusCode::UNAUTHORIZED
    );
}
