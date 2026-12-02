use axum::{Router, http::StatusCode};
use ring::digest::{SHA256, digest};
use serde_json::{Value, json};
use sqlx::AnyPool;
use uuid::Uuid;

use crate::support;

const TOKEN: &str = "br_agent_disposable_fixture";

async fn request(
    router: &Router,
    path: &str,
    payload: Option<&Value>,
    expected: StatusCode,
) -> Value {
    let (status, _, body) = support::send(
        router,
        if payload.is_some() { "POST" } else { "GET" },
        &format!("/api/agent/v1/{path}"),
        &[
            ("accept", "application/json"),
            ("content-type", "application/json"),
            ("authorization", &format!("Bearer {TOKEN}")),
        ],
        &payload.map_or_else(String::new, Value::to_string),
    )
    .await;
    assert_eq!(status, expected, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

fn batch(operations: Vec<Value>) -> Value {
    json!({
        "request_id": Uuid::new_v4(),
        "reason": "Disposable correction fixture",
        "operations": operations,
    })
}

pub(super) async fn exercise(pool: AnyPool) {
    let staff = support::create_staff(&pool).await;
    let hash = hex::encode(digest(&SHA256, TOKEN.as_bytes()));
    sqlx::query(
        "INSERT INTO core_agentcredential (name, token_hash, created_by_id, expires_at, can_write, created_at)
         VALUES ('Fixture writer', $1, $2, '2099-01-01 00:00:00', TRUE, CURRENT_TIMESTAMP)",
    )
    .bind(hash)
    .bind(staff)
    .execute(&pool)
    .await
    .unwrap();
    let school: i64 =
        sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_school ORDER BY id LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    let router = support::router(pool);
    let path = format!("records/schools/{school}/");
    let read = || request(&router, &path, None, StatusCode::OK);
    let original = read().await;
    let revise = |revision: &Value| {
        json!({
            "op": "update",
            "resource": "schools",
            "id": school,
            "revision": revision,
            "data": {"short_name": "Fixture short name"},
        })
    };
    let operation = revise(&original["revision"]);
    let mut payload = batch(vec![operation.clone()]);
    payload["dry_run"] = json!(true);
    let preview = request(&router, "batches/", Some(&payload), StatusCode::OK).await;
    assert_eq!(read().await, original);

    let invalid = batch(vec![operation.clone(), json!({"op":"unknown"})]);
    request(&router, "batches/", Some(&invalid), StatusCode::BAD_REQUEST).await;
    assert_eq!(read().await, original);

    payload["dry_run"] = json!(false);
    payload["expected_change_hash"] = json!("wrong");
    request(&router, "batches/", Some(&payload), StatusCode::CONFLICT).await;
    assert_eq!(read().await, original);

    payload["expected_change_hash"] = preview["change_hash"].clone();
    let left = request(&router, "batches/", Some(&payload), StatusCode::OK);
    let right = request(&router, "batches/", Some(&payload), StatusCode::OK);
    let (committed, repeated) = tokio::join!(left, right);
    assert_eq!(committed, repeated);
    assert_eq!(read().await["short_name"], "Fixture short name");

    let stale = batch(vec![operation]);
    request(&router, "batches/", Some(&stale), StatusCode::CONFLICT).await;

    let undo = format!("batches/{}/undo/", committed["id"]);
    let payload = json!({"request_id": Uuid::new_v4(), "reason": "Restore the original value"});
    request(&router, &undo, Some(&payload), StatusCode::OK).await;
    assert_eq!(read().await, original);
}

#[tokio::test]
async fn sqlite_agent_batches_preview_apply_repeat_and_undo_atomically() {
    let (_directory, pool) = support::sqlite_fixture().await;
    exercise(pool).await;
}
