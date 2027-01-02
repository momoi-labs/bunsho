mod common;

use std::io::{Cursor, Read};
use std::path::Path;

use bunsho_core::entries::{Actor, EntryType, Fields, Status, archive_entry, upsert_entry};
use bunsho_core::export::{ExportError, export_zip};
use common::{fields, topic};
use sqlx::PgPool;
use zip::{DateTime, ZipArchive};

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn deterministic_archive_preserves_yaml_and_markdown(pool: PgPool) {
    let original = Fields {
        title: "Title: \"a quote\"\n---\nkey: value".into(),
        summary: "---\n[1, 2] 'quote'\n...\n".into(),
        rationale: "line 1\n---\n# header: 理由".into(),
        content: "# Body\n\n---\nthis: is Markdown\n".into(),
        status: Status::Testing,
        tags: vec![
            "---".into(),
            "a: b".into(),
            "yes".into(),
            "a\nb".into(),
            "#".into(),
        ],
        source_thread: Some("https://example.org/thread?x=1&y=2".into()),
        skill_ref: Some("foo: bar\n---".into()),
    };
    for (slug, kind) in [
        ("seed", EntryType::Idea),
        ("choice", EntryType::Decision),
        ("lesson", EntryType::Learning),
    ] {
        upsert_entry(
            &pool,
            slug,
            kind,
            &original,
            Actor::Token {
                owner: "seba",
                name: "agent",
            },
            "",
        )
        .await
        .unwrap();
    }
    topic(&pool, "z-last", &fields("Z")).await;
    topic(&pool, "a-first", &fields("A")).await;
    topic(&pool, "gone", &fields("Gone")).await;
    archive_entry(&pool, "gone").await.unwrap();

    let bytes = export_zip(&pool).await.unwrap();
    assert_eq!(bytes, export_zip(&pool).await.unwrap());
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let paths = [
        "topics/a-first.md",
        "topics/z-last.md",
        "decisions/choice.md",
        "ideas/seed.md",
        "learnings/lesson.md",
    ];
    assert_eq!(archive.len(), paths.len());
    for (index, expected) in paths.iter().enumerate() {
        let mut file = archive.by_index(index).unwrap();
        assert_eq!(file.name().unwrap(), *expected);
        assert_eq!(file.enclosed_name().as_deref(), Some(Path::new(expected)));
        assert_eq!(file.last_modified(), Some(DateTime::default()));
        if *expected == "ideas/seed.md" {
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            let (yaml, body) = text
                .strip_prefix("---\n")
                .unwrap()
                .split_once("\n---\n")
                .unwrap();
            let metadata: serde_yaml_ng::Value = serde_yaml_ng::from_str(yaml).unwrap();
            assert_eq!(metadata["slug"], "seed");
            assert_eq!(metadata["type"], "idea");
            assert_eq!(metadata["status"], "testing");
            assert_eq!(metadata["title"], original.title);
            assert_eq!(metadata["summary"], original.summary);
            assert_eq!(metadata["rationale"], original.rationale);
            assert_eq!(
                metadata["tags"],
                serde_yaml_ng::to_value(&original.tags).unwrap()
            );
            assert_eq!(
                metadata["source_thread"],
                original.source_thread.as_deref().unwrap()
            );
            assert_eq!(
                metadata["skill_ref"],
                original.skill_ref.as_deref().unwrap()
            );
            assert_eq!(body, original.content);
        }
    }
}

#[sqlx::test(migrator = "bunsho_core::MIGRATOR")]
async fn export_rejects_unsafe_slugs_in_legacy_rows(pool: PgPool) {
    topic(&pool, "safe", &fields("Example")).await;
    for slug in [
        "../escape",
        "a..b",
        "/root",
        "a/b",
        "a\\b",
        "%2f",
        "file.md",
    ] {
        sqlx::query("UPDATE entries SET slug = $1")
            .bind(slug)
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(export_zip(&pool).await, Err(ExportError::UnsafeSlug(s)) if s == slug));
    }
}
