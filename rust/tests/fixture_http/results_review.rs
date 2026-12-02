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

    let pending = ImportSource::serve(json!({
        "schema_version":1,"tournament":{"name":"Pending Import"},"import_ready":false,
        "varsity_team_placements":[],"novice_team_placements":[],"non_placing_teams":[],
        "varsity_speaker_awards":[],"novice_speaker_awards":[],"new_schools":[],"new_debater_data":[],"debater_counts":{},
    })).await;
    let external = browser
        .submit(
            &app,
            SETUP,
            &[("tournament", &event), ("api_url", &pending.address)],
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
async fn result_review_reconciles_school_and_debater_ids_before_importing_awards_and_rounds() {
    let (_directory, pool) = support::empty_sqlite().await;
    let administrator = support::create_staff(&pool).await;
    sqlx::query("INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,is_active,is_staff,is_superuser,can_view_private_videos)
        SELECT 'second-admin',password,'second-admin@example.invalid','','',date_joined,TRUE,TRUE,TRUE,FALSE FROM core_user WHERE id=$1")
        .bind(administrator).execute(&pool).await.unwrap();
    let campus = school(&pool, "Existing Campus").await;
    let known = profile(&pool, "Existing Speaker", campus, Some("2025")).await;
    let event = tournament(&pool, "MIT-Tab Review Invitational", campus).await;
    let other_event = tournament(&pool, "Unrelated Invitational", campus).await;
    let source = ImportSource::serve(json!({
        "schema_version":1,"tournament":{"name":"Results from MIT-Tab"},"import_ready":true,
        "new_schools":["Source Campus"],
        "new_debater_data":[{"id":11,"name":"Incoming Speaker","school_id":-1,"school_name":"Source Campus"}],
        "varsity_team_placements":[[{"id":11},{"apda_id":known}]],"novice_team_placements":[],"non_placing_teams":[],
        "varsity_speaker_awards":[{"id":11}],"novice_speaker_awards":[],"debater_counts":{"teams":24,"novice":12},
        "bundle":{
            "schema_version":1,"source":"mit_tab_black_rod_bundle",
            "schools":[{"id":1,"name":"Source Campus"}],
            "debaters":[{"id":11,"name":"Incoming Speaker","school_id":1},{"id":22,"apda_id":known,"name":"Existing Speaker"}],
            "rounds":[{"import_key":"review-fixture-1","round_number":1,"stage":"prelim","victor":1,
                "gov":{"debater_ids":[11],"source_names":["Incoming Speaker"]},
                "opp":{"debater_ids":[22],"source_names":["Existing Speaker"]}}],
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

    let preview = browser.get(&app, review_url).await;
    assert_eq!(preview.0, StatusCode::OK, "{}", preview.2);
    assert!(preview.2.contains("Incoming Speaker"));
    assert_eq!(source.request_count(), 1);
    let provisional_person = field(&preview.2, "debaters-0-id");
    let provisional_school = field(&preview.2, "schools-0-id");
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
    let again = browser.get(&app, review_url).await;
    assert_eq!(again.0, StatusCode::OK);
    assert_eq!(field(&again.2, "debaters-0-id"), provisional_person);

    let campus_id = campus.to_string();
    let known_id = known.to_string();
    let mut fields = BTreeMap::from([
        ("tournament", event_id.as_str()),
        ("api_url", source.address.as_str()),
        ("review", token.as_str()),
        ("schools-TOTAL_FORMS", "1"),
        ("schools-INITIAL_FORMS", "1"),
        ("schools-0-id", provisional_school.as_str()),
        ("schools-0-name", "Existing Campus"),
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
    assert_eq!(counts, (24, 12));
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

    let manual = browser
        .get(&app, &format!("{ENTRY}?tournament={event}"))
        .await;
    assert_eq!(manual.0, StatusCode::OK);
    assert_eq!(
        field(&manual.2, "varsity_speakers-0-speaker"),
        provisional_person
    );

    source.available.store(false, Ordering::Relaxed);
    let cached = browser.get(&app, entry_url).await;
    assert_eq!(cached.0, StatusCode::FOUND);
    let new_review = query(cached.1[header::LOCATION].to_str().unwrap());
    assert_eq!(new_review["tournament"], event_id);
    assert_ne!(&new_review["review"], token);
    assert_eq!(source.request_count(), 2);
}
