use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{Json, Router, http::StatusCode, routing::get};
use black_rod::{Live, app};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;
use tokio::{net::TcpListener, sync::Notify, task::JoinHandle, time::timeout};

use crate::support::{self, Browser, profile, school};

struct Source {
    url: String,
    requests: Arc<AtomicUsize>,
    server: JoinHandle<()>,
}

impl Source {
    async fn serve(payload: Value) -> Self {
        Self::serve_with_gate(payload, None).await
    }

    async fn serve_with_gate(mut payload: Value, gate: Option<(Arc<Notify>, Arc<Notify>)>) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        payload["source_url"] = json!(url);
        let requests = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&requests);
        let source = Router::new().route(
            "/api/live-results",
            get(move || async move {
                count.fetch_add(1, Ordering::Relaxed);
                if let Some((entered, release)) = gate {
                    entered.notify_one();
                    release.notified().await;
                }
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

    async fn team(&self, pool: &AnyPool) -> i64 {
        let team = sqlx::query_scalar(
            "INSERT INTO core_team (name,short_name,synthetic) VALUES ('Coverage Live University AB','',FALSE) RETURNING CAST(id AS BIGINT)",
        )
        .fetch_one(pool).await.unwrap();
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
            .bind(team)
            .bind(self.debaters[0])
            .bind(self.debaters[1])
            .execute(pool)
            .await
            .unwrap();
        team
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
    page.select(&marks).map(element_text).collect()
}

#[tokio::test]
async fn live_awards_use_reviewed_affiliations_and_cache_provisional_results() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let event = LiveEvent::new(&pool).await;
    let source = Source::serve(event.payload(true)).await;
    let mut database = pool.connect_options().database_url.clone();
    database.query_pairs_mut().clear().append_pair("mode", "ro");
    let read_only = AnyPool::connect(database.as_str()).await.unwrap();
    let app = source.app(&read_only);
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM core_toty WHERE season='2026'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let first = live_page(&app).await;
    assert!(first.contains("have not been reviewed by a human"));
    assert!(first.contains("Fixture Albright and Fixture Bell"));
    assert!(first.contains("Coverage Live University AB"));
    assert!(!first.contains("Unreviewed Name"));
    assert!(!first.contains("Coverage Pending Invitational"));
    let page = Html::parse_document(&first);
    let headings = Selector::parse("#toty th[scope=col]").unwrap();
    let heading_labels: Vec<_> = page
        .select(&headings)
        .map(|heading| heading.text().collect::<String>())
        .collect();
    assert_eq!(
        heading_labels,
        ["#", "School", "Debaters", "Points", "1", "2", "3", "4", "5"]
    );
    let live_link = Selector::parse("#toty mark a[target=_blank]").unwrap();
    let linked = page.select(&live_link).next().unwrap();
    assert_eq!(linked.attr("href"), Some(source.url.as_str()));
    assert_eq!(
        linked.text().collect::<String>(),
        "Coverage Live University"
    );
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
    assert_live_import_status(&source.app(&pool), false).await;

    let team = event.team(&pool).await;
    sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES ($1,$2,1,1,FALSE,TRUE)").bind(previous).bind(team).execute(&pool).await.unwrap();
    for (date, kind, suppressed) in [
        ("2026-10-19", 0, true),
        ("2026-10-19", 7, true),
        ("2026-10-18", 0, true),
        ("2026-10-18", 7, false),
        ("2026-10-26", 7, false),
        ("2026-10-26", 0, true),
        ("2026-10-27", 0, false),
    ] {
        sqlx::query("UPDATE core_tournament SET date=$1,qual_type=$2 WHERE id=$3")
            .bind(date)
            .bind(kind)
            .bind(previous)
            .execute(&pool)
            .await
            .unwrap();
        assert_live_import_status(&source.app(&pool), suppressed).await;
    }
    sqlx::query("DELETE FROM core_teamresult WHERE tournament_id=$1")
        .bind(previous)
        .execute(&pool)
        .await
        .unwrap();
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
    for (date, kind) in [("2026-10-19", 0), ("2026-10-19", 7), ("2026-10-17", 0)] {
        sqlx::query("UPDATE core_tournament SET date=$1,qual_type=$2 WHERE id=$3")
            .bind(date)
            .bind(kind)
            .bind(previous)
            .execute(&pool)
            .await
            .unwrap();
        assert_live_import_status(&source.app(&pool), true).await;
    }
    assert_eq!(source.requests.load(Ordering::Relaxed), 11);
}

#[tokio::test]
async fn reviewed_results_replace_live_results_reported_by_a_co_host() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let event = LiveEvent::new(&pool).await;
    let source = Source::serve(event.payload(true)).await;
    let main = school(&pool, "Coverage Main Host").await;
    let reviewed = support::tournament(&pool, "Coverage Joint Open", main).await;
    sqlx::query("UPDATE core_tournament SET date='2026-10-19',season='2026' WHERE id=$1")
        .bind(reviewed)
        .execute(&pool)
        .await
        .unwrap();
    let team = event.team(&pool).await;
    sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES ($1,$2,1,1,FALSE,TRUE)").bind(reviewed).bind(team).execute(&pool).await.unwrap();
    assert_live_import_status(&source.app(&pool), false).await;
    sqlx::query("INSERT INTO core_tournament_co_hosts (tournament_id,school_id) VALUES ($1,$2)")
        .bind(reviewed)
        .bind(event.school)
        .execute(&pool)
        .await
        .unwrap();
    assert_live_import_status(&source.app(&pool), true).await;
}

async fn assert_live_import_status(app: &Router, suppressed: bool) {
    let page = live_page(app).await;
    for board in ["toty", "coty"] {
        assert_eq!(live_markers(&page, board).is_empty(), suppressed, "{board}");
    }
    let (status, _, home) = support::send(app, "GET", "/", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(home.contains("are not in these standings yet"), !suppressed);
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

#[tokio::test]
async fn a_live_result_can_add_a_club_bonus_to_an_already_bp_qualified_debater() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    let [returning, _] = event.debaters;
    sqlx::query(
        "INSERT INTO core_qual(season,debater_id,qual_type,points,place,tied)
         VALUES ('2026',$1,2,-1,-1,FALSE)",
    )
    .bind(returning)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_qualpoints(season,debater_id,points) VALUES ('2026',$1,10)")
        .bind(returning)
        .execute(&pool)
        .await
        .unwrap();

    let base = live_page(&support::router(pool.clone())).await;
    assert!(live_markers(&base, "coty").is_empty());
    let base = Html::parse_document(&base);
    let school_total = Selector::parse("#coty tbody tr:first-child td:nth-child(3)").unwrap();
    assert!(
        base.select(&school_total)
            .any(|total| total.text().collect::<String>().trim() == "10")
    );
    let person = Selector::parse("#coty .short-row > b").unwrap();
    assert!(
        base.select(&person)
            .any(|name| name.text().collect::<String>().contains("Fixture Albright"))
    );

    let mut payload = event.payload(true);
    payload["tournament"]["num_teams"] = json!(72);
    payload["team_results"][0]["place"] = json!(8);
    payload["team_results"][0]["team"]["debaters"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    let source = Source::serve(payload).await;
    let markup = live_page(&source.app(&pool)).await;
    let page = Html::parse_document(&markup);
    let team_total = Selector::parse("#coty tbody tr:first-child td:nth-child(3) > mark").unwrap();
    assert!(
        page.select(&team_total)
            .any(|total| total.text().collect::<String>() == "19.5")
    );
    let name = page.select(&person).next().unwrap();
    assert!(name.text().collect::<String>().contains("Fixture Albright"));
    let points = Selector::parse("#coty .short-row > mark").unwrap();
    let highlights: Vec<_> = page
        .select(&points)
        .map(|mark| mark.text().collect::<String>())
        .collect();
    assert_eq!(highlights, ["13.5", "19.5"]);
    assert_eq!(
        sqlx::query_as::<_, (f64, i64, i64)>(
            "SELECT (SELECT CAST(points AS DOUBLE PRECISION) FROM core_qualpoints WHERE debater_id=$1),
                    (SELECT COUNT(*) FROM core_qual), (SELECT COUNT(*) FROM core_coty)"
        ).bind(returning).fetch_one(&pool).await.unwrap(),
        (10.0, 1, 0)
    );
}

#[tokio::test]
async fn live_club_points_cap_existing_totals_and_follow_canonical_school_eligibility() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    let [returning, _] = event.debaters;
    sqlx::query(
        "INSERT INTO core_qual(season,debater_id,qual_type,points,place,tied)
        VALUES ('2026',$1,0,-1,-1,FALSE)",
    )
    .bind(returning)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_qualpoints(season,debater_id,points) VALUES ('2026',$1,58)")
        .bind(returning)
        .execute(&pool)
        .await
        .unwrap();
    let mut payload = event.payload(true);
    payload["team_results"][0]["place"] = json!(1);
    payload["tournament"]["host_school"]["name"] = Value::Null;
    let source = Source::serve(payload.clone()).await;
    let provisional = live_page(&source.app(&pool)).await;
    let page = Html::parse_document(&provisional);
    let recipients = Selector::parse("#coty_1 td.short-row a").unwrap();
    let contribution_order: Vec<_> = page.select(&recipients).map(element_text).collect();
    assert_eq!(contribution_order, ["Fixture Albright", "Fixture Bell"]);
    let labels = live_markers(&provisional, "coty");
    for points in ["86", "72", "66", "14", "20"] {
        assert!(
            labels.iter().any(|label| label == points),
            "Missing {points} in {labels:?}"
        );
    }
    assert!(labels.iter().any(|label| label.starts_with("Fixture Bell")));
    assert!(
        !labels
            .iter()
            .any(|label| label.starts_with("Fixture Albright"))
    );
    assert!(
        live_markers(&provisional, "toty")
            .iter()
            .any(|label| label.ends_with("Coverage Pending Invitational"))
    );
    assert_eq!(
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM core_coty),(SELECT COUNT(*) FROM core_qual)"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        (0, 1)
    );

    sqlx::query("UPDATE core_school SET included_in_oty=FALSE WHERE id=$1")
        .bind(event.school)
        .execute(&pool)
        .await
        .unwrap();
    let eligible_feed = school(&pool, "Unreviewed Eligible Campus").await;
    let people = payload["team_results"][0]["team"]["debaters"]
        .as_array_mut()
        .unwrap();
    for person in people {
        person["school"] = json!({"apda_id":eligible_feed,"name":"Unreviewed Eligible Campus"});
    }
    payload["speaker_results"][0]["debater"] =
        payload["team_results"][0]["team"]["debaters"][0].clone();
    let source = Source::serve(payload).await;
    let excluded = live_page(&source.app(&pool)).await;
    for board in ["toty", "soty", "coty"] {
        assert!(live_markers(&excluded, board).is_empty(), "{board}");
    }
}

#[tokio::test]
async fn an_in_flight_result_cannot_repopulate_live_standings_after_rankings_are_committed() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let event = LiveEvent::new(&pool).await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let mut early = event.payload(true);
    early["source_url"] = json!(address);
    early["tournament"]["host_school"]["name"] = json!("Older Source Label");
    let mut updated = early.clone();
    updated["tournament"]["host_school"]["name"] = json!("Updated Source Label");
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let requests = Arc::new(AtomicUsize::new(0));
    let source = {
        let entered = Arc::clone(&entered);
        let release = Arc::clone(&release);
        let observed = Arc::clone(&requests);
        let router = Router::new().route(
            "/api/live-results",
            get(move || async move {
                if observed.fetch_add(1, Ordering::Relaxed) == 0 {
                    entered.notify_one();
                    release.notified().await;
                    Json(early)
                } else {
                    Json(updated)
                }
            }),
        );
        let server = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
        Source {
            url: address,
            requests,
            server,
        }
    };
    let app = source.app(&pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let old_app = app.clone();
    let in_flight = tokio::spawn(async move { live_page(&old_app).await });
    timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    let recomputed = admin
        .submit(
            &app,
            "/core/rankings-recompute/",
            &[("season", "2026"), ("ranking_type", "coty")],
        )
        .await;
    assert_eq!(recomputed.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&recomputed.2).unwrap()["success"],
        true
    );
    release.notify_one();
    let appeared = timeout(Duration::from_secs(5), in_flight)
        .await
        .unwrap()
        .unwrap();
    assert!(
        live_markers(&appeared, "toty")
            .iter()
            .any(|label| label.ends_with("Older Source Label"))
    );
    for _ in 0..2 {
        let markup = live_page(&app).await;
        let markers = live_markers(&markup, "toty");
        assert!(
            markers
                .iter()
                .any(|label| label.ends_with("Updated Source Label"))
        );
        assert!(
            !markers
                .iter()
                .any(|label| label.ends_with("Older Source Label"))
        );
    }
    assert_eq!(source.requests.load(Ordering::Relaxed), 2);
}

