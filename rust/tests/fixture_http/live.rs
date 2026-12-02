use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use axum::{Json, Router, http::StatusCode, routing::get};
use black_rod::{Live, app};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;
use tokio::{net::TcpListener, task::JoinHandle};

use super::people::{profile, school};
use crate::support;

struct Source {
    url: String,
    requests: Arc<AtomicUsize>,
    server: JoinHandle<()>,
}

impl Source {
    async fn serve(mut payload: Value) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        payload["source_url"] = json!(url);
        let requests = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&requests);
        let source = Router::new().route(
            "/api/live-results",
            get(move || async move {
                count.fetch_add(1, Ordering::Relaxed);
                Json(payload)
            }),
        );
        let server = tokio::spawn(async { axum::serve(listener, source).await.unwrap() });
        Self {
            url,
            requests,
            server,
        }
    }

    fn app(&self, pool: &AnyPool) -> Router {
        app(support::state(pool.clone())
            .with_live(Live::new(None, vec![self.url.clone()]).unwrap()))
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.server.abort();
    }
}

struct LiveEvent {
    school: i64,
    debaters: [i64; 2],
}

impl LiveEvent {
    async fn new(pool: &AnyPool) -> Self {
        let school = school(pool, "Coverage Live University").await;
        let first = profile(pool, "Fixture Albright", school, Some("2026")).await;
        let second = profile(pool, "Fixture Bell", school, Some("2026")).await;
        Self {
            school,
            debaters: [first, second],
        }
    }

    fn payload(&self, sanctioned: bool) -> Value {
        let person = |id| {
            json!({
                "apda_id": id, "name": "Unreviewed Name",
                "school": {"apda_id": self.school, "name": "Provisional Affiliation"},
            })
        };
        json!({
            "schema_version": 1,
            "tournament": {
                "name": "Coverage Pending Invitational",
                "date": "2026-10-19",
                "season": "2026",
                "host_school": {"apda_id": self.school, "name": "Coverage Live University"},
                "tournament_type": 0,
                "sanctioned": sanctioned,
                "num_teams": 32,
                "num_novice_debaters": 8,
            },
            "team_results": [{
                "division":"varsity","place":3,
                "team":{"debaters":self.debaters.map(person)},
            }],
            "speaker_results": [{"division":"varsity","place":2,"debater":person(self.debaters[0])}],
        })
    }
}

async fn live_page(app: &Router) -> String {
    let (status, _, markup) = support::send(app, "GET", "/live", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    markup
}

fn live_markers(markup: &str, panel: &str) -> Vec<String> {
    let page = Html::parse_document(markup);
    let marks = Selector::parse(&format!("#{panel} mark.bg-warning")).unwrap();
    page.select(&marks)
        .map(|value| {
            value
                .text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[tokio::test]
async fn live_awards_use_reviewed_affiliations_and_cache_provisional_results() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let event = LiveEvent::new(&pool).await;
    let source = Source::serve(event.payload(true)).await;
    let app = source.app(&pool);
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM core_toty WHERE season='2026'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let first = live_page(&app).await;
    assert!(first.contains("have not been reviewed by a human"));
    assert!(first.contains("Fixture Albright and Fixture Bell"));
    assert!(first.contains("Coverage Live University AB"));
    assert!(!first.contains("Unreviewed Name"));
    let team = live_markers(&first, "toty");
    assert!(team.iter().any(|label| label == "4.5"));
    assert!(
        team.iter()
            .any(|label| label == "4.5 Coverage Live University")
    );
    let speakers = live_markers(&first, "soty");
    assert!(
        speakers
            .iter()
            .any(|label| label == "11.5 Coverage Live University")
    );
    assert_eq!(live_markers(&live_page(&app).await, "toty"), team);
    let (status, _, home) = support::send(&app, "GET", "/", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(home.contains("Coverage Pending Invitational"));
    assert_eq!(source.requests.load(Ordering::Relaxed), 1);
    let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM core_toty WHERE season='2026'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn nearby_tournaments_hide_live_results_only_when_reviewed_results_match() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let event = LiveEvent::new(&pool).await;
    let source = Source::serve(event.payload(true)).await;
    let previous: i64 = sqlx::query_scalar(
        "INSERT INTO core_tournament (name,manual_name,short_name,host_id,date,season,num_rounds,
         num_teams,num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
         qual_type,autoqual_bar,name_suffix,online_qual_points)
         VALUES ('Reviewed fixture','','',$1,'2026-10-19','2026',5,
         32,0,64,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(event.school)
    .fetch_one(&pool)
    .await
    .unwrap();
    let scheduled = live_page(&source.app(&pool)).await;
    assert!(!live_markers(&scheduled, "toty").is_empty());

    sqlx::query(
        "INSERT INTO core_speakerresult
         (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)",
    )
    .bind(previous)
    .bind(event.debaters[0])
    .execute(&pool)
    .await
    .unwrap();
    for (date, kind, suppressed) in [
        ("2026-10-19", 9, true),
        ("2026-10-18", 0, true),
        ("2026-10-18", 9, false),
        ("2026-10-26", 9, false),
        ("2026-10-27", 0, false),
    ] {
        sqlx::query("UPDATE core_tournament SET date=$1,qual_type=$2 WHERE id=$3")
            .bind(date)
            .bind(kind)
            .bind(previous)
            .execute(&pool)
            .await
            .unwrap();
        let page = live_page(&source.app(&pool)).await;
        assert_eq!(
            live_markers(&page, "toty").is_empty(),
            suppressed,
            "{date} type {kind}"
        );
    }
    assert_eq!(source.requests.load(Ordering::Relaxed), 6);
}

#[tokio::test]
async fn live_standings_exclude_unsanctioned_and_hybrid_team_results() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let event = LiveEvent::new(&pool).await;
    let source = Source::serve(event.payload(false)).await;
    let page = live_page(&source.app(&pool)).await;
    for board in ["toty", "soty", "coty"] {
        assert!(live_markers(&page, board).is_empty(), "{board}");
    }

    let other = school(&pool, "Coverage Hybrid University").await;
    sqlx::query("UPDATE core_debater SET school_id=$1 WHERE id=$2")
        .bind(other)
        .bind(event.debaters[1])
        .execute(&pool)
        .await
        .unwrap();
    let source = Source::serve(event.payload(true)).await;
    let hybrid = live_page(&source.app(&pool)).await;
    assert!(live_markers(&hybrid, "toty").is_empty());
    assert!(!live_markers(&hybrid, "soty").is_empty());
}
