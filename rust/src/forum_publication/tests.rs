use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{
    Json, Router,
    extract::Path,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use flate2::read::GzDecoder;
use serde_json::Value;
use tokio::net::TcpListener;

use super::*;

#[tokio::test]
async fn retries_only_committed_linked_results_and_keeps_the_successful_delivery() {
    let mut fixture = tempfile::NamedTempFile::new().unwrap();
    std::io::copy(
        &mut GzDecoder::new(
            &include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/standings.sqlite3.gz"
            ))[..],
        ),
        &mut fixture,
    )
    .unwrap();
    sqlx::any::install_default_drivers();
    let pool = crate::migrations::connect_for_migration(&format!(
        "sqlite://{}?mode=rw",
        fixture.path().display(),
    ))
    .await
    .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    let event = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(tournament_id AS BIGINT) FROM core_round ORDER BY id LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let other_event = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(t.id AS BIGINT) FROM core_tournament t
             WHERE NOT EXISTS (SELECT 1 FROM core_round r WHERE r.tournament_id=t.id)
             ORDER BY t.id LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let publication = "0123456789abcdef0123456789abcdef";
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let requests = std::sync::Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let router = Router::new().route("/wp-json/apda-forum/v1/tournaments/{id}/tab-cards", post(
            move |Path(id): Path<String>, headers: HeaderMap, Json(payload): Json<Value>| {
                let count = count.clone();
                async move {
                    assert_eq!(id, publication);
                    assert_eq!(headers["x-apda-results-token"], "local-test-token");
                    assert_eq!(payload, json!({"url":format!("https://results.example.test/core/tournaments/{event}#tab-cards")}));
                    if count.fetch_add(1, Ordering::SeqCst) == 0 {
                        StatusCode::SERVICE_UNAVAILABLE
                    } else {
                        StatusCode::OK
                    }
                }
            }
        ));
    let server = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
    let state = crate::AppState::new(pool.clone(), 2026).with_forum_publication(
        ForumPublication::new(
            &endpoint,
            "https://results.example.test",
            "local-test-token".to_owned(),
        )
        .unwrap(),
    );

    let mut rollback = pool.begin().await.unwrap();
    associate(&mut rollback, event, Some(publication))
        .await
        .unwrap();
    rollback.rollback().await.unwrap();
    state.retry_forum_cards().await.unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 0);

    let mut commit = pool.begin().await.unwrap();
    associate(&mut commit, event, Some(publication))
        .await
        .unwrap();
    associate(
        &mut commit,
        other_event,
        Some("abcdef0123456789abcdef0123456789"),
    )
    .await
    .unwrap();
    commit.commit().await.unwrap();
    let mut duplicate = pool.begin().await.unwrap();
    assert!(
        associate(&mut duplicate, other_event, Some(publication))
            .await
            .is_err()
    );
    duplicate.rollback().await.unwrap();

    state.publish_forum_cards(event).await;
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    state.retry_forum_cards().await.unwrap();
    state.retry_forum_cards().await.unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    let synced = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(CASE WHEN forum_tab_cards_synced THEN 1 ELSE 0 END AS BIGINT)
             FROM core_tournament WHERE id=$1",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(synced, 1);
    server.abort();
}

#[test]
fn accepts_only_lowercase_hexadecimal_publication_ids() {
    assert!(valid_id("0123456789abcdef0123456789abcdef"));
    assert!(!valid_id("0123456789abcdef0123456789ABCDEf"));
    assert!(!valid_id("0123456789abcdef0123456789abcde"));
    assert!(!valid_id("0123456789abcdef0123456789abcdég"));
}