const LIVE_BANNER: &str = "are not in these standings yet";

#[tokio::test]
async fn home_waits_for_a_live_result_before_showing_the_banner() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pending = Source::serve_with_gate(
        event.payload(true),
        Some((Arc::clone(&entered), Arc::clone(&release))),
    )
    .await;
    let app = pending.app(&pool);
    let first = timeout(
        Duration::from_secs(5),
        support::send(&app, "GET", "/", &[], ""),
    )
    .await
    .expect("the home page should respond before results arrive");
    assert_eq!(first.0, StatusCode::OK);
    assert!(!first.2.contains(LIVE_BANNER));
    let page = Html::parse_document(&first.2);
    let link = Selector::parse("a[href='/live']").unwrap();
    assert!(page.select(&link).next().is_some());
    timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    release.notify_one();
    assert!(!live_markers(&live_page(&app).await, "toty").is_empty());
    let refreshed = support::send(&app, "GET", "/", &[], "").await;
    assert_eq!(refreshed.0, StatusCode::OK);
    assert!(refreshed.2.contains(LIVE_BANNER));
    assert!(refreshed.2.contains("Coverage Pending Invitational"));
    assert_eq!(pending.requests.load(Ordering::Relaxed), 1);

    let unsanctioned = Source::serve(event.payload(false)).await;
    assert_live_import_status(&unsanctioned.app(&pool), true).await;
}

