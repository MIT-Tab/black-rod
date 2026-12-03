use super::*;

#[test]
fn incomplete_directories_keep_usable_urls_without_confirming_absences() {
    let configured = vec!["https://configured.example".to_owned()];
    let (urls, complete) = classify_directory(
        configured.clone(),
        &json!({"tournaments":[{"url":"https://directory.example/"},{"name":"Incomplete"}]}),
    );
    assert_eq!(
        urls,
        ["https://configured.example", "https://directory.example"]
    );
    assert!(!complete);
    assert_eq!(
        classify_directory(configured, &json!({"tournaments":[]})),
        (vec!["https://configured.example".to_owned()], true)
    );
}

#[tokio::test]
async fn live_results_use_retained_local_snapshot_only_when_source_is_unavailable() {
    use axum::{Json, Router, routing::get};
    use sqlx::any::{AnyPoolOptions, install_default_drivers};
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let online = Arc::new(AtomicBool::new(false));
    let observed = online.clone();
    let router = Router::new()
            .route("/api/import-results", get(|| async {
                Json(json!({
                    "schema_version": 1, "import_ready": true, "bundle": {},
                    "new_debater_data": [], "new_schools": [], "debater_counts": {},
                    "tournament": {"name": "Retained fixture"},
                    "varsity_team_placements": [], "varsity_speaker_awards": [],
                    "novice_team_placements": [], "novice_speaker_awards": [], "non_placing_teams": []
                }))
            }))
            .route("/api/live-results", get(move || async move {
                if observed.load(Ordering::Relaxed) {
                    Json(json!({"schema_version":1,"tournament":{"name":"Fresh fixture"}})).into_response()
                } else {
                    StatusCode::SERVICE_UNAVAILABLE.into_response()
                }
            }));
    let fixture = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .unwrap();
    let state = AppState::new(pool, 2026).with_live(Live::new(None, vec![url]).unwrap());
    crate::tournament_import::refresh_sources(&state)
        .await
        .unwrap();
    let live = state.live.as_ref().unwrap();
    let payload = live.fetch(&state).await;
    assert_eq!(payload.len(), 1);
    assert_eq!(payload[0]["tournament"]["name"], "Retained fixture");
    assert_eq!(payload[0]["_cached_only"], true);
    assert!(payload[0].get("bundle").is_none() && payload[0].get("new_debater_data").is_none());

    online.store(true, Ordering::Relaxed);
    let payload = live.fetch(&state).await;
    assert_eq!(payload.len(), 1);
    assert_eq!(payload[0]["tournament"]["name"], "Fresh fixture");
    assert!(payload[0].get("_cached_only").is_none());
    fixture.abort();
}

#[test]
fn equal_reviewed_marker_stays_ahead_of_live_marker_at_the_slot_limit() {
    let mut row = Standing::new("A".into(), String::new(), String::new());
    row.markers = [true, false]
        .into_iter()
        .map(|live| Marker {
            tournament: if live {
                "Live".into()
            } else {
                "Reviewed".into()
            },
            url: String::new(),
            points: 10.0,
            live,
        })
        .collect();
    let result = finalize(HashMap::from([("team:1".into(), row)]), 1);
    assert_eq!(result[0]["points"], 10.0);
    assert_eq!(result[0]["marker_slots"][0]["tournament"], "Reviewed");
    assert_eq!(result[0]["has_live"], false);
}
#[test]
fn current_cycle_bp_autoquals_and_ordinary_qual_points_use_distinct_bonus_rules() {
    assert!(awards_bonus(1, 2025));
    assert!(!awards_bonus(1, 2026));
    assert!(awards_bonus(0, 2026));
    assert_eq!(contribution(65.0, true), 66.0);
    assert_eq!(flags(10, 2024).bar, 0);
    assert_eq!(flags(10, 2025).bar, 2);
}

#[tokio::test]
async fn a_concurrent_refresh_serves_the_previous_snapshot_without_waiting() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .unwrap();
    let state = AppState::new(pool, 2026);
    let live = Live::new(None, Vec::new()).unwrap();
    let cached = Arc::new(Payload {
        season: "2026".into(),
        boards: json!({"toty": [{"name": "Reviewed team"}]}),
        active_sources: vec!["Earlier provisional tournament".into()],
    });
    let older = Instant::now() - FRESH - Duration::from_secs(1);
    live.last.write().unwrap().value = Some((older, Arc::clone(&cached)));
    assert!(live.last(FRESH).is_none());
    let _refreshing = live.refreshing.lock().await;
    let result = timeout(Duration::from_secs(1), live.page_data(&state, 2026))
        .await
        .expect("a stale snapshot should be available during refresh")
        .unwrap();
    assert!(Arc::ptr_eq(&result, &cached));
}
