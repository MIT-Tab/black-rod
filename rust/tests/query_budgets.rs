use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use black_rod::{AppState, Live, app, migrations};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::{AnyPool, Connection};
use tower::ServiceExt;
use tracing::{
    Event, Metadata, Subscriber,
    span::{Attributes, Id, Record},
};

#[path = "support/fixtures.rs"]
mod fixtures;

struct StatementCounter(Arc<AtomicUsize>);

impl Subscriber for StatementCounter {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "sqlx::query"
    }

    fn event(&self, event: &Event<'_>) {
        if self.enabled(event.metadata()) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        unreachable!("the statement counter accepts only events")
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

async fn seed_standings(pool: &AnyPool, index: usize) -> i64 {
    let name = format!("Query Fixture School {index}");
    let campus = fixtures::school(pool, &name).await;
    let event =
        fixtures::tournament(pool, &format!("Query Fixture Tournament {index}"), campus).await;
    let first =
        fixtures::profile(pool, &format!("First Speaker{index}"), campus, Some("2026")).await;
    let second = fixtures::profile(
        pool,
        &format!("Second Speaker{index}"),
        campus,
        Some("2026"),
    )
    .await;
    let team: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic)
        VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
        .bind(team)
        .bind(first)
        .bind(second)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_toty (season,points,marker_one,marker_two,marker_three,marker_four,
            marker_five,marker_six,place,tied,tournament_one_id,team_id)
        VALUES ('2026',4,4,0,0,0,0,0,1,FALSE,$1,$2)",
    )
    .bind(event)
    .bind(team)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
         VALUES ($1,$2,1,1,TRUE,FALSE)",
    )
    .bind(event)
    .bind(team)
    .execute(pool)
    .await
    .unwrap();
    campus
}

async fn measure(pool: &AnyPool, statements: &AtomicUsize, path: &str) -> (usize, String) {
    // Drain the single SQLite connection's worker before reading its completed query events.
    pool.acquire().await.unwrap().ping().await.unwrap();
    let first = statements.load(Ordering::Relaxed);
    let state = AppState::new(pool.clone(), 2026)
        .with_release_root(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
        .with_live(Live::new(None, Vec::new()).unwrap());
    let request = Request::get(path)
        .header("host", "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    let result = app(state).oneshot(request).await.unwrap();
    assert_eq!(result.status(), StatusCode::OK, "{path}");
    let bytes = result.into_body().collect().await.unwrap().to_bytes();
    pool.acquire().await.unwrap().ping().await.unwrap();
    let count = statements.load(Ordering::Relaxed) - first;
    let body = std::str::from_utf8(&bytes).unwrap().to_owned();
    (count, body)
}

#[tokio::test]
async fn standings_and_public_directories_keep_queries_batched_as_results_grow() {
    // This integration test has its own process so unrelated SQLx events cannot affect the count.
    let statements = Arc::new(AtomicUsize::new(0));
    tracing::subscriber::set_global_default(StatementCounter(Arc::clone(&statements))).unwrap();
    sqlx::any::install_default_drivers();
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("query-test.sqlite").display()
    );
    let pool = migrations::connect_for_migration(&url).await.unwrap();
    migrations::migrate(&pool).await.unwrap();
    let campus = seed_standings(&pool, 0).await;
    let roster = format!("/api/debaters/{campus}/");
    let (small, board) = measure(&pool, &statements, "/live").await;
    assert!(small > 0, "expect SQLx to report the standings queries");
    assert!(board.contains("Query Fixture School 0"));
    for (path, queries, count) in [("/api/schools/all/", 1, 1), (&roster, 2, 2)] {
        let (actual, body) = measure(&pool, &statements, path).await;
        assert_eq!(actual, queries, "{path}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["count"],
            count
        );
    }
    for index in 1..8 {
        let rival = seed_standings(&pool, index).await;
        fixtures::profile(
            &pool,
            &format!("Additional Member{index}"),
            campus,
            Some("2026"),
        )
        .await;
        assert_ne!(campus, rival);
    }
    let (large, board) = measure(&pool, &statements, "/live").await;
    assert!(board.contains("Query Fixture School 7"));
    assert_eq!(large, small, "standings reads should stay batched");
    for (path, queries, count) in [("/api/schools/all/", 1, 8), (&roster, 2, 9)] {
        let (actual, body) = measure(&pool, &statements, path).await;
        assert_eq!(actual, queries, "{path}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["count"],
            count
        );
    }
}