#[tokio::test]
async fn marker_links_use_the_host_name_then_tournament_name_then_the_default_label() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    for (host, event_name, expected) in [
        ("Provisional Host", "Event name", "Provisional Host"),
        ("", "Event name", "Event name"),
        ("", "", "Live tournament"),
    ] {
        let mut payload = event.payload(true);
        payload["tournament"]["host_school"]["name"] = json!(host);
        payload["tournament"]["name"] = json!(event_name);
        payload["team_results"][0]["place"] = json!(5);
        let source = Source::serve(payload).await;
        let markup = live_page(&source.app(&pool)).await;
        assert!(live_markers(&markup, "toty").contains(&format!("1 {expected}")));
        let page = Html::parse_document(&markup);
        let selector = Selector::parse("#toty mark a[target=_blank]").unwrap();
        let link = page.select(&selector).next().unwrap();
        assert_eq!(link.attr("href"), Some(source.url.as_str()));
        assert_eq!(link.text().collect::<String>(), expected);
    }
    let mut payload = event.payload(true);
    payload["tournament"]["host_school"] = Value::Null;
    let source = Source::serve(payload).await;
    assert_live_import_status(&source.app(&pool), true).await;
}

async fn seed_reviewed_team_score(pool: &AnyPool, event: &LiveEvent, season: &str) {
    let team = event.team(pool).await;
    let tournament = support::tournament(pool, "Reviewed Autumn Open", event.school).await;
    sqlx::query("UPDATE core_tournament SET season=$1,date=$2 WHERE id=$3")
        .bind(season)
        .bind(format!("{season}-09-20"))
        .bind(tournament)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_toty (season,points,marker_one,marker_two,marker_three,marker_four,
        marker_five,marker_six,place,tied,tournament_one_id,team_id)
        VALUES ($1,12,12,0,0,0,0,0,1,FALSE,$2,$3)",
    )
    .bind(season)
    .bind(tournament)
    .bind(team)
    .execute(pool)
    .await
    .unwrap();
}

