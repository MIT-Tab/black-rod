use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use axum::{
    Json, Router,
    http::{StatusCode, header},
    routing::get,
};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use tokio::{net::TcpListener, task::JoinHandle};
use url::Url;

use crate::support::{self, Browser, profile, school, tournament};

const ENTRY: &str = "/core/tournaments/data_entry";
const SETUP: &str = "/core/tournaments/data_entry/setup";

struct ImportSource {
    address: String,
    requests: Arc<AtomicUsize>,
    available: Arc<AtomicBool>,
    server: JoinHandle<()>,
}

impl ImportSource {
    async fn serve(snapshot: Value) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&requests);
        let available = Arc::new(AtomicBool::new(true));
        let responds = Arc::clone(&available);
        let router = Router::new().route(
            "/api/import-results",
            get(move || async move {
                observed.fetch_add(1, Ordering::Relaxed);
                let status = if responds.load(Ordering::Relaxed) {
                    StatusCode::OK
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                };
                (status, Json(snapshot))
            }),
        );
        let server = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
        Self {
            address,
            requests,
            available,
            server,
        }
    }

    fn request_count(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }
}

impl Drop for ImportSource {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn query(location: &str) -> HashMap<String, String> {
    Url::parse("http://127.0.0.1")
        .unwrap()
        .join(location)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

fn field(markup: &str, name: &str) -> String {
    let page = Html::parse_document(markup);
    let element = Selector::parse(&format!(
        "input[name='{name}'],select[name='{name}'] option[selected]"
    ))
    .unwrap();
    page.select(&element)
        .next()
        .unwrap_or_else(|| panic!("Missing {name}"))
        .attr("value")
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn result_setup_validates_the_url_without_fetching_and_adds_the_requested_form() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Result Entry Campus").await;
    let event = tournament(&pool, "Manual Result Entry", campus)
        .await
        .to_string();
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let setup = browser
        .get(&app, &format!("{SETUP}?tournament={event}"))
        .await;
    assert_eq!(setup.0, StatusCode::OK);
    assert!(setup.2.contains("Manual Result Entry"));
    assert_eq!(field(&setup.2, "tournament"), event);
    assert_eq!(browser.get(&app, SETUP).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        browser
            .get(&app, &format!("{SETUP}?tournament=9999"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    let invalid = browser
        .submit(
            &app,
            SETUP,
            &[("tournament", &event), ("api_url", "not a url")],
        )
        .await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(invalid.2.contains("Enter a valid URL."));
    let manual = browser.submit(&app, SETUP, &[("tournament", &event)]).await;
    assert_eq!(manual.0, StatusCode::FOUND);
    assert_eq!(
        manual.1[header::LOCATION],
        format!("{ENTRY}?tournament={event}")
    );
    let legacy_fields = browser
        .submit(
            &app,
            SETUP,
            &[
                ("tournament", &event),
                ("api_url", ""),
                ("import_varsity_teams", "on"),
            ],
        )
        .await;
    assert_eq!(legacy_fields.0, StatusCode::FOUND);
    assert_eq!(
        legacy_fields.1[header::LOCATION],
        manual.1[header::LOCATION]
    );

    let pending = ImportSource::serve(json!({
        "schema_version":1,"tournament":{"name":"Pending Import"},"import_ready":false,
        "varsity_team_placements":[],"novice_team_placements":[],"non_placing_teams":[],
        "varsity_speaker_awards":[],"novice_speaker_awards":[],"new_schools":[],"new_debater_data":[],"debater_counts":{},
    })).await;
    let external = browser
        .submit(
            &app,
            SETUP,
            &[
                ("tournament", &event),
                ("api_url", &pending.address),
                ("import_varsity_teams", "on"),
                ("import_counts", "on"),
            ],
        )
        .await;
    assert_eq!(external.0, StatusCode::FOUND);
    let location = external.1[header::LOCATION].to_str().unwrap();
    let parameters = query(location);
    assert_eq!(parameters["tournament"], event);
    assert_eq!(parameters["api_url"], format!("{}/", pending.address));
    assert_eq!(parameters["import_varsity_teams"], "1");
    assert_eq!(parameters["import_counts"], "1");
    assert_eq!(pending.request_count(), 0);
    let review = browser.get(&app, location).await;
    assert_eq!(review.0, StatusCode::BAD_REQUEST);
    assert!(review.2.contains("results are not available yet"));
    assert_eq!(pending.request_count(), 1);

    let fragment = "/core/tournaments/get_new_form";
    for (kind, index, order, element) in [
        ("team", 0, "1", "debater_two"),
        ("speaker", 2, "3", "speaker"),
    ] {
        let page = browser
            .get(
                &app,
                &format!("{fragment}?form_index={index}&form_type={kind}"),
            )
            .await;
        assert_eq!(page.0, StatusCode::OK);
        let payload: Value = serde_json::from_str(&page.2).unwrap();
        let html = payload["html"].as_str().unwrap();
        let prefix = if kind == "team" { "2" } else { "3" };
        assert_eq!(field(html, &format!("{prefix}-{index}-ORDER")), order);
        assert!(html.contains(&format!("{prefix}-{index}-{element}")));
    }
    assert_eq!(
        browser.submit(&app, fragment, &[]).await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn import_discovery_is_superuser_only_and_opens_cached_results_when_source_is_offline() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let staff = support::create_user(&pool, "ordinary-staff").await;
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(staff)
        .execute(&pool)
        .await
        .unwrap();
    let host = school(&pool, "Discovery Fixture University").await;
    let source = ImportSource::serve(json!({
        "schema_version":1,"import_ready":true,
        "tournament":{"name":"Cached Discovery Open","date":"2026-10-24","season":"2026",
            "tournament_type":0,"host_school":{"apda_id":host,"name":"Discovery Fixture University"}},
        "new_schools":[],"new_debater_data":[],
        "varsity_team_placements":[],"novice_team_placements":[],"non_placing_teams":[],
        "varsity_speaker_awards":[],"novice_speaker_awards":[],"debater_counts":{"teams":32},
        "bundle":{"rounds":[]}
    })).await;
    let state = support::state(pool.clone())
        .with_live(black_rod::Live::new(None, vec![source.address.clone()]).unwrap());
    state
        .run_command("cache_mittab_results", &[])
        .await
        .unwrap();
    assert_eq!(source.request_count(), 1);
    source.available.store(false, Ordering::Relaxed);
    let app = black_rod::app(state);
    let page = "/core/tournaments/import/";
    assert_eq!(
        support::send(&app, "GET", page, &[], "").await.0,
        StatusCode::FOUND
    );
    let (ordinary, _) = Browser::signin_as(&app, "ordinary-staff", false, "/").await;
    assert_eq!(ordinary.get(&app, page).await.0, StatusCode::FORBIDDEN);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (status, _, contents) = admin.get(&app, page).await;
    assert_eq!(status, StatusCode::OK);
    assert!(contents.contains("Cached Discovery Open"));
    let source_key = field(&contents, "source");
    let selected = admin.submit(&app, page, &[("source", &source_key)]).await;
    assert_eq!(selected.0, StatusCode::FOUND);
    let target = selected.1[header::LOCATION].to_str().unwrap();
    let parameters = query(target);
    assert!(!parameters["review"].is_empty());
    let event: i64 = parameters["tournament"].parse().unwrap();
    let stored: (i64, String, String) = sqlx::query_as(
        "SELECT CAST(host_id AS BIGINT),CAST(date AS TEXT),season FROM core_tournament WHERE id=$1",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, (host, "2026-10-24".into(), "2026".into()));
    assert_eq!(source.request_count(), 2);
    assert_eq!(admin.get(&app, target).await.0, StatusCode::OK);
    assert_eq!(source.request_count(), 2);
}

#[tokio::test]
async fn an_import_from_a_co_host_opens_the_existing_tournament() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let main = school(&pool, "Import Main Host").await;
    let partner = school(&pool, "Import Partner Host").await;
    let event = tournament(&pool, "Joint Import Open", main).await;
    sqlx::query("UPDATE core_tournament SET date='2026-10-19',season='2026' WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_tournament_co_hosts (tournament_id,school_id) VALUES ($1,$2)")
        .bind(event)
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();
    let source = ImportSource::serve(json!({
        "schema_version":1,"import_ready":true,
        "tournament":{"name":"Joint Import Open","date":"2026-10-24","season":"2026",
            "tournament_type":0,"host_school":{"apda_id":partner,"name":"Import Partner Host"}},
        "new_schools":[],"new_debater_data":[],
        "varsity_team_placements":[],"novice_team_placements":[],"non_placing_teams":[],
        "varsity_speaker_awards":[],"novice_speaker_awards":[],"debater_counts":{"teams":32},
        "bundle":{"rounds":[]}
    }))
    .await;
    let state = support::state(pool.clone())
        .with_live(black_rod::Live::new(None, vec![source.address.clone()]).unwrap());
    state
        .run_command("cache_mittab_results", &[])
        .await
        .unwrap();
    let app = black_rod::app(state);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let page = "/core/tournaments/import/";
    let contents = admin.get(&app, page).await.2;
    let source_key = field(&contents, "source");
    let selected = admin.submit(&app, page, &[("source", &source_key)]).await;
    assert_eq!(selected.0, StatusCode::FOUND);
    let parameters = query(selected.1[header::LOCATION].to_str().unwrap());
    assert_eq!(parameters["tournament"], event.to_string());
    let tournaments: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM core_tournament")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(tournaments, 1);
}

#[tokio::test]
async fn result_entry_prefills_all_five_panels_and_preserves_historical_awards() {
    for (season, current) in [("2019", true), ("2018", false)] {
        let (_directory, pool) = support::empty_sqlite().await;
        support::create_staff(&pool).await;
        let host = school(&pool, "Stored Results University").await;
        let event = tournament(&pool, "Stored Results Open", host).await;
        sqlx::query(
            "UPDATE core_tournament SET season=$1,date=$2,noty=TRUE,
            num_novice_debaters=24,qual=TRUE WHERE id=$3",
        )
        .bind(season)
        .bind(format!("{season}-10-12"))
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
        let varsity = profile(&pool, "Varsity One", host, Some(season)).await;
        let varsity_second = profile(&pool, "Varsity Two", host, Some(season)).await;
        let novice = profile(&pool, "Novice One", host, Some(season)).await;
        let novice_second = profile(&pool, "Novice Two", host, Some(season)).await;
        let former = profile(&pool, "Former Qualifier", host, Some(season)).await;
        sqlx::query("UPDATE core_debater SET status=0 WHERE id IN ($1,$2)")
            .bind(novice)
            .bind(novice_second)
            .execute(&pool)
            .await
            .unwrap();
        let mut teams = Vec::new();
        for (name, first, second, division, place, ghost) in [
            ("Varsity Team", varsity, varsity_second, 1, 4, true),
            ("Novice Team", novice, novice_second, 0, 1, false),
            ("Unplaced Team", varsity, novice, 1, -1, false),
        ] {
            let team: i64 = sqlx::query_scalar(
                "INSERT INTO core_team (name,short_name,synthetic)
                 VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)",
            )
            .bind(name)
            .fetch_one(&pool)
            .await
            .unwrap();
            teams.push(team);
            sqlx::query(
                "INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)",
            )
            .bind(team)
            .bind(first)
            .bind(second)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO core_teamresult
                (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
                VALUES ($1,$2,$3,$4,$5,TRUE)",
            )
            .bind(event)
            .bind(team)
            .bind(division)
            .bind(place)
            .bind(ghost)
            .execute(&pool)
            .await
            .unwrap();
        }
        let hidden_team_result: i64 = sqlx::query_scalar(
            "INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id)
             SELECT id,$1 FROM core_teamresult WHERE tournament_id=$2 AND team_id=$3
             RETURNING CAST(teamresult_id AS BIGINT)",
        )
        .bind(varsity)
        .bind(event)
        .bind(teams[0])
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO core_speakerresult
            (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES ($1,$2,1,3,TRUE,TRUE,TRUE),($1,$3,0,1,FALSE,TRUE,FALSE)",
        )
        .bind(event)
        .bind(varsity)
        .bind(novice)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO core_qual (season,qual_type,debater_id,tournament_id,points,place,tied)
            VALUES ($1,0,$2,$3,12,1,FALSE)",
        )
        .bind(season)
        .bind(former)
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO core_toty
            (team_id,season,points,marker_one,marker_two,marker_three,marker_four,marker_five,marker_six,place,tied)
            VALUES ($1,$2,99,99,0,0,0,0,0,1,FALSE)")
            .bind(teams[0]).bind(season).execute(&pool).await.unwrap();
        for (table, person) in [("core_soty", varsity), ("core_noty", novice)] {
            sqlx::query(sqlx::AssertSqlSafe(format!("INSERT INTO {table}
                 (debater_id,season,points,marker_one,marker_two,marker_three,marker_four,marker_five,marker_six,place,tied)
                 VALUES ($1,$2,99,99,0,0,0,0,0,1,FALSE)")))
                .bind(person).bind(season).execute(&pool).await.unwrap();
        }
        let app = black_rod::app(
            black_rod::AppState::new(pool.clone(), 2019)
                .with_session_secret(support::SECRET.to_owned()),
        );
        let (admin, _) = Browser::signin(&app, false, "/").await;
        let (status, _, markup) = admin
            .get(&app, &format!("{ENTRY}?tournament={event}"))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(markup.contains("Stored Results Open"));
        let mut fields = vec![("tournament".to_owned(), event.to_string())];
        for (tab, first, second) in [
            ("varsity_teams", varsity, Some(varsity_second)),
            ("novice_teams", novice, Some(novice_second)),
            ("unplaced_teams", varsity, Some(novice)),
            ("varsity_speakers", varsity, None),
            ("novice_speakers", novice, None),
        ] {
            let first_key = if second.is_some() {
                "debater_one"
            } else {
                "speaker"
            };
            assert_eq!(field(&markup, &format!("{tab}-INITIAL_FORMS")), "1");
            let key = format!("{tab}-0-{first_key}");
            assert_eq!(field(&markup, &key), first.to_string());
            fields.extend([
                (format!("{tab}-TOTAL_FORMS"), "1".into()),
                (format!("{tab}-INITIAL_FORMS"), "1".into()),
                (format!("{tab}-0-ORDER"), "1".into()),
                (format!("{tab}-0-counts_for_points"), "on".into()),
                (key, first.to_string()),
            ]);
            if let Some(second) = second {
                let key = format!("{tab}-0-debater_two");
                assert_eq!(field(&markup, &key), second.to_string());
                fields.push((key, second.to_string()));
            }
        }
        let page = Html::parse_document(&markup);
        for name in [
            "varsity_speakers-0-tie",
            "varsity_teams-0-ghost_points",
            "varsity_speakers-0-counts_for_points",
        ] {
            let selector = Selector::parse(&format!("input[name='{name}'][checked]")).unwrap();
            assert!(page.select(&selector).next().is_some(), "{name}");
        }
        fields.push(("varsity_speakers-0-tie".to_owned(), "on".into()));
        let fields = fields
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>();
        let (status, headers, body) = admin.submit(&app, ENTRY, &fields).await;
        assert_eq!(status, StatusCode::FOUND, "{season}: {body}");
        assert_eq!(
            headers[header::LOCATION],
            format!("/core/tournaments/{event}")
        );
        let teams_saved: Vec<(i64, i64, i64)> = sqlx::query_as(
            "SELECT CAST(team_id AS BIGINT),CAST(type_of_place AS BIGINT),CAST(place AS BIGINT)
             FROM core_teamresult WHERE tournament_id=$1 ORDER BY team_id",
        )
        .bind(event)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            teams_saved,
            [(teams[0], 1, 1), (teams[1], 0, 1), (teams[2], 1, -1)]
        );
        let saved_visibility: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT CAST(h.teamresult_id AS BIGINT),CAST(h.debater_id AS BIGINT)
             FROM core_teamresult_hidden_from_debaters h
             JOIN core_teamresult r ON r.id=h.teamresult_id
             WHERE r.tournament_id=$1 AND r.team_id=$2",
        )
        .bind(event)
        .bind(teams[0])
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(saved_visibility.len(), 1);
        assert_ne!(saved_visibility[0].0, hidden_team_result);
        assert_eq!(saved_visibility[0].1, varsity);
        let hidden_speakers: Vec<i64> = sqlx::query_scalar(
            "SELECT CAST(debater_id AS BIGINT) FROM core_speakerresult
             WHERE tournament_id=$1 AND hidden_from_profile",
        )
        .bind(event)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(hidden_speakers, [varsity]);
        let speakers_saved: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT CAST(debater_id AS BIGINT),CAST(type_of_place AS BIGINT),CAST(place AS BIGINT),
                    CAST(CASE WHEN tie THEN 1 ELSE 0 END AS BIGINT)
             FROM core_speakerresult WHERE tournament_id=$1 ORDER BY debater_id",
        )
        .bind(event)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(speakers_saved, [(varsity, 1, 1, 1), (novice, 0, 1, 0)]);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM core_qual WHERE debater_id=$1 AND tournament_id=$2"
            )
            .bind(former)
            .bind(event)
            .fetch_one(&pool)
            .await
            .unwrap(),
            0
        );
        let ranking_points = || {
            sqlx::query_as::<_, (f64,f64,f64)>(
            "SELECT (SELECT CAST(points AS DOUBLE PRECISION) FROM core_toty WHERE team_id=$1 AND season=$4),
                    (SELECT CAST(points AS DOUBLE PRECISION) FROM core_soty WHERE debater_id=$2 AND season=$4),
                    (SELECT CAST(points AS DOUBLE PRECISION) FROM core_noty WHERE debater_id=$3 AND season=$4)",
        ).bind(teams[0]).bind(varsity).bind(novice).bind(season).fetch_one(&pool)
        };
        let points = ranking_points().await.unwrap();
        if current {
            for value in [points.0, points.1, points.2] {
                assert!(value > 0.0 && value < 99.0, "{points:?}");
            }
            let club: f64 = sqlx::query_scalar(
                "SELECT CAST(points AS DOUBLE PRECISION) FROM core_coty WHERE school_id=$1 AND season=$2",
            ).bind(host).bind(season).fetch_one(&pool).await.unwrap();
            assert!(club > 0.0, "{club}");
            sqlx::query("DELETE FROM core_teamresult_hidden_from_debaters WHERE teamresult_id=$1")
                .bind(saved_visibility[0].0)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query(
                "UPDATE core_speakerresult SET hidden_from_profile=FALSE
                         WHERE tournament_id=$1 AND debater_id=$2",
            )
            .bind(event)
            .bind(varsity)
            .execute(&pool)
            .await
            .unwrap();
            let (status, _, body) = admin.submit(&app, ENTRY, &fields).await;
            assert_eq!(status, StatusCode::FOUND, "{body}");
            assert_eq!(ranking_points().await.unwrap(), points);
        } else {
            assert_eq!(points, (99.0, 99.0, 99.0));
        }
    }
}

#[tokio::test]
async fn result_review_resolves_historical_school_aliases_and_discards_only_selected_rows() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Canonical Campus").await;
    let older = profile(&pool, "Historical Speaker", campus, Some("2018")).await;
    let opponent = profile(&pool, "Current Opponent", campus, Some("2025")).await;
    let namesakes = [
        profile(&pool, "Unmatched Registration", campus, Some("1999")).await,
        profile(&pool, "Typed Newcomer", campus, Some("1999")).await,
    ];
    sqlx::query("UPDATE core_debater SET recovered=TRUE WHERE id IN ($1,$2)")
        .bind(namesakes[0])
        .bind(namesakes[1])
        .execute(&pool)
        .await
        .unwrap();
    let unrelated_school = school(&pool, "Unrelated Temporary School").await;
    let unrelated_person = profile(&pool, "Unrelated Temporary", unrelated_school, None).await;
    sqlx::query("UPDATE core_school SET temporary=TRUE WHERE id=$1")
        .bind(unrelated_school)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET temporary=TRUE WHERE id=$1")
        .bind(unrelated_person)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_schoollookup (server_name,school_id) VALUES ('Historical Campus',$1)",
    )
    .bind(campus)
    .execute(&pool)
    .await
    .unwrap();
    let event = tournament(&pool, "Staged Identity Open", campus).await;
    let event_id = event.to_string();
    let source = ImportSource::serve(json!({
        "schema_version":1,"tournament":{"name":"Staged Identity Open"},"import_ready":true,
        "new_schools":["Canonical Campus","New Source School","Discarded Source School"],
        "new_debater_data":[
            {"id":41,"name":"Historical Speaker","school_id":-1,"school_name":"Historical Campus"},
            {"id":42,"name":"New Partner","school_id":-1,"school_name":"New Source School"},
            {"id":43,"name":"Unknown Affiliation","school_id":-1,"school_name":"Unlisted"},
            {"id":44,"name":"Discarded Debater","school_id":-1,"school_name":"Discarded Source School"},
            {"id":46,"name":"Unmatched Registration","school_id":campus},
        ],
        "varsity_team_placements":[[{"id":41},{"id":42}]],
        "varsity_speaker_awards":[{"debater_id":41}],
        "novice_team_placements":[],"novice_speaker_awards":[{"debater_id":46}],"non_placing_teams":[],"debater_counts":{},
        "bundle":{
            "schema_version":1,"source":"mit_tab_black_rod_bundle","schools":[],
            "debaters":[{"id":41,"name":"Historical Speaker"},{"id":45,"name":"Current Opponent","apda_id":opponent}],
            "rounds":[{
                "import_key":"staged-review-ballot","round_number":1,"stage":"prelim","victor":1,
                "gov":{"debater_ids":[41],"source_names":["Historical Speaker"]},
                "opp":{"debater_ids":[45],"source_names":["Current Opponent"]},
            }],
        },
    })).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let setup = admin
        .submit(
            &app,
            SETUP,
            &[("tournament", &event_id), ("api_url", &source.address)],
        )
        .await;
    assert_eq!(setup.0, StatusCode::FOUND);
    let opened = admin
        .get(&app, setup.1[header::LOCATION].to_str().unwrap())
        .await;
    assert_eq!(opened.0, StatusCode::FOUND, "{}", opened.2);
    let review = opened.1[header::LOCATION].to_str().unwrap();
    let (status, _, page) = admin.get(&app, review).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(field(&page, "schools-INITIAL_FORMS"), "2");
    assert_eq!(field(&page, "debaters-INITIAL_FORMS"), "4");
    assert_eq!(
        field(&page, "varsity_teams-0-debater_one"),
        older.to_string()
    );
    assert_eq!(
        field(&page, "varsity_speakers-0-speaker"),
        older.to_string()
    );
    let staged: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT CAST(id AS BIGINT),first_name,CAST(school_id AS BIGINT)
         FROM core_debater WHERE temporary AND id<>$1 ORDER BY id",
    )
    .bind(unrelated_person)
    .fetch_all(&pool)
    .await
    .unwrap();
    let [
        (partner, new_name, Some(new_school)),
        (unknown, unknown_name, None),
        (discarded, discarded_name, Some(discarded_school)),
        (unmatched, unmatched_name, Some(unmatched_school)),
    ] = staged.as_slice()
    else {
        panic!("unexpected staged debaters: {staged:?}");
    };
    assert_eq!(
        (
            new_name.as_str(),
            unknown_name.as_str(),
            discarded_name.as_str(),
            unmatched_name.as_str()
        ),
        ("New", "Unknown", "Discarded", "Unmatched")
    );
    assert_eq!(*unmatched_school, campus);
    assert_eq!(
        field(&page, "varsity_teams-0-debater_two"),
        partner.to_string()
    );
    assert_eq!(
        field(&page, "novice_speakers-0-speaker"),
        unmatched.to_string()
    );
    let reopened = admin.get(&app, review).await;
    assert_eq!(
        field(&reopened.2, "varsity_teams-0-debater_two"),
        partner.to_string()
    );
    assert_eq!(source.request_count(), 1);

    let token = &query(review)["review"];
    let mut fields = BTreeMap::from([
        ("tournament".to_owned(), event_id),
        ("api_url".into(), source.address.clone()),
        ("review".into(), token.clone()),
        ("schools-0-id".into(), new_school.to_string()),
        ("schools-0-name".into(), "Confirmed Source School".into()),
        ("schools-1-id".into(), discarded_school.to_string()),
        ("schools-1-DELETE".into(), "on".into()),
        ("debaters-0-id".into(), partner.to_string()),
        ("debaters-0-first_name".into(), "New".into()),
        ("debaters-0-last_name".into(), "Partner".into()),
        ("debaters-0-school".into(), new_school.to_string()),
        ("debaters-1-id".into(), unknown.to_string()),
        ("debaters-1-DELETE".into(), "on".into()),
        ("debaters-2-id".into(), discarded.to_string()),
        ("debaters-2-DELETE".into(), "on".into()),
        ("debaters-3-id".into(), unmatched.to_string()),
        ("debaters-3-first_name".into(), "Unmatched".into()),
        ("debaters-3-last_name".into(), "Registration".into()),
        ("debaters-3-school".into(), campus.to_string()),
        ("debaters-3-existing_debater".into(), opponent.to_string()),
        ("debaters-4-first_name".into(), "Typed".into()),
        ("debaters-4-last_name".into(), "Newcomer".into()),
        ("debaters-4-school".into(), campus.to_string()),
        ("varsity_teams-0-debater_one".into(), older.to_string()),
        ("varsity_teams-0-debater_two".into(), partner.to_string()),
        ("varsity_speakers-0-speaker".into(), older.to_string()),
        ("varsity_speakers-0-tie".into(), "on".into()),
        ("novice_speakers-0-speaker".into(), unmatched.to_string()),
    ]);
    for (tab, count) in [
        ("schools", "2"),
        ("debaters", "4"),
        ("varsity_teams", "1"),
        ("varsity_speakers", "1"),
        ("novice_teams", "0"),
        ("novice_speakers", "1"),
        ("unplaced_teams", "0"),
    ] {
        for form in ["TOTAL_FORMS", "INITIAL_FORMS"] {
            fields.insert(format!("{tab}-{form}"), count.into());
        }
    }
    fields.insert("debaters-TOTAL_FORMS".into(), "5".into());
    let inputs = fields
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect::<Vec<_>>();
    let saved = admin.submit(&app, ENTRY, &inputs).await;
    assert_eq!(saved.0, StatusCode::FOUND, "{}", saved.2);
    assert_eq!(source.request_count(), 1);
    let schools: Vec<(i64, String, i64, i64)> = sqlx::query_as(
        "SELECT CAST(id AS BIGINT),name,CAST(temporary AS BIGINT),CAST(included_in_oty AS BIGINT)
         FROM core_school ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        schools,
        [
            (campus, "Canonical Campus".into(), 0, 1),
            (unrelated_school, "Unrelated Temporary School".into(), 1, 1),
            (*new_school, "Confirmed Source School".into(), 0, 0),
        ]
    );
    let typed: i64 = sqlx::query_scalar(
        "SELECT CAST(id AS BIGINT) FROM core_debater WHERE last_name='Newcomer' AND NOT recovered",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    // Matched from the tab file or typed in by hand, a person this import creates starts as a novice.
    let created: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT CAST(id AS BIGINT),CAST(first_season=latest_season AS BIGINT),CAST(status AS BIGINT)
         FROM core_debater WHERE id IN ($1,$2) ORDER BY id",
    )
    .bind(*partner)
    .bind(typed)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(created, [(*partner, 1, 0), (typed, 1, 0)]);
    let people: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT CAST(id AS BIGINT),CAST(temporary AS BIGINT) FROM core_debater ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        people,
        [
            (older, 0),
            (opponent, 0),
            (namesakes[0], 0),
            (namesakes[1], 0),
            (unrelated_person, 1),
            (*partner, 0),
            (typed, 0),
        ]
    );
    let tied_winner: i64 = sqlx::query_scalar(
        "SELECT CAST(debater_id AS BIGINT) FROM core_speakerresult WHERE tournament_id=$1 AND tie",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tied_winner, older);
    let novice: i64 = sqlx::query_scalar(
        "SELECT CAST(debater_id AS BIGINT) FROM core_speakerresult WHERE tournament_id=$1 AND type_of_place=0",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(novice, opponent);
}

