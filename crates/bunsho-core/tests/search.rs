mod common;

use bunsho_core::entries::{
    EntryError, EntryType, Fields, Filters, Status, archive_entry, count_entries, list_entries,
};
use bunsho_core::search::{count_hits, search};
use common::{fields, topic};
use sqlx::PgPool;

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn weighted_text_fuzzy_title_and_exact_tag(pool: PgPool) {
    let filters = Filters::default();
    topic(&pool, "title", &fields("Telescope")).await;
    topic(
        &pool,
        "summary",
        &Fields {
            summary: "Telescope".into(),
            ..fields("Example")
        },
    )
    .await;
    topic(
        &pool,
        "rationale",
        &Fields {
            rationale: "Telescope".into(),
            ..fields("Example")
        },
    )
    .await;
    topic(
        &pool,
        "content",
        &Fields {
            content: "A telescope can see the moon".into(),
            ..fields("Example")
        },
    )
    .await;
    let hits = search(&pool, "telescope", &filters).await.unwrap();
    assert_eq!(hits.len(), 4);
    assert_eq!(hits[0].slug, "title");
    assert_eq!(hits[3].slug, "content");
    let summary = hits.iter().find(|hit| hit.slug == "summary").unwrap();
    assert_eq!(summary.summary, "Telescope");
    assert!(hits[0].rank > hits[1].rank);
    assert_eq!(hits[1].rank, hits[2].rank);
    assert!(hits[2].rank > hits[3].rank);
    assert!(hits[3].snippet.contains("telescope"));
    assert!(
        hits[3]
            .snippet_segments
            .iter()
            .any(|s| s.highlighted && s.text == "telescope")
    );
    let fuzzy = search(&pool, "teleskope", &filters).await.unwrap();
    assert_eq!(fuzzy.len(), 1);
    assert_eq!(fuzzy[0].slug, "title");
    topic(
        &pool,
        "tag",
        &Fields {
            tags: vec!["telescope".into()],
            ..fields("Example")
        },
    )
    .await;
    topic(
        &pool,
        "near-tag",
        &Fields {
            tags: vec!["telescopes".into()],
            ..fields("Example")
        },
    )
    .await;
    let hits = search(&pool, " telescope ", &filters).await.unwrap();
    assert_eq!(hits.len(), 5);
    assert_eq!(hits[0].slug, "tag");
    assert!(hits[0].rank > hits[1].rank);
    for query in ["", " \n ", "'!\\()---", "...", "!!!"] {
        assert!(search(&pool, query, &filters).await.unwrap().is_empty());
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn ties_use_timestamp_then_id_with_filters_before_limit(pool: PgPool) {
    let tagged = Fields {
        tags: vec!["red".into()],
        ..fields("Orbit")
    };
    let first = topic(&pool, "first", &tagged).await;
    let second = topic(&pool, "second", &tagged).await;
    topic(&pool, "archived", &tagged).await;
    archive_entry(&pool, "archived").await.unwrap();
    topic(&pool, "newer", &fields("Orbit")).await;
    sqlx::query("UPDATE entries SET updated_at = now() - interval '1 day' WHERE slug <> 'newer'")
        .execute(&pool)
        .await
        .unwrap();
    let hits = search(&pool, "orbit", &Filters::default()).await.unwrap();
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].slug, "newer");
    assert_eq!(hits[1].id, first.id.max(second.id));
    assert_eq!(hits[2].id, first.id.min(second.id));
    let all = Filters {
        include_archived: true,
        ..Default::default()
    };
    assert_eq!(list_entries(&pool, &all).await.unwrap().len(), 4);
    let filters = Filters {
        entry_type: Some(EntryType::Topic),
        status: Some(Status::Active),
        tag: Some("red"),
        limit: Some(1),
        offset: None,
        include_archived: false,
    };
    let filtered = search(&pool, "orbit", &filters).await.unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, hits[1].id);
    let listed = list_entries(&pool, &filters).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, hits[1].id);
    let second_page = Filters {
        offset: Some(1),
        ..filters
    };
    assert_eq!(
        search(&pool, "orbit", &second_page).await.unwrap()[0].id,
        hits[2].id
    );
    assert_eq!(
        list_entries(&pool, &second_page).await.unwrap()[0].id,
        hits[2].id
    );
    for filters in [
        Filters {
            offset: Some(u32::MAX),
            ..Default::default()
        },
        Filters {
            entry_type: Some(EntryType::Idea),
            ..Default::default()
        },
        Filters {
            status: Some(Status::Killed),
            ..Default::default()
        },
        Filters {
            tag: Some("blue"),
            ..Default::default()
        },
        Filters {
            limit: Some(0),
            ..Default::default()
        },
    ] {
        assert!(search(&pool, "orbit", &filters).await.unwrap().is_empty());
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn query_and_filter_text_reject_nul_bytes(pool: PgPool) {
    let filters = Filters {
        tag: Some("a\0b"),
        ..Default::default()
    };
    assert!(matches!(
        list_entries(&pool, &filters).await,
        Err(EntryError::InvalidText)
    ));
    assert!(matches!(
        search(&pool, "moon", &filters).await,
        Err(EntryError::InvalidText)
    ));
    assert!(matches!(
        search(&pool, "a\0b", &Filters::default()).await,
        Err(EntryError::InvalidText)
    ));
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn snippets_are_plain_text_with_only_real_matches_highlighted(pool: PgPool) {
    topic(&pool, "unsafe", &fields("Original")).await;
    let input = Fields {
        content: format!(
            "Café <script>alert(1)</script> <b>fake</b> <img src=x onerror=alert(1)> \
             \u{e000}forged\u{e001} \u{0007}東京\n{}\tCafé fim",
            "distant ".repeat(100)
        ),
        ..fields("Example")
    };
    topic(&pool, "unsafe", &input).await;
    let hits = search(&pool, "café", &Filters::default()).await.unwrap();
    let hit = &hits[0];
    assert_eq!(hit.revision_no, 2);
    assert!(hit.snippet.contains("forged"));
    assert!(hit.snippet.contains("東京"));
    assert!(hit.snippet.contains(" ... "));
    assert!(!hit.snippet.contains(['<', '>', '\u{e000}', '\u{e001}']));
    assert!(!hit.snippet.contains(char::is_control));
    assert_eq!(
        hit.snippet_segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>(),
        hit.snippet
    );
    assert_eq!(
        hit.snippet_segments
            .iter()
            .filter(|s| s.highlighted)
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>(),
        ["Café", "Café"]
    );
    assert_eq!(
        bunsho_core::entries::get_entry(&pool, "unsafe")
            .await
            .unwrap()
            .fields,
        input
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn archived_hits_only_when_asked(pool: PgPool) {
    topic(&pool, "kept", &fields("Lantern kept")).await;
    topic(&pool, "gone", &fields("Lantern gone")).await;
    archive_entry(&pool, "gone").await.unwrap();
    let live = search(&pool, "lantern", &Filters::default()).await.unwrap();
    assert_eq!(
        live.iter().map(|h| h.slug.as_str()).collect::<Vec<_>>(),
        ["kept"]
    );
    let all = Filters {
        include_archived: true,
        ..Filters::default()
    };
    let mut hits = search(&pool, "lantern", &all).await.unwrap();
    hits.sort_by(|a, b| a.slug.cmp(&b.slug));
    assert_eq!(
        hits.iter()
            .map(|h| (h.slug.as_str(), h.archived_at.is_some()))
            .collect::<Vec<_>>(),
        [("gone", true), ("kept", false)]
    );
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn counts_ignore_the_page_and_follow_the_filters(pool: PgPool) {
    for slug in ["one", "two", "gone"] {
        topic(&pool, slug, &fields("Lantern")).await;
    }
    topic(&pool, "other", &fields("Compass")).await;
    archive_entry(&pool, "gone").await.unwrap();
    let page = Filters {
        limit: Some(1),
        ..Filters::default()
    };
    assert_eq!(count_entries(&pool, &page).await.unwrap(), 3);
    assert_eq!(count_hits(&pool, "lantern", &page).await.unwrap(), 2);
    assert_eq!(count_hits(&pool, "  ", &page).await.unwrap(), 0);
    let all = Filters {
        include_archived: true,
        ..Filters::default()
    };
    assert_eq!(count_entries(&pool, &all).await.unwrap(), 4);
    assert_eq!(count_hits(&pool, "lantern", &all).await.unwrap(), 3);
    let ideas = Filters {
        entry_type: Some(EntryType::Idea),
        ..Filters::default()
    };
    assert_eq!(count_entries(&pool, &ideas).await.unwrap(), 0);
    assert_eq!(count_hits(&pool, "lantern", &ideas).await.unwrap(), 0);
}