fn element_text(element: scraper::ElementRef<'_>) -> String {
    element
        .text()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[tokio::test]
async fn provisional_markers_sort_with_reviewed_points_and_expose_the_school_breakdown() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    seed_reviewed_team_score(&pool, &event, "2026").await;
    let mut payload = event.payload(true);
    payload["team_results"][0]["place"] = json!(1);
    let source = Source::serve(payload).await;
    let markup = live_page(&source.app(&pool)).await;
    let page = Html::parse_document(&markup);
    let cells = Selector::parse("#toty tbody tr:first-child td").unwrap();
    let points: Vec<_> = page
        .select(&cells)
        .skip(3)
        .take(3)
        .map(element_text)
        .collect();
    assert_eq!(
        points,
        [
            "26",
            "14 Coverage Live University",
            "12 Reviewed Autumn Open"
        ]
    );
    let highlights = live_markers(&markup, "toty");
    assert_eq!(highlights, ["26", "14 Coverage Live University"]);
    for selector in [
        "#toty",
        "#coty",
        "#expandAll",
        "#coty button[data-ui-collapse=coty_1]",
    ] {
        assert_eq!(
            page.select(&Selector::parse(selector).unwrap()).count(),
            1,
            "{selector}"
        );
    }
    let headings = Selector::parse("#coty th").unwrap();
    assert!(
        page.select(&headings)
            .any(|heading| element_text(heading) == "Points (Contribution)")
    );
    let names = Selector::parse("#coty_1 td.short-row b").unwrap();
    let values: Vec<_> = page.select(&names).map(element_text).collect();
    assert_eq!(values, ["Fixture Albright *", "Fixture Bell *"]);
    let sources = Selector::parse("#coty_1 td[data-coty-sources]").unwrap();
    let cells = page.select(&sources).collect::<Vec<_>>();
    assert_eq!(cells.len(), 2);
    for cell in cells {
        let events: Vec<Value> =
            serde_json::from_str(cell.attr("data-coty-sources").unwrap()).unwrap();
        assert!(events.iter().any(|item| item["live"] == true
            && item["points"] == 14.0
            && item["place"] == 1
            && item["name"] == "Coverage Live University"));
    }
}

