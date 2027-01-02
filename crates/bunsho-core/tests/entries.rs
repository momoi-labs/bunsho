mod common;

use bunsho_core::entries::*;
use bunsho_core::operator;
use common::{fields, topic};
use sqlx::PgPool;

#[test]
fn slug_is_one_or_more_lowercase_alphanumeric_components() {
    validate_slug(&"a".repeat(128)).unwrap();
    assert!(matches!(
        validate_slug(&"a".repeat(129)),
        Err(EntryError::InvalidSlug)
    ));
    for slug in ["a", "1984", "one-2-three", "a0b"] {
        validate_slug(slug).unwrap();
    }
    for slug in [
        "", " ", "a b", "a\n", "/", "a/b", "../x", "a..b", "a\\b", "%2F", "%2f", "A", "-a", "a-",
        "a--b", "a_b", "café", "new",
    ] {
        assert!(
            matches!(validate_slug(slug), Err(EntryError::InvalidSlug)),
            "{slug:?}"
        );
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn tag_limits_count_characters_and_preserve_the_previous_revision(pool: PgPool) {
    let mut input = fields("Orbit");
    input.tags = vec!["é".repeat(64); 50];
    let first = topic(&pool, "orbit", &input).await;
    for tags in [vec!["é".repeat(65)], vec!["moon".into(); 51]] {
        input.tags = tags;
        let result = upsert_entry(
            &pool,
            "orbit",
            EntryType::Topic,
            &input,
            Actor::Token {
                owner: "seba",
                name: "writer",
            },
            "",
        )
        .await;
        assert!(matches!(result, Err(EntryError::InvalidTags)));
    }
    assert_eq!(get_entry(&pool, "orbit").await.unwrap(), first);
    assert_eq!(list_revisions(&pool, "orbit").await.unwrap().len(), 1);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn replace_restore_and_archive_preserve_history(pool: PgPool) {
    operator::init(&pool, "seba", "correct horse battery")
        .await
        .unwrap();
    let operator = Actor::User("seba");
    let original = Fields {
        summary: "summary".into(),
        content: "content".into(),
        rationale: "rationale".into(),
        status: Status::Superseded,
        tags: vec!["tag".into()],
        source_thread: Some("thread".into()),
        skill_ref: Some("skill".into()),
        ..fields("first")
    };
    let first = upsert_entry(
        &pool,
        "one",
        EntryType::Topic,
        &original,
        operator,
        "created",
    )
    .await
    .unwrap();
    assert!(first.created_by.is_some());
    assert_eq!(first.revision_no, 1);
    assert_eq!(topic(&pool, "one", &original).await, first);
    let conflict = upsert_entry(&pool, "one", EntryType::Decision, &original, operator, "").await;
    assert!(matches!(conflict, Err(EntryError::TypeConflict)));
    let invalid_type = upsert_entry(&pool, "one", EntryType::Idea, &original, operator, "").await;
    assert!(matches!(invalid_type, Err(EntryError::TypeConflict)));
    let invalid_status =
        upsert_entry(&pool, "another", EntryType::Idea, &original, operator, "").await;
    assert!(matches!(invalid_status, Err(EntryError::InvalidIdeaStatus)));
    let second = topic(&pool, "one", &fields("replacement")).await;
    assert_eq!(second.fields, fields("replacement"));
    assert_eq!(second.revision_no, 2);
    assert_eq!(second.created_by, first.created_by);
    let history = list_revisions(&pool, "one").await.unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].actor_label, "token:seba/writer");
    assert_eq!(history[1].actor_label, "user:seba");
    assert_eq!(history[1].change_note, "created");
    assert_eq!(get_revision(&pool, "one", 2).await.unwrap(), history[0]);
    assert!(matches!(
        restore_revision(&pool, "one", 3, operator, "").await,
        Err(EntryError::RevisionNotFound)
    ));
    let restored = restore_revision(&pool, "one", 1, operator, "restore")
        .await
        .unwrap();
    assert_eq!(restored, get_entry(&pool, "one").await.unwrap());
    assert_eq!(restored.fields, original);
    assert_eq!(restored.revision_no, 3);
    let again = restore_revision(&pool, "one", 3, operator, "again")
        .await
        .unwrap();
    assert_eq!(again.revision_no, 4);
    let revisions = list_revisions(&pool, "one").await.unwrap();
    assert_eq!(revisions[1].fields, original);
    assert_eq!(revisions[1].change_note, "restore");
    assert_eq!(revisions[2..], history);
    archive_entry(&pool, "one").await.unwrap();
    assert!(get_entry(&pool, "one").await.unwrap().archived_at.is_some());
    assert!(
        list_entries(&pool, &Filters::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        upsert_entry(&pool, "one", EntryType::Topic, &original, operator, "").await,
        Err(EntryError::ArchivedConflict)
    ));
    assert!(matches!(
        restore_revision(&pool, "one", 2, operator, "").await,
        Err(EntryError::ArchivedConflict)
    ));
    assert_eq!(unarchive_entry(&pool, "one").await.unwrap(), again);
    assert_eq!(unarchive_entry(&pool, "one").await.unwrap(), again);
    assert!(matches!(
        unarchive_entry(&pool, "new").await,
        Err(EntryError::InvalidSlug)
    ));
    assert!(matches!(
        unarchive_entry(&pool, "missing").await,
        Err(EntryError::NotFound)
    ));
    assert_eq!(list_revisions(&pool, "one").await.unwrap(), revisions);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn first_writers_and_restores_serialize_on_one_slug(pool: PgPool) {
    const N: i64 = 12;
    let mut writers = tokio::task::JoinSet::new();
    for i in 1..=N {
        let pool = pool.clone();
        writers.spawn(async move { topic(&pool, "race", &fields(&format!("writer {i}"))).await });
    }
    let mut numbers = Vec::new();
    while let Some(writer) = writers.join_next().await {
        let entry = writer.unwrap();
        assert!(entry.created_by.is_none());
        numbers.push(entry.revision_no);
    }
    numbers.sort();
    assert_eq!(numbers, (1..=N).collect::<Vec<_>>());
    let history = list_revisions(&pool, "race").await.unwrap();
    assert_eq!(
        history.iter().map(|r| r.revision_no).collect::<Vec<_>>(),
        (1..=N).rev().collect::<Vec<_>>()
    );
    let replacement = fields("another");
    let (restored, updated) = tokio::join!(
        restore_revision(
            &pool,
            "race",
            1,
            Actor::Token {
                owner: "seba",
                name: "other"
            },
            "restore"
        ),
        topic(&pool, "race", &replacement)
    );
    let restored = restored.unwrap();
    assert_eq!(restored.fields, history.last().unwrap().fields);
    let mut pair = [restored.revision_no, updated.revision_no];
    pair.sort();
    assert_eq!(pair, [N + 1, N + 2]);
    assert_eq!(list_revisions(&pool, "race").await.unwrap()[2..], history);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn links_are_directed_and_typed(pool: PgPool) {
    let kind = LinkKind::Supersedes;
    topic(&pool, "a", &fields("one")).await;
    topic(&pool, "b", &fields("two")).await;
    assert!(matches!(
        add_link(&pool, "a", "a", kind).await,
        Err(EntryError::SelfLink)
    ));
    assert!(matches!(
        add_link(&pool, "a", "missing", kind).await,
        Err(EntryError::NotFound)
    ));
    add_link(&pool, "a", "b", kind).await.unwrap();
    assert!(matches!(
        add_link(&pool, "a", "b", kind).await,
        Err(EntryError::LinkExists)
    ));
    add_link(&pool, "a", "b", LinkKind::RelatesTo)
        .await
        .unwrap();
    remove_link(&pool, "a", "b", LinkKind::RelatesTo)
        .await
        .unwrap();
    assert!(matches!(
        remove_link(&pool, "b", "a", kind).await,
        Err(EntryError::LinkNotFound)
    ));
    assert_eq!(
        list_links(&pool, "b").await.unwrap(),
        vec![Link {
            from_slug: "a".into(),
            to_slug: "b".into(),
            kind
        }]
    );
    remove_link(&pool, "a", "b", kind).await.unwrap();
    assert!(list_links(&pool, "a").await.unwrap().is_empty());
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn nul_bytes_never_reach_entry_or_revision_bindings(pool: PgPool) {
    let original = fields("Original");
    let entry = topic(&pool, "orbit", &original).await;
    let actor = Actor::Token {
        owner: "seba",
        name: "writer",
    };
    for bad in [
        fields("a\0b"),
        Fields {
            content: "\0".into(),
            ..original.clone()
        },
        Fields {
            summary: "\0".into(),
            ..original.clone()
        },
        Fields {
            rationale: "\0".into(),
            ..original.clone()
        },
        Fields {
            tags: vec!["tag".into(), "\0".into()],
            ..original.clone()
        },
        Fields {
            source_thread: Some("\0".into()),
            ..original.clone()
        },
        Fields {
            skill_ref: Some("\0".into()),
            ..original.clone()
        },
    ] {
        let result = upsert_entry(&pool, "orbit", EntryType::Topic, &bad, actor, "").await;
        assert!(matches!(result, Err(EntryError::InvalidText)));
    }
    for (actor, note) in [
        (actor, "a\0b"),
        (Actor::User("a\0b"), ""),
        (
            Actor::Token {
                owner: "seba",
                name: "a\0b",
            },
            "",
        ),
    ] {
        let result = upsert_entry(&pool, "another", EntryType::Topic, &original, actor, note).await;
        assert!(matches!(result, Err(EntryError::InvalidText)));
        let result = restore_revision(&pool, "orbit", 1, actor, note).await;
        assert!(matches!(result, Err(EntryError::InvalidText)));
    }
    assert_eq!(get_entry(&pool, "orbit").await.unwrap(), entry);
    assert_eq!(list_revisions(&pool, "orbit").await.unwrap().len(), 1);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn browser_newlines_do_not_create_extra_revisions(pool: PgPool) {
    let input = |text: &str| Fields {
        summary: text.into(),
        content: text.into(),
        rationale: text.into(),
        tags: vec![text.into()],
        source_thread: Some(text.into()),
        skill_ref: Some(text.into()),
        ..fields(text)
    };
    let browser = input("a\r\nb\rc");
    let lf = input("a\nb\nc");
    let actor = Actor::User("seba");
    let first = upsert_entry(
        &pool,
        "lines",
        EntryType::Topic,
        &browser,
        actor,
        "a\r\nb\rc",
    )
    .await
    .unwrap();
    assert_eq!(first.fields, lf);
    assert_eq!(topic(&pool, "lines", &lf).await, first);
    assert_eq!(topic(&pool, "lines", &browser).await, first);
    let history = list_revisions(&pool, "lines").await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].change_note, "a\nb\nc");
    assert_eq!(history[0].fields, lf);
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn create_refuses_an_existing_slug_without_touching_it(pool: PgPool) {
    let actor = Actor::User("seba");
    let first = create_entry(
        &pool,
        "once",
        EntryType::Topic,
        &fields("First"),
        actor,
        "new",
    )
    .await
    .unwrap();
    assert_eq!(first.revision_no, 1);
    for entry_type in [EntryType::Topic, EntryType::Decision] {
        assert!(matches!(
            create_entry(&pool, "once", entry_type, &fields("Second"), actor, "again").await,
            Err(EntryError::SlugExists)
        ));
    }
    assert_eq!(
        get_entry(&pool, "once").await.unwrap().fields.title,
        "First"
    );
    assert_eq!(list_revisions(&pool, "once").await.unwrap().len(), 1);
}
