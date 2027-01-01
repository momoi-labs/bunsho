use bunsho_core::MIGRATOR;
use sqlx::{PgPool, migrate::Migrator};

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn clean_pg19_has_stored_search_and_both_indexes(pool: PgPool) {
    let version: i32 =
        sqlx::query_scalar("SELECT current_setting('server_version_num')::int / 10000")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(version, 19);
    let generated: String = sqlx::query_scalar(
        "SELECT attgenerated::text FROM pg_attribute WHERE attrelid = 'entries'::regclass
         AND attname = 'search_doc' AND atttypid = 'tsvector'::regtype",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(generated, "s");
    let indexes: Vec<String> =
        sqlx::query_scalar("SELECT indexdef FROM pg_indexes WHERE tablename = 'entries'")
            .fetch_all(&pool)
            .await
            .unwrap();
    for expected in ["USING gin (search_doc)", "USING gin (title gin_trgm_ops)"] {
        assert!(
            indexes
                .iter()
                .any(|definition| definition.contains(expected)),
            "{indexes:?}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn upgrade_populates_and_maintains_weights(pool: PgPool) {
    let previous = Migrator::with_migrations(
        MIGRATOR
            .iter()
            .filter(|m| m.version <= 2)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO entries (slug, entry_type, status, title, summary, rationale, content)
         VALUES ('seed', 'decision', 'active', 'Alpha', 'Beta', 'Gamma', 'Delta')",
    )
    .execute(&pool)
    .await
    .unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    let doc: String = sqlx::query_scalar("SELECT search_doc::text FROM entries")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(doc, "'alpha':1A 'beta':2B 'delta':4C 'gamma':3B");
    let updated: bool = sqlx::query_scalar(
        "UPDATE entries SET title = 'Omega' RETURNING search_doc @@ to_tsquery('simple', 'omega:A & !alpha')",
    ).fetch_one(&pool).await.unwrap();
    assert!(updated);
}

#[sqlx::test(migrations = false)]
async fn upgrade_releases_only_revoked_names(pool: PgPool) {
    use bunsho_core::tokens::{Scope, TokenError, create_token, list_tokens, revoke_token};

    Migrator::with_migrations(
        MIGRATOR
            .iter()
            .filter(|m| m.version <= 3)
            .cloned()
            .collect(),
    )
    .run(&pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH owner AS (
            INSERT INTO admin_users (username, password_hash) VALUES ('seba', 'unused') RETURNING id
         )
         INSERT INTO api_tokens (operator_id, name, token_hash, scopes, revoked_at)
         SELECT id, 'active', 'a'::bytea, ARRAY['read'], NULL FROM owner
         UNION ALL SELECT id, 'revoked', 'b'::bytea, ARRAY['read'], now() FROM owner",
    )
    .execute(&pool)
    .await
    .unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    assert!(matches!(
        create_token(&pool, "active", &[Scope::Read], None).await,
        Err(TokenError::DuplicateName)
    ));
    create_token(&pool, "revoked", &[Scope::Read], None)
        .await
        .unwrap();
    revoke_token(&pool, "revoked").await.unwrap();
    create_token(&pool, "revoked", &[Scope::Write], None)
        .await
        .unwrap();
    let tokens = list_tokens(&pool).await.unwrap();
    assert_eq!(tokens.len(), 4);
    assert_eq!(tokens.iter().filter(|t| t.revoked_at.is_some()).count(), 2);
}