#[tokio::test]
async fn historical_bp_qualifications_add_bonuses_without_team_placement_points() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    seed_reviewed_team_score(&pool, &event, "2025").await;
    let mut payload = event.payload(true);
    payload["tournament"]["season"] = json!(2025);
    payload["tournament"]["date"] = json!("2025-10-19");
    payload["tournament"]["tournament_type"] = json!(1);
    let source = Source::serve(payload).await;
    let app = app(black_rod::AppState::new(pool.clone(), 2025)
        .with_release_root(&support::root())
        .with_live(Live::new(None, vec![source.url.clone()]).unwrap()));
    let markup = live_page(&app).await;
    assert!(live_markers(&markup, "toty").is_empty());
    assert!(markup.contains("Reviewed Autumn Open"));
    let page = Html::parse_document(&markup);
    let school = Selector::parse("#coty tbody:first-of-type td").unwrap();
    let cells: Vec<_> = page.select(&school).take(3).map(element_text).collect();
    assert_eq!(cells, ["1", "Coverage Live University", "12"]);
    let student = Selector::parse("#coty_1 tr").unwrap();
    let names = Selector::parse("td.short-row").unwrap();
    let highlights = Selector::parse("td.short-row mark").unwrap();
    let records: Vec<_> = page
        .select(&student)
        .map(|row| {
            let values: Vec<_> = row.select(&names).map(element_text).collect();
            let marks: Vec<_> = row.select(&highlights).map(element_text).collect();
            (values, marks)
        })
        .collect();
    let expected = ["Fixture Albright *", "Fixture Bell *"];
    assert_eq!(records.len(), expected.len());
    for ((values, marks), name) in records.iter().zip(expected) {
        assert_eq!(values, &[name, "0 (6)", "Brandeis IV"]);
        assert_eq!(marks, &[name, "6", "Brandeis IV"]);
    }
}

