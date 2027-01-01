use bunsho_core::operator;
use bunsho_core::tokens::{
    Scope, TokenError, create_token, create_token_for, list_tokens, list_tokens_for, revoke_token,
    revoke_token_for, verify_token,
};
use makami::token::{hash_token, is_valid_token, new_token};
use sqlx::{PgPool, types::Uuid};

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn token_management_requires_an_operator_and_valid_options(pool: PgPool) {
    assert!(matches!(
        create_token(&pool, "name", &[Scope::Read], None).await,
        Err(TokenError::NoOperator)
    ));
    assert!(matches!(
        list_tokens(&pool).await,
        Err(TokenError::NoOperator)
    ));
    assert!(matches!(
        revoke_token(&pool, "name").await,
        Err(TokenError::NoOperator)
    ));
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    assert!(matches!(
        create_token(&pool, "  ", &[Scope::Read], None).await,
        Err(TokenError::BlankName)
    ));
    assert!(matches!(
        create_token(&pool, "name", &[], None).await,
        Err(TokenError::InvalidScopes)
    ));
    for scope in ["", "READ", "admin", "delete"] {
        assert!(matches!(
            scope.parse::<Scope>(),
            Err(TokenError::InvalidScopes)
        ));
    }
    for days in [-1, 0, 3651, 100_000_000, i32::MAX] {
        assert!(matches!(
            create_token(&pool, "name", &[Scope::Write], Some(days)).await,
            Err(TokenError::InvalidExpiry)
        ));
    }
    assert!(list_tokens(&pool).await.unwrap().is_empty());
    create_token(&pool, "decade", &[Scope::Read], Some(3650))
        .await
        .unwrap();
    assert_eq!(list_tokens(&pool).await.unwrap().len(), 1);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn secrets_scopes_expiration_and_revocation(pool: PgPool) {
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    let write = create_token(&pool, "writer", &[Scope::Write], None)
        .await
        .unwrap();
    let suffix = write.strip_prefix("bnsh_").unwrap();
    assert!(is_valid_token(suffix));
    assert!(matches!(
        create_token(&pool, "writer", &[Scope::Read], None).await,
        Err(TokenError::DuplicateName)
    ));
    let stored: Vec<u8> = sqlx::query_scalar("SELECT token_hash FROM api_tokens")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(stored == hash_token(&write));
    for invalid in [suffix, "", "bnsh_123", &format!("bnsh_{}", new_token())] {
        assert!(verify_token(&pool, invalid).await.unwrap().is_none());
    }
    let writer = verify_token(&pool, &write).await.unwrap().unwrap();
    assert!(writer.allows(Scope::Write));
    assert!(!writer.allows(Scope::Read));
    let read = create_token(&pool, "reader", &[Scope::Read], Some(2))
        .await
        .unwrap();
    let reader = verify_token(&pool, &read).await.unwrap().unwrap();
    assert!(reader.allows(Scope::Read));
    assert!(!reader.allows(Scope::Write));
    let tokens = list_tokens(&pool).await.unwrap();
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].id, writer.id);
    assert!(tokens[0].expires_at.is_none());
    assert_eq!(
        (tokens[1].expires_at.unwrap() - tokens[1].created_at).num_hours(),
        48
    );
    assert!(!format!("{tokens:?}").contains("bnsh_"));
    sqlx::query("UPDATE api_tokens SET expires_at = now() WHERE name = 'reader'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(verify_token(&pool, &read).await.unwrap().is_none());
    assert!(matches!(
        create_token(&pool, "reader", &[Scope::Read], None).await,
        Err(TokenError::DuplicateName)
    ));
    revoke_token(&pool, "writer").await.unwrap();
    assert!(verify_token(&pool, &write).await.unwrap().is_none());
    assert!(matches!(
        revoke_token(&pool, "writer").await,
        Err(TokenError::NotFound)
    ));
    revoke_token(&pool, &reader.id.to_string()).await.unwrap();
    let replacement = create_token(&pool, "reader", &[Scope::Read], None)
        .await
        .unwrap();
    assert!(verify_token(&pool, &replacement).await.unwrap().is_some());
    revoke_token(&pool, "reader").await.unwrap();
    assert!(
        list_tokens(&pool)
            .await
            .unwrap()
            .iter()
            .all(|t| t.revoked_at.is_some())
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn verification_writes_only_when_last_use_is_missing_or_stale(pool: PgPool) {
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    let token = create_token(&pool, "agent", &[Scope::Read, Scope::Write], None)
        .await
        .unwrap();
    assert!(list_tokens(&pool).await.unwrap()[0].last_used_at.is_none());
    verify_token(&pool, &token).await.unwrap().unwrap();
    assert!(list_tokens(&pool).await.unwrap()[0].last_used_at.is_some());
    for minutes in [4, 6] {
        let before: String = sqlx::query_scalar(
            "UPDATE api_tokens SET last_used_at = now() - make_interval(mins => $1) RETURNING xmin::text",
        ).bind(minutes).fetch_one(&pool).await.unwrap();
        verify_token(&pool, &token).await.unwrap().unwrap();
        let after: String = sqlx::query_scalar("SELECT xmin::text FROM api_tokens")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(before == after, minutes < 5);
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn disabled_operators_cannot_use_or_touch_tokens(pool: PgPool) {
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    let raw = create_token(&pool, "agent", &[Scope::Read], None)
        .await
        .unwrap();
    sqlx::query("UPDATE admin_users SET disabled_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    assert!(verify_token(&pool, &raw).await.unwrap().is_none());
    assert!(list_tokens(&pool).await.unwrap()[0].last_used_at.is_none());
    sqlx::query("UPDATE admin_users SET disabled_at = NULL")
        .execute(&pool)
        .await
        .unwrap();
    assert!(verify_token(&pool, &raw).await.unwrap().is_some());
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn names_and_revocations_belong_to_one_operator(pool: PgPool) {
    sqlx::query("DROP INDEX admin_users_one_operator_idx")
        .execute(&pool)
        .await
        .unwrap();
    let owners: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO admin_users (username, password_hash) VALUES ('first', 'unused'), ('second', 'unused') RETURNING id"
    ).fetch_all(&pool).await.unwrap();
    let first = create_token_for(&pool, owners[0], "same", &[Scope::Read], None)
        .await
        .unwrap();
    let second = create_token_for(&pool, owners[1], "same", &[Scope::Write], None)
        .await
        .unwrap();
    assert_eq!(format!("{:?}", first.secret), "[REDACTED]");
    assert!(!format!("{first:?}").contains(first.secret.expose()));
    let listed = list_tokens_for(&pool, owners[0]).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, first.info.id);
    assert!(matches!(
        revoke_token_for(&pool, owners[0], &second.info.id.to_string()).await,
        Err(TokenError::NotFound)
    ));
    revoke_token_for(&pool, owners[0], "same").await.unwrap();
    assert!(
        verify_token(&pool, first.secret.expose())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        verify_token(&pool, second.secret.expose())
            .await
            .unwrap()
            .is_some()
    );
}
