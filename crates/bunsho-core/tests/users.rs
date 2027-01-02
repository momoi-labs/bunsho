use bunsho_core::tokens::{Scope, TokenError, create_token_for, verify_token};
use bunsho_core::users::*;
use makami::password::PasswordPool;
use makami::token::{hash_token, new_token};
use sqlx::{PgPool, types::Uuid};

async fn admin(pool: &PgPool, name: &str) -> (Uuid, [u8; 32]) {
    let id = sqlx::query_scalar(
        "INSERT INTO admin_users (username, password_hash, role) VALUES ($1, 'unused', 'admin')
         ON CONFLICT (username) DO UPDATE SET role = 'admin', disabled_at = NULL RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    let hash = hash_token(&new_token());
    sqlx::query(
        "INSERT INTO admin_sessions (admin_user_id, token_hash, expires_at)
         VALUES ($1, $2, now() + interval '1 hour')",
    )
    .bind(id)
    .bind(hash.as_slice())
    .execute(pool)
    .await
    .unwrap();
    (id, hash)
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn onboarding_and_reset_use_redacted_one_time_passwords(pool: PgPool) {
    let (actor, session) = admin(&pool, "seba").await;
    let passwords = PasswordPool::new(1);
    let created = create_user(&pool, &passwords, actor, &session, " Deia ", Role::Member)
        .await
        .unwrap();
    let target = created.user.id;
    assert_eq!(created.user.username, "deia");
    assert_eq!(created.user.role, Role::Member);
    assert!(created.user.password_temporary);
    assert!(!format!("{created:?}").contains(created.temporary_password.expose()));
    assert!(matches!(
        create_user(&pool, &passwords, actor, &session, "DEIA", Role::Admin).await,
        Err(UserError::DuplicateUsername)
    ));
    assert!(matches!(
        create_token_for(&pool, target, "agent", &[Scope::Read], None).await,
        Err(TokenError::UnavailableOwner)
    ));
    let reset = reset_user_password(&pool, &passwords, actor, &session, target)
        .await
        .unwrap();
    assert_eq!(format!("{reset:?}"), "[REDACTED]");
    assert!(reset.expose() != created.temporary_password.expose());
    let stored = sqlx::query_scalar("SELECT password_hash FROM admin_users WHERE id = $1")
        .bind(target)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        passwords
            .verify(reset.expose().to_owned(), Some(stored))
            .await
            .unwrap()
    );
    disable_user(&pool, actor, &session, target).await.unwrap();
    assert!(matches!(
        reset_user_password(&pool, &passwords, actor, &session, target).await,
        Err(UserError::Disabled)
    ));
    enable_user(&pool, actor, &session, target).await.unwrap();
    let user = get_user(&pool, target).await.unwrap().user;
    assert!(user.password_temporary && user.disabled_at.is_none());
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn user_counts_and_filters_exclude_expired_sessions_and_tokens(pool: PgPool) {
    let (actor, session) = admin(&pool, "seba").await;
    let (target, _) = admin(&pool, "deia").await;
    let token = create_token_for(&pool, target, "one", &[Scope::Read], None)
        .await
        .unwrap();
    create_token_for(&pool, target, "two", &[Scope::Read], None)
        .await
        .unwrap();
    sqlx::query("UPDATE api_tokens SET expires_at = now() WHERE name = 'two'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO admin_sessions (admin_user_id, token_hash, expires_at) VALUES ($1, 'expired', now())")
        .bind(target).execute(&pool).await.unwrap();
    let detail = get_user(&pool, target).await.unwrap();
    assert_eq!(detail.active_sessions, 1);
    assert_eq!(detail.total_tokens, 2);
    assert_eq!(detail.user.active_tokens, 1);
    let mut filter = UserFilter {
        limit: Some(1),
        ..Default::default()
    };
    let page = list_users(&pool, &filter).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.users.len(), 1);
    assert_eq!(page.users[0].id, target);
    assert_eq!(page.users[0].active_tokens, 1);
    filter.offset = Some(2);
    let page = list_users(&pool, &filter).await.unwrap();
    assert_eq!(page.total, 2);
    assert!(page.users.is_empty());
    set_user_role(&pool, actor, &session, target, Role::Member)
        .await
        .unwrap();
    let mut filter = UserFilter {
        q: Some(" EI "),
        role: Some(Role::Member),
        status: Some(UserStatus::Active),
        ..Default::default()
    };
    assert_eq!(list_users(&pool, &filter).await.unwrap().total, 1);
    disable_user(&pool, actor, &session, target).await.unwrap();
    assert_eq!(list_users(&pool, &filter).await.unwrap().total, 0);
    filter.status = Some(UserStatus::Disabled);
    assert_eq!(
        list_users(&pool, &filter).await.unwrap().users[0].id,
        target
    );
    let detail = get_user(&pool, target).await.unwrap();
    assert_eq!(detail.active_sessions, 0);
    assert_eq!(detail.user.active_tokens, 0);
    assert_eq!(detail.total_tokens, 2);
    enable_user(&pool, actor, &session, target).await.unwrap();
    assert!(
        verify_token(&pool, token.secret.expose())
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn self_changes_and_stale_admin_actions_are_refused(pool: PgPool) {
    let (actor, session) = admin(&pool, "first").await;
    let passwords = PasswordPool::new(1);
    assert!(matches!(
        disable_user(&pool, actor, &session, actor).await,
        Err(UserError::SelfChange)
    ));
    assert!(matches!(
        set_user_role(&pool, actor, &session, actor, Role::Member).await,
        Err(UserError::SelfChange)
    ));
    assert!(matches!(
        reset_user_password(&pool, &passwords, actor, &session, actor).await,
        Err(UserError::SelfChange)
    ));
    let (other, second) = admin(&pool, "second").await;
    assert!(matches!(
        disable_user(&pool, actor, &second, other).await,
        Err(UserError::Forbidden)
    ));
    set_user_role(&pool, actor, &session, other, Role::Member)
        .await
        .unwrap();
    assert!(matches!(
        disable_user(&pool, other, &second, actor).await,
        Err(UserError::Forbidden)
    ));
    assert!(matches!(
        set_user_role(&pool, other, &second, actor, Role::Member).await,
        Err(UserError::Forbidden)
    ));
    set_user_role(&pool, actor, &session, other, Role::Admin)
        .await
        .unwrap();
    sqlx::query("UPDATE admin_sessions SET expires_at = now() WHERE admin_user_id = $1")
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        enable_user(&pool, other, &second, actor).await,
        Err(UserError::Forbidden)
    ));
    let user = get_user(&pool, actor).await.unwrap().user;
    assert_eq!(user.role, Role::Admin);
    assert!(user.disabled_at.is_none());
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn mutual_admin_changes_leave_exactly_one_active_admin(pool: PgPool) {
    for disable in [true, false] {
        for _ in 0..5 {
            let (a, first) = admin(&pool, "first").await;
            let (b, second) = admin(&pool, "second").await;
            let (left, right) = if disable {
                tokio::join!(
                    disable_user(&pool, a, &first, b),
                    disable_user(&pool, b, &second, a)
                )
            } else {
                tokio::join!(
                    set_user_role(&pool, a, &first, b, Role::Member),
                    set_user_role(&pool, b, &second, a, Role::Member)
                )
            };
            assert!(matches!(
                (left, right),
                (Ok(()), Err(UserError::Forbidden)) | (Err(UserError::Forbidden), Ok(()))
            ));
            let active: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM admin_users WHERE role = 'admin' AND disabled_at IS NULL",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(active, 1);
        }
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn disabling_serializes_with_token_issuance(pool: PgPool) {
    let (actor, session) = admin(&pool, "first").await;
    for _ in 0..5 {
        let (target, _) = admin(&pool, "second").await;
        let (issue, disable) = tokio::join!(
            create_token_for(&pool, target, "agent", &[Scope::Read], None),
            disable_user(&pool, actor, &session, target)
        );
        disable.unwrap();
        assert!(matches!(issue, Ok(_) | Err(TokenError::UnavailableOwner)));
        assert_eq!(get_user(&pool, target).await.unwrap().user.active_tokens, 0);
        assert!(matches!(
            create_token_for(&pool, target, "new", &[Scope::Read], None).await,
            Err(TokenError::UnavailableOwner)
        ));
    }
}