#[tokio::test]
async fn live_club_page_displays_reviewed_contributions_without_provisional_highlights() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    sqlx::query(
        "INSERT INTO core_qual(season,debater_id,qual_type,points,place,tied)
        VALUES ('2026',$1,0,-1,-1,FALSE),('2026',$2,2,-1,-1,FALSE)",
    )
    .bind(event.debaters[0])
    .bind(event.debaters[1])
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_qualpoints (season,debater_id,points) VALUES ('2026',$1,14)")
        .bind(event.debaters[0])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_coty (season,school_id,points,place,tied) VALUES ('2026',$1,20,1,FALSE)",
    )
    .bind(event.school)
    .execute(&pool)
    .await
    .unwrap();
    let markup = live_page(&support::router(pool)).await;
    assert!(live_markers(&markup, "coty").is_empty());
    let page = Html::parse_document(&markup);
    let club = Selector::parse("#coty tbody:not([id]) tr").unwrap();
    assert_eq!(page.select(&club).count(), 1);
    let totals = Selector::parse("#coty tbody:not([id]) td:nth-child(3)").unwrap();
    assert_eq!(
        page.select(&totals).next().map(element_text).as_deref(),
        Some("20")
    );
    let rows = Selector::parse("#coty_1 tr").unwrap();
    let cells = Selector::parse("td.short-row").unwrap();
    let records: Vec<Vec<_>> = page
        .select(&rows)
        .map(|row| row.select(&cells).map(element_text).collect())
        .collect();
    assert_eq!(
        records,
        [
            ["Fixture Albright *", "14 (20)", ""],
            ["Fixture Bell *", "0 (0)", "Yale IV"],
        ]
    );
}

