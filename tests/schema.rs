#[test]
fn auth_migration_is_makamis_schema_verbatim() {
    let copy = include_str!("../migrations/0001_makami_auth.sql");
    assert_eq!(copy, makami::postgres::SCHEMA_SQL);
}

#[sqlx::test(migrations = false)]
async fn upgrade_preserves_the_operator_credentials_and_revision_labels(pool: sqlx::PgPool) {
    use axum::http::{HeaderMap, header};
    use bunsho::auth::{Auth, Login};
    use bunsho_core::MIGRATOR;
    use bunsho_core::entries::list_revisions;
    use bunsho_core::tokens::{Scope, create_token, verify_token};
    use bunsho_core::users::Role;
    use makami::password::{PasswordPool, generate_temp_password};
    use sqlx::migrate::Migrator;

    Migrator::with_migrations(
        MIGRATOR
            .iter()
            .filter(|m| m.version <= 4)
            .cloned()
            .collect(),
    )
    .run(&pool)
    .await
    .unwrap();
    let password = generate_temp_password();
    let hash = PasswordPool::new(1).hash(password.clone()).await.unwrap();
    sqlx::query("INSERT INTO admin_users (username, password_hash) VALUES ('seba', $1)")
        .bind(hash)
        .execute(&pool)
        .await
        .unwrap();
    let auth = Auth::new(pool.clone(), false).unwrap();
    let Login::Accepted { cookies, .. } = auth
        .login("seba", password, None, &HeaderMap::new())
        .await
        .unwrap()
    else {
        panic!("expected a live session before upgrade");
    };
    let mut headers = HeaderMap::new();
    let cookie = cookies[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    headers.insert(header::COOKIE, cookie.parse().unwrap());
    let raw = create_token(&pool, "agent", &[Scope::Read], None)
        .await
        .unwrap();
    sqlx::query(
        "WITH entry AS (
             INSERT INTO entries (slug, entry_type, title, status, content, revision_no)
             VALUES ('old', 'topic', 'Old', 'active', 'Body', 2) RETURNING id
         )
         INSERT INTO entry_revisions (entry_id, revision_no, title, status, content, actor_label, summary, rationale, tags)
         SELECT id, n, 'Old', 'active', 'Body', label, '', '', '{}' FROM entry
         CROSS JOIN (VALUES (1, 'operator:seba'), (2, 'token:agent')) AS actors(n, label)",
    ).execute(&pool).await.unwrap();

    MIGRATOR.run(&pool).await.unwrap();
    let user = auth.session_user(&headers).await.unwrap().unwrap();
    assert_eq!(user.username, "seba");
    assert_eq!(user.role, Role::Admin);
    assert!(!user.must_change_password);
    assert_eq!(
        verify_token(&pool, &raw)
            .await
            .unwrap()
            .unwrap()
            .owner_username,
        user.username
    );
    let role: Role = sqlx::query_scalar(
        "INSERT INTO admin_users (username, password_hash) VALUES ('deia', 'unused') RETURNING role",
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(role, Role::Member);
    let dropped: bool =
        sqlx::query_scalar("SELECT to_regclass('admin_users_one_operator_idx') IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(dropped);
    let history = list_revisions(&pool, "old").await.unwrap();
    assert_eq!(history[0].actor_label, "token:agent");
    assert_eq!(history[1].actor_label, "operator:seba");
}
