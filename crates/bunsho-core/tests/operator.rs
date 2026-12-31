use bunsho_core::operator::{self, InitError};
use sqlx::PgPool;

#[test]
fn auth_migration_is_makamis_schema_verbatim() {
    let copy = include_str!("../../../migrations/0001_makami_auth.sql");
    assert_eq!(copy, makami::postgres::SCHEMA_SQL);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn operator_is_created_once(pool: PgPool) {
    let invalid = operator::check_can_init(&pool, "bad name!").await;
    assert!(matches!(invalid, Err(InitError::Store(_))));

    let weak = operator::init(&pool, "seba", "too-short").await;
    assert!(matches!(weak, Err(InitError::Store(_))));

    let normalized = operator::check_can_init(&pool, " Seba ").await;
    assert_eq!(normalized.unwrap(), "seba");

    let created = operator::init(&pool, " Seba ", "correct horse battery").await;
    assert_eq!(created.unwrap(), "seba");

    let precheck = operator::check_can_init(&pool, "other").await;
    assert!(matches!(precheck, Err(InitError::AlreadyInitialized(name)) if name == "seba"));

    let again = operator::init(&pool, "other", "correct horse battery").await;
    assert!(matches!(again, Err(InitError::AlreadyInitialized(name)) if name == "seba"));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn concurrent_operator_init_creates_only_one(pool: PgPool) {
    let (first, second) = tokio::join!(
        operator::init(&pool, "alice", "correct horse battery"),
        operator::init(&pool, "bob", "correct horse battery"),
    );

    let (winner, loser) = match (first, second) {
        (Ok(name), Err(err)) | (Err(err), Ok(name)) => (name, err),
        other => panic!("expected one Ok and one AlreadyInitialized, got {other:?}"),
    };
    assert!(matches!(loser, InitError::AlreadyInitialized(existing) if existing == winner));

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn core_schema_enforces_domain_invariants(pool: PgPool) {
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    let operator_id: String = sqlx::query_scalar("SELECT id::text FROM admin_users LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();

    // Explicit status required and ideas cannot use non-idea statuses.
    let missing_status = sqlx::query(
        "INSERT INTO entries (slug, entry_type, title, content) \
         VALUES ('no-status', 'topic', 'Title', 'Body')",
    )
    .execute(&pool)
    .await;
    assert!(missing_status.is_err());

    let invalid_idea = sqlx::query(
        "INSERT INTO entries (slug, entry_type, status, title, content) \
         VALUES ('bad-idea', 'idea', 'active', 'Idea', 'Body')",
    )
    .execute(&pool)
    .await;
    assert!(invalid_idea.is_err());

    // Blank/uppercase slugs, blank titles, and non-positive revision numbers are rejected.
    for bad_slug in ["", "   ", "Upper", "has space"] {
        let res = sqlx::query(
            "INSERT INTO entries (slug, entry_type, status, title, content) \
             VALUES ($1, 'topic', 'active', 'Title', 'Body')",
        )
        .bind(bad_slug)
        .execute(&pool)
        .await;
        assert!(res.is_err(), "slug `{bad_slug}` should be rejected");
    }

    for bad_title in ["", "   ", "\t\n"] {
        let res = sqlx::query(
            "INSERT INTO entries (slug, entry_type, status, title, content) \
             VALUES ('blank-title', 'topic', 'active', $1, 'Body')",
        )
        .bind(bad_title)
        .execute(&pool)
        .await;
        assert!(res.is_err(), "title `{bad_title:?}` should be rejected");
    }

    let zero_revision = sqlx::query(
        "INSERT INTO entries (slug, entry_type, status, title, content, revision_no) \
         VALUES ('zero-rev', 'topic', 'active', 'Title', 'Body', 0)",
    )
    .execute(&pool)
    .await;
    assert!(zero_revision.is_err());

    // Valid idea and revision (including skill_ref), duplicate revision and self-link rejected.
    let entry_id: String = sqlx::query_scalar(
        "INSERT INTO entries (slug, entry_type, status, title, content, skill_ref) \
         VALUES ('good-idea', 'idea', 'spark', 'Good Idea', 'Body', 'skills/notes') \
         RETURNING id::text",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO entry_revisions \
         (entry_id, revision_no, title, summary, content, rationale, status, tags, actor_label, skill_ref) \
         VALUES ($1::uuid, 1, 'Good Idea', '', 'Body', '', 'spark', '{}', 'operator:seba', 'skills/notes')",
    )
    .bind(&entry_id)
    .execute(&pool)
    .await
    .unwrap();

    let dup_revision = sqlx::query(
        "INSERT INTO entry_revisions \
         (entry_id, revision_no, title, summary, content, rationale, status, tags, actor_label) \
         VALUES ($1::uuid, 1, 'Good Idea', '', 'Body', '', 'spark', '{}', 'operator:seba')",
    )
    .bind(&entry_id)
    .execute(&pool)
    .await;
    assert!(dup_revision.is_err());

    let bad_rev_no = sqlx::query(
        "INSERT INTO entry_revisions \
         (entry_id, revision_no, title, summary, content, rationale, status, tags, actor_label) \
         VALUES ($1::uuid, 0, 'Good Idea', '', 'Body', '', 'spark', '{}', 'operator:seba')",
    )
    .bind(&entry_id)
    .execute(&pool)
    .await;
    assert!(bad_rev_no.is_err());

    let self_link = sqlx::query(
        "INSERT INTO entry_links (from_entry_id, to_entry_id) VALUES ($1::uuid, $1::uuid)",
    )
    .bind(&entry_id)
    .execute(&pool)
    .await;
    assert!(self_link.is_err());

    // API tokens require explicit valid scopes and unique non-empty names per operator.
    let missing_scopes = sqlx::query(
        "INSERT INTO api_tokens (operator_id, name, token_hash) \
         VALUES ($1::uuid, 't1', $2)",
    )
    .bind(&operator_id)
    .bind(&b"hash-missing"[..])
    .execute(&pool)
    .await;
    assert!(missing_scopes.is_err());

    for bad_name in ["", "   ", "\t\n"] {
        let res = sqlx::query(
            "INSERT INTO api_tokens (operator_id, name, token_hash, scopes) \
             VALUES ($1::uuid, $2, $3, ARRAY['read'])",
        )
        .bind(&operator_id)
        .bind(bad_name)
        .bind(&b"hash-bad-name"[..])
        .execute(&pool)
        .await;
        assert!(res.is_err(), "token name `{bad_name:?}` should be rejected");
    }

    for bad_scopes in [vec![], vec!["admin"], vec!["read", "delete"]] {
        let res = sqlx::query(
            "INSERT INTO api_tokens (operator_id, name, token_hash, scopes) \
             VALUES ($1::uuid, 'bad-scope', $2, $3)",
        )
        .bind(&operator_id)
        .bind(&b"hash-bad-scope"[..])
        .bind(&bad_scopes)
        .execute(&pool)
        .await;
        assert!(res.is_err(), "scopes {bad_scopes:?} should be rejected");
    }

    for query in [
        "INSERT INTO api_tokens (operator_id, name, token_hash, scopes) \
         VALUES ($1::uuid, 'malformed-scope', $2, ARRAY[ARRAY['read']])",
        "INSERT INTO api_tokens (operator_id, name, token_hash, scopes) \
         VALUES ($1::uuid, 'malformed-scope', $2, '[0:0]={read}'::text[])",
        "INSERT INTO api_tokens (operator_id, name, token_hash, scopes) \
         VALUES ($1::uuid, 'malformed-scope', $2, ARRAY['read', NULL]::text[])",
    ] {
        let res = sqlx::query(query)
            .bind(&operator_id)
            .bind(&b"hash-malformed-scope"[..])
            .execute(&pool)
            .await;
        assert!(res.is_err(), "query `{query}` should be rejected");
    }

    sqlx::query(
        "INSERT INTO api_tokens (operator_id, name, token_hash, scopes) \
         VALUES ($1::uuid, 't3-code-mac', $2, ARRAY['read'])",
    )
    .bind(&operator_id)
    .bind(&b"hash-valid-1"[..])
    .execute(&pool)
    .await
    .unwrap();

    let dup_name = sqlx::query(
        "INSERT INTO api_tokens (operator_id, name, token_hash, scopes) \
         VALUES ($1::uuid, 't3-code-mac', $2, ARRAY['read'])",
    )
    .bind(&operator_id)
    .bind(&b"hash-valid-2"[..])
    .execute(&pool)
    .await;
    assert!(dup_name.is_err());
}
