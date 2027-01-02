use std::process::{Command, Output};

use bunsho_core::{operator, tokens};
use sqlx::{ConnectOptions, PgPool};

fn token(pool: &PgPool, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bunsho"))
        .arg("token")
        .args(args)
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .env("RUST_LOG", "trace")
        .output()
        .unwrap()
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn create_prints_once_list_redacts_and_revoke_accepts_id_or_name(pool: PgPool) {
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    let created = token(&pool, &["create", "--name", "agent"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert!(created.stderr.is_empty());
    let stdout = String::from_utf8(created.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    let raw = stdout.trim();
    assert!(raw.starts_with("bnsh_"));
    let verified = tokens::verify_token(&pool, raw).await.unwrap().unwrap();
    assert!(verified.allows(tokens::Scope::Read));
    assert!(verified.allows(tokens::Scope::Write));
    let other = token(
        &pool,
        &[
            "create",
            "--name",
            "reader",
            "--scopes",
            "read",
            "--expires-days",
            "7",
        ],
    );
    assert!(other.status.success());
    let listed = token(&pool, &["list"]);
    assert!(listed.status.success());
    assert!(listed.stderr.is_empty());
    let text = String::from_utf8(listed.stdout).unwrap();
    assert!(text.contains("agent\tread,write\t-"));
    assert!(text.contains("reader\tread\t"));
    assert!(!text.contains("bnsh_"));
    let hash: String =
        sqlx::query_scalar("SELECT encode(token_hash, 'hex') FROM api_tokens WHERE name = 'agent'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!text.contains(&hash));
    for arg in [&verified.id.to_string(), "reader"] {
        let revoked = token(&pool, &["revoke", arg]);
        assert!(revoked.status.success());
        assert!(!String::from_utf8_lossy(&revoked.stdout).contains("bnsh_"));
    }
    assert!(tokens::verify_token(&pool, raw).await.unwrap().is_none());
    assert!(
        tokens::list_tokens(&pool)
            .await
            .unwrap()
            .iter()
            .all(|t| t.revoked_at.is_some())
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn token_cli_rejects_invalid_arguments_and_missing_operator(pool: PgPool) {
    let missing = token(&pool, &["create", "--name", "agent"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("bunsho operator init"));
    for (option, value) in [
        ("--scopes", "read,admin"),
        ("--scopes", ""),
        ("--expires-days", "0"),
        ("--expires-days", "-1"),
    ] {
        let output = token(&pool, &["create", "--name", "agent", option, value]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn multiple_users_require_an_explicit_token_owner(pool: PgPool) {
    sqlx::query("INSERT INTO admin_users (username, password_hash) VALUES ('seba', 'unused'), ('deia', 'unused')")
        .execute(&pool).await.unwrap();
    for args in [
        &["create", "--name", "agent"][..],
        &["list"],
        &["revoke", "agent"],
    ] {
        let output = token(&pool, args);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("--user <username>"));
    }
    let created = token(&pool, &["create", "--user", " Deia ", "--name", "agent"]);
    assert!(created.status.success());
    let raw = String::from_utf8(created.stdout).unwrap();
    let owner = tokens::verify_token(&pool, raw.trim())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(owner.owner_username, "deia");
    for username in ["seba", "deia"] {
        let listed = token(&pool, &["list", "--user", username]);
        assert!(listed.status.success());
        assert_eq!(
            String::from_utf8_lossy(&listed.stdout).contains("agent"),
            username == "deia"
        );
    }
    assert!(
        !token(&pool, &["revoke", "agent", "--user", "seba"])
            .status
            .success()
    );
    assert!(
        token(&pool, &["revoke", "agent", "--user", "deia"])
            .status
            .success()
    );
    assert!(
        tokens::verify_token(&pool, raw.trim())
            .await
            .unwrap()
            .is_none()
    );
}