#[tokio::test]
async fn result_review_reconciles_school_and_debater_ids_before_importing_awards_and_rounds() {
    for roster_size in [None, Some(0), Some(1)] {
        review_corrected_result(roster_size).await;
    }
}

async fn review_corrected_result(roster_size: Option<usize>) {
    let (_directory, pool) = support::empty_sqlite().await;
    let administrator = support::create_staff(&pool).await;
    sqlx::query("INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,is_active,is_staff,is_superuser,can_view_private_videos)
        SELECT 'second-admin',password,'second-admin@example.invalid','','',date_joined,TRUE,TRUE,TRUE,FALSE FROM core_user WHERE id=$1")
        .bind(administrator).execute(&pool).await.unwrap();
    let campus = school(&pool, "Existing Campus").await;
    let known = profile(&pool, "Existing Speaker", campus, Some("2025")).await;
    let opponent = profile(&pool, "Known Opponent", campus, Some("2025")).await;
    let partner = profile(&pool, "Known Partner", campus, Some("2025")).await;
    let event = tournament(&pool, "MIT-Tab Review Invitational", campus).await;
    school(&pool, "").await;
    sqlx::query("UPDATE core_tournament SET num_teams=32,num_novice_debaters=16 WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    let other_event = tournament(&pool, "Unrelated Invitational", campus).await;
    let recorded_round = json!({
        "import_key":"review-fixture-1","round_number":1,"stage":"prelim","victor":1,
        "gov":{"debater_ids":[11,22],"source_names":["Incoming Speaker","Existing Speaker"]},
        "opp":{"debater_ids":[33,44],"source_names":["Known Opponent","Known Partner"]},
        "judges":[{"original_name":"Fixture Chair","is_chair":true}]
    });
    let mut rounds = vec![recorded_round.clone()];
    if let Some(size) = roster_size {
        let mut extra = recorded_round;
        extra["import_key"] = json!("review-fixture-27");
        extra["round_number"] = json!(27);
        for field in ["debater_ids", "source_names"] {
            extra["gov"][field].as_array_mut().unwrap().truncate(size);
        }
        rounds.insert(0, extra);
    }
    let source = ImportSource::serve(json!({
        "schema_version":1,"tournament":{"name":"Results from MIT-Tab"},"import_ready":true,
        "new_schools":["Source Campus","Existing Campus"],
        "new_debater_data":[
            {"id":11,"name":"Incoming Speaker","school_id":-1,"school_name":"Source Campus"},
            {"debater_id":"22","name":"Existing Speaker","school_id":campus},
            {"debater_id":91,"name":"   ","school_id":campus},
        ],
        "varsity_team_placements":[
            [{"debater_id":11},{"apda_id":known,"tournament_id":11}],
            [{"debater_id":22},{"apda_id":999999}],
            [{"debater_id":22}],
        ],
        "novice_team_placements":[],"non_placing_teams":[],
        "varsity_speaker_awards":[{"apda_id":-1,"tournament_id":"11"},null,{"tournament_id":404}],
        "novice_speaker_awards":[],
        "debater_counts":if roster_size == Some(1) {
            json!({"teams":-24,"novice":-12})
        } else {
            json!({"teams":24,"novice":12})
        },
        "bundle":{
            "schema_version":1,"source":"mit_tab_black_rod_bundle",
            "schools":[{"id":1,"name":"Source Campus"}],
            "debaters":[{"id":11,"name":"Incoming Speaker","school_id":1},{"id":22,"apda_id":known,"name":"Existing Speaker"},
                        {"id":33,"apda_id":opponent,"name":"Known Opponent"},{"id":44,"apda_id":partner,"name":"Known Partner"}],
            "rounds":rounds,
        },
    })).await;
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let (second_admin, _) = Browser::signin_as(&app, "second-admin", false, "/").await;
    let event_id = event.to_string();
    let setup = browser
        .submit(
            &app,
            SETUP,
            &[("tournament", &event_id), ("api_url", &source.address)],
        )
        .await;
    assert_eq!(setup.0, StatusCode::FOUND);
    let entry_url = setup.1[header::LOCATION].to_str().unwrap();
    let unreviewed = browser
        .submit(
            &app,
            ENTRY,
            &[("tournament", &event_id), ("api_url", &source.address)],
        )
        .await;
    assert_eq!(unreviewed.0, StatusCode::BAD_REQUEST);
    assert!(unreviewed.2.contains("Open a new import review"));
    assert_eq!(source.request_count(), 0);
    let review = browser.get(&app, entry_url).await;
    assert_eq!(review.0, StatusCode::FOUND, "{}", review.2);
    assert_eq!(source.request_count(), 1);
    let review_url = review.1[header::LOCATION].to_str().unwrap();
    let parameters = query(review_url);
    let token = &parameters["review"];
    assert_eq!(
        second_admin.get(&app, review_url).await.0,
        StatusCode::BAD_REQUEST
    );
    let wrong_event = review_url.replace(
        &format!("tournament={event}&"),
        &format!("tournament={other_event}&"),
    );
    assert_ne!(wrong_event, review_url);
    assert_eq!(
        browser.get(&app, &wrong_event).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        browser
            .get(&app, &review_url.replace(token, "invalid"))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    source.available.store(false, Ordering::Relaxed);
    let preview = browser.get(&app, review_url).await;
    assert_eq!(preview.0, StatusCode::OK, "{}", preview.2);
    assert!(preview.2.contains("Incoming Speaker"));
    assert_eq!(source.request_count(), 1);
    let provisional_person = field(&preview.2, "debaters-0-id");
    let provisional_school = field(&preview.2, "schools-0-id");
    assert_eq!(field(&preview.2, "schools-INITIAL_FORMS"), "1");
    assert_eq!(field(&preview.2, "debaters-INITIAL_FORMS"), "1");
    assert_eq!(field(&preview.2, "varsity_teams-INITIAL_FORMS"), "1");
    assert_eq!(field(&preview.2, "varsity_speakers-INITIAL_FORMS"), "1");
    let preview_html = Html::parse_document(&preview.2);
    for panel in ["varsity_teams", "varsity_speakers"] {
        let points = Selector::parse(&format!(
            "input[name='{panel}-0-counts_for_points'][checked]"
        ))
        .unwrap();
        assert!(preview_html.select(&points).next().is_some());
        assert_eq!(field(&preview.2, &format!("{panel}-0-ORDER")), "1");
    }
    assert_eq!(
        field(&preview.2, "varsity_teams-0-debater_one"),
        provisional_person
    );
    assert_eq!(
        field(&preview.2, "varsity_teams-0-debater_two"),
        known.to_string()
    );
    let pending = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT (SELECT COUNT(*) FROM core_school WHERE temporary),
                (SELECT COUNT(*) FROM core_debater WHERE temporary),
                (SELECT COUNT(*) FROM core_teamresult)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending, (1, 1, 0));
    let source_lookup: i64 = sqlx::query_scalar(
        "SELECT CAST(school_id AS BIGINT) FROM core_schoollookup WHERE server_name='Source Campus'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(source_lookup.to_string(), provisional_school);
    let again = browser.get(&app, review_url).await;
    assert_eq!(again.0, StatusCode::OK);
    assert_eq!(field(&again.2, "debaters-0-id"), provisional_person);

    let campus_id = campus.to_string();
    let known_id = known.to_string();
    let mut fields = BTreeMap::from([
        ("tournament", event_id.as_str()),
        ("api_url", source.address.as_str()),
        ("review", token.as_str()),
        ("schools-TOTAL_FORMS", "3"),
        ("schools-INITIAL_FORMS", "1"),
        ("schools-0-id", provisional_school.as_str()),
        ("schools-0-name", "Existing Campus"),
        ("schools-1-name", ""),
        ("schools-1-included_in_oty", "on"),
        ("schools-2-name", ""),
        ("schools-2-server_name", "School from Server Name"),
        ("schools-2-included_in_oty", "on"),
        ("debaters-TOTAL_FORMS", "1"),
        ("debaters-INITIAL_FORMS", "1"),
        ("debaters-0-id", provisional_person.as_str()),
        ("debaters-0-first_name", "Confirmed"),
        ("debaters-0-last_name", "Speaker"),
        ("debaters-0-school", provisional_school.as_str()),
        ("varsity_teams-TOTAL_FORMS", "1"),
        ("varsity_teams-INITIAL_FORMS", "1"),
        ("varsity_teams-0-debater_one", provisional_person.as_str()),
        ("varsity_teams-0-debater_two", known_id.as_str()),
        ("varsity_teams-0-counts_for_points", "on"),
        ("varsity_speakers-TOTAL_FORMS", "1"),
        ("varsity_speakers-INITIAL_FORMS", "1"),
        ("varsity_speakers-0-speaker", provisional_person.as_str()),
        ("varsity_speakers-0-counts_for_points", "on"),
        ("novice_teams-TOTAL_FORMS", "0"),
        ("novice_teams-INITIAL_FORMS", "0"),
        ("novice_speakers-TOTAL_FORMS", "0"),
        ("novice_speakers-INITIAL_FORMS", "0"),
        ("unplaced_teams-TOTAL_FORMS", "0"),
        ("unplaced_teams-INITIAL_FORMS", "0"),
    ]);
    let invalid_fields = fields
        .iter()
        .map(|(&key, &value)| (key, value))
        .collect::<Vec<_>>();
    let missing_management = invalid_fields
        .iter()
        .copied()
        .filter(|(name, _)| !name.starts_with("schools-") && !name.starts_with("debaters-"))
        .collect::<Vec<_>>();
    let missing = browser.submit(&app, ENTRY, &missing_management).await;
    assert_eq!(missing.0, StatusCode::OK);
    assert!(
        missing
            .2
            .contains("Form data is incomplete or invalid. Reload the page and try again.")
    );
    let invalid = browser.submit(&app, ENTRY, &invalid_fields).await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(invalid.2.contains("School with this Name already exists."));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_round")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    fields.insert("schools-0-existing_school", campus_id.as_str());
    let accepted_fields = fields.into_iter().collect::<Vec<_>>();
    let saved = browser.submit(&app, ENTRY, &accepted_fields).await;
    assert_eq!(saved.0, StatusCode::FOUND);
    assert_eq!(
        saved.1[header::LOCATION],
        format!("/core/tournaments/{event}")
    );
    let counts: (i64, i64) = sqlx::query_as("SELECT CAST(num_teams AS BIGINT),CAST(num_novice_debaters AS BIGINT) FROM core_tournament WHERE id=$1")
        .bind(event).fetch_one(&pool).await.unwrap();
    assert_eq!(
        counts,
        if roster_size == Some(1) {
            (32, 16)
        } else {
            (24, 12)
        }
    );
    let saved_schools: Vec<(String, String)> = sqlx::query_as(
        "SELECT name,short_name FROM core_school
         WHERE name IN ('','School from Server Name') ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        saved_schools,
        [
            (String::new(), String::new()),
            (
                "School from Server Name".into(),
                "School from Server Name".into()
            )
        ]
    );
    let person = sqlx::query_as::<_, (String, String, i64, i64)>("SELECT first_name,last_name,CAST(school_id AS BIGINT),CAST(CASE WHEN temporary THEN 1 ELSE 0 END AS BIGINT) FROM core_debater WHERE id=$1")
        .bind(provisional_person.parse::<i64>().unwrap()).fetch_one(&pool).await.unwrap();
    assert_eq!(person, ("Confirmed".into(), "Speaker".into(), campus, 0));
    let recorded: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_teamresult WHERE tournament_id=$1),
                (SELECT COUNT(*) FROM core_speakerresult WHERE tournament_id=$1 AND debater_id=$2),
                (SELECT COUNT(*) FROM core_round WHERE tournament_id=$1 AND import_key='review-fixture-1'),
                (SELECT COUNT(*) FROM core_tournamentimport WHERE tournament_id=$1 AND original_file_name='api-bundle.json'),
                (SELECT COUNT(*) FROM core_school WHERE temporary)",
    ).bind(event).bind(provisional_person.parse::<i64>().unwrap()).fetch_one(&pool).await.unwrap();
    assert_eq!(recorded, (1, 1, 1, 1, 0));
    assert_eq!(source.request_count(), 1);
    let person_id: i64 = provisional_person.parse().unwrap();
    let normal_roster: Vec<i64> = sqlx::query_scalar(
        "SELECT CAST(m.debater_id AS BIGINT) FROM core_round r
         JOIN core_team_debaters m ON r.gov_id=m.team_id
         WHERE r.tournament_id=$1 AND r.import_key='review-fixture-1' ORDER BY m.debater_id",
    )
    .bind(event)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(normal_roster, [known, person_id]);
    let extra = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT CAST(r.gov_id AS BIGINT),CAST(m.gov_2_alias_id AS BIGINT)
         FROM core_round r JOIN core_importedroundmetadata m ON m.round_id=r.id
         WHERE r.tournament_id=$1 AND r.import_key='review-fixture-27'",
    )
    .bind(event)
    .fetch_optional(&pool)
    .await
    .unwrap();
    if roster_size == Some(1) {
        let (team, second_alias) = extra.unwrap();
        assert_eq!(second_alias, None);
        let roster: Vec<i64> = sqlx::query_scalar(
            "SELECT CAST(debater_id AS BIGINT) FROM core_team_debaters WHERE team_id=$1",
        )
        .bind(team)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(roster, [person_id]);
    } else {
        assert_eq!(extra, None);
    }
    let detail = saved.1[header::LOCATION].to_str().unwrap();
    let message = support::cookie(&saved.1, "messages");
    if roster_size == Some(0) {
        let (message, _) = message.expect("an incomplete roster should produce a warning");
        let cookies = format!("{}; messages={message}", browser.cookie);
        let (status, _, page) =
            support::send(&app, "GET", detail, &[("cookie", &cookies)], "").await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Skipped 1 round with incomplete rosters."));
        assert!(page.contains("review-fixture-27"));
        assert!(page.contains("the export lists 0."));
    } else {
        assert!(message.is_none());
        assert_eq!(browser.get(&app, detail).await.0, StatusCode::OK);
    }

    let manual = browser
        .get(&app, &format!("{ENTRY}?tournament={event}"))
        .await;
    assert_eq!(manual.0, StatusCode::OK);
    assert_eq!(
        field(&manual.2, "varsity_speakers-0-speaker"),
        provisional_person
    );

    let cached = browser.get(&app, entry_url).await;
    assert_eq!(cached.0, StatusCode::FOUND);
    let new_review = query(cached.1[header::LOCATION].to_str().unwrap());
    assert_eq!(new_review["tournament"], event_id);
    assert_ne!(&new_review["review"], token);
    assert_eq!(source.request_count(), 2);
}