#[tokio::test]
async fn live_standings_use_known_profiles_when_the_feed_supplies_other_names_and_schools() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    let [first, second] = event.debaters;
    let mut payload = event.payload(true);
    payload["team_results"][0]["team"]["name"] = json!("Unreviewed Team Nickname");
    let people = payload["team_results"][0]["team"]["debaters"]
        .as_array_mut()
        .unwrap();
    for person in people.iter_mut() {
        person["school"] = json!({"apda_id":9999,"name":"Misleading school"});
    }
    people[0]["apda_id"] = json!(first.to_string());
    payload["speaker_results"][0]["debater"] =
        payload["team_results"][0]["team"]["debaters"][0].clone();

    for (temporary, synthetic) in [(false, false), (true, false), (false, true)] {
        sqlx::query("UPDATE core_debater SET school_id=NULL,temporary=$1,synthetic=$2 WHERE id=$3")
            .bind(temporary)
            .bind(synthetic)
            .bind(first)
            .execute(&pool)
            .await
            .unwrap();
        let source = Source::serve(payload.clone()).await;
        let markup = live_page(&source.app(&pool)).await;
        for board in ["toty", "soty"] {
            assert!(
                live_markers(&markup, board).is_empty(),
                "{board}, temporary={temporary}, synthetic={synthetic}"
            );
        }
        let page = Html::parse_document(&markup);
        let names = Selector::parse("#coty_1 tr td.short-row a").unwrap();
        let records: Vec<_> = page.select(&names).map(element_text).collect();
        assert_eq!(records, ["Fixture Bell"]);
    }

    sqlx::query("UPDATE core_debater SET first_name='Alexandra',last_name='Uy-Tioco',school_id=$1,temporary=TRUE,synthetic=FALSE WHERE id=$2")
        .bind(event.school).bind(first).execute(&pool).await.unwrap();
    sqlx::query("UPDATE core_debater SET first_name='Grace',last_name='Lyles' WHERE id=$1")
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    let source = Source::serve(payload).await;
    let markup = live_page(&source.app(&pool)).await;
    assert!(markup.contains("Coverage Live University UL"));
    assert!(markup.contains("Alexandra Uy-Tioco and Grace Lyles"));
    assert!(!markup.contains("Unreviewed Team Nickname"));
    assert!(!markup.contains("Misleading school"));
    let page = Html::parse_document(&markup);
    let club = Selector::parse("#coty tbody:not([id]) td:nth-child(2)").unwrap();
    assert_eq!(
        page.select(&club).next().map(element_text).as_deref(),
        Some("Coverage Live University")
    );

    let mut unrecognized = event.payload(true);
    unrecognized["team_results"][0]["team"] = json!({
        "name":"Feed Team Nickname",
        "debaters":[
            {"apda_id":101,"name":"Ada A","school":{"apda_id":event.school}},
            {"apda_id":102,"name":"Bea B","school":{"apda_id":event.school}},
        ],
    });
    let unrecognized = Source::serve(unrecognized).await;
    let markup = live_page(&unrecognized.app(&pool)).await;
    assert!(markup.contains("Coverage Live University AB"));
    assert!(markup.contains("Ada A and Bea B"));
    assert!(!markup.contains("Feed Team Nickname"));
    assert!(
        live_markers(&markup, "toty")
            .iter()
            .any(|marker| marker == "4.5")
    );
}

#[tokio::test]
async fn live_awards_honor_school_eligibility_for_reviewed_and_feed_provided_profiles() {
    let (_directory, pool) = support::empty_sqlite().await;
    let event = LiveEvent::new(&pool).await;
    for eligible in [false, true] {
        sqlx::query("UPDATE core_school SET included_in_oty=$1 WHERE id=$2")
            .bind(eligible)
            .bind(event.school)
            .execute(&pool)
            .await
            .unwrap();
        for known in [false, true] {
            let mut payload = event.payload(true);
            let roster = payload["team_results"][0]["team"]["debaters"]
                .as_array_mut()
                .unwrap();
            for (person, name) in roster.iter_mut().zip(["Feed First", "Feed Second"]) {
                person["name"] = json!(name);
                person["school"] = if known {
                    json!({"apda_id":9999,"name":"Misleading eligible school"})
                } else {
                    json!({"apda_id":event.school,"name":"Feed school label"})
                };
                if !known {
                    person["apda_id"] = Value::Null;
                }
            }
            payload["speaker_results"][0]["debater"] =
                payload["team_results"][0]["team"]["debaters"][0].clone();
            for division in ["varsity", "novice"] {
                payload["speaker_results"][0]["division"] = json!(division);
                let source = Source::serve(payload.clone()).await;
                let markup = live_page(&source.app(&pool)).await;
                for (board, awarded) in [
                    ("toty", eligible),
                    ("coty", eligible),
                    ("soty", eligible && division == "varsity"),
                    ("noty", false),
                ] {
                    assert_eq!(
                        !live_markers(&markup, board).is_empty(),
                        awarded,
                        "{board}, eligible={eligible}, known={known}, {division}"
                    );
                }
                if eligible && division == "varsity" {
                    let page = Html::parse_document(&markup);
                    let school = Selector::parse("#soty tbody td:nth-child(3)").unwrap();
                    assert_eq!(
                        page.select(&school).next().map(element_text).as_deref(),
                        Some("Coverage Live University")
                    );
                }
            }
        }
    }
}
