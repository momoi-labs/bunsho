use bunsho_core::entries::{Actor, Entry, EntryType, Fields, Status, upsert_entry};
use sqlx::PgPool;

pub fn fields(title: &str) -> Fields {
    Fields {
        title: title.to_owned(),
        summary: String::new(),
        content: String::new(),
        rationale: String::new(),
        status: Status::Active,
        tags: vec![],
        source_thread: None,
        skill_ref: None,
    }
}

pub async fn topic(pool: &PgPool, slug: &str, fields: &Fields) -> Entry {
    upsert_entry(
        pool,
        slug,
        EntryType::Topic,
        fields,
        Actor::Token {
            owner: "seba",
            name: "writer",
        },
        "save",
    )
    .await
    .unwrap()
}
