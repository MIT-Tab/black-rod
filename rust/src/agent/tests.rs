use super::*;

#[tokio::test]
async fn credential_expiration_handles_both_sqlite_timestamp_formats() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query("CREATE TABLE core_user (id BIGINT, is_active BOOLEAN, is_superuser BOOLEAN)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_user VALUES (7, TRUE, TRUE)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TABLE core_agentcredential (
                id BIGINT, token_hash TEXT, created_by_id BIGINT, expires_at TEXT,
                revoked_at TEXT, last_used_at TEXT, can_write BOOLEAN
            )",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (token, hash) = new_credential().unwrap();
    sqlx::query("INSERT INTO core_agentcredential VALUES (2, $1, 7, NULL, NULL, NULL, TRUE)")
        .bind(hash)
        .execute(&pool)
        .await
        .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    let state = AppState::new(pool, 2026);
    let now = chrono::Utc::now();
    for (deadline, valid) in [
        (now + chrono::Duration::minutes(5), true),
        (now - chrono::Duration::seconds(5), false),
    ] {
        for expires_at in [
            deadline.to_rfc3339(),
            deadline.format("%Y-%m-%d %H:%M:%S%.6f").to_string(),
        ] {
            sqlx::query("UPDATE core_agentcredential SET expires_at=$1")
                .bind(expires_at)
                .execute(&state.pool)
                .await
                .unwrap();
            assert_eq!(
                credential(&state, &headers).await.unwrap(),
                valid.then_some((2, true))
            );
            let mut connection = state.pool.acquire().await.unwrap();
            assert_eq!(journal::lock(&mut connection, 2).await.unwrap(), valid);
        }
    }
}
