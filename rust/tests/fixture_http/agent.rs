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
    let router = support::router(pool.clone());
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
    exercise_merge(&pool, &router, school).await;
}

async fn exercise_merge(pool: &AnyPool, router: &Router, school: i64) {
    let person = |name: &'static str, synthetic| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_debater (first_name,last_name,school_id,status,first_season,latest_season,
             dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
             VALUES ($1,'Native fixture',$2,1,'2024','2025',FALSE,FALSE,'[]',FALSE,'',$3)
             RETURNING CAST(id AS BIGINT)",
        ).bind(name).bind(school).bind(synthetic).fetch_one(pool)
    };
    let source = person("Synthetic", true).await.unwrap();
    let target = person("Canonical", false).await.unwrap();
    let team = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_team (name,short_name,synthetic)
         VALUES ('Native merge fixture','',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
        .bind(team)
        .bind(source)
        .execute(pool)
        .await
        .unwrap();
    let membership = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(debater_id AS BIGINT) FROM core_team_debaters WHERE team_id=$1",
        )
        .bind(team)
        .fetch_one(pool)
    };
    let source_path = format!("records/debaters/{source}/");
    let target_path = format!("records/debaters/{target}/");
    let source_record = request(router, &source_path, None, StatusCode::OK).await;
    let target_record = request(router, &target_path, None, StatusCode::OK).await;
    let data = batch(vec![json!({
        "op":"merge_synthetic", "entity_type":"debater", "source_id":source, "target_id":target,
        "source_revision":source_record["revision"], "target_revision":target_record["revision"],
    })]);
    let mut dry_run = data.clone();
    dry_run["dry_run"] = json!(true);
    let preview = request(router, "batches/", Some(&dry_run), StatusCode::OK).await;
    assert_eq!(preview["results"][0]["target_id"], target);
    assert_eq!(membership().await.unwrap(), source);

    let merged = request(router, "batches/", Some(&data), StatusCode::OK).await;
    assert_eq!(merged["results"][0]["target_id"], target);
    request(router, &source_path, None, StatusCode::NOT_FOUND).await;
    assert_eq!(membership().await.unwrap(), target);

    let undo = format!("batches/{}/undo/", merged["id"]);
    let payload = json!({"request_id":Uuid::new_v4(),"reason":"Restore the original debater"});
    request(router, &undo, Some(&payload), StatusCode::OK).await;
    assert_eq!(membership().await.unwrap(), source);
    assert_eq!(
        request(router, &source_path, None, StatusCode::OK).await,
        source_record
    );
    assert_eq!(
        request(router, &target_path, None, StatusCode::OK).await,
        target_record
    );
}

#[tokio::test]
async fn sqlite_agent_batches_preview_apply_repeat_and_undo_atomically() {
    let (_directory, pool) = support::sqlite_fixture().await;
    exercise(pool).await;
}
