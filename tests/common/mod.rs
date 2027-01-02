use makami::token::{hash_token, new_token};
use sqlx::{PgPool, types::Uuid};

pub async fn admin_session(pool: &PgPool) -> (Uuid, [u8; 32]) {
    let hash = hash_token(&new_token());
    let id = sqlx::query_scalar(
        "WITH actor AS (
            INSERT INTO admin_users (username, password_hash, role)
            VALUES ('admin', 'unused', 'admin') RETURNING id
         )
         INSERT INTO admin_sessions (admin_user_id, token_hash, expires_at)
         SELECT id, $1, now() + interval '1 hour' FROM actor RETURNING admin_user_id",
    )
    .bind(hash.as_slice())
    .fetch_one(pool)
    .await
    .unwrap();
    (id, hash)
}
