use axum::{Router, http::StatusCode};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

const ENTRY: &str = "/core/tournaments/data_entry";
const BP_TYPES: [(i64, &str); 6] = [
    (1, "Brandeis IV"),
    (2, "Yale IV"),
    (3, "NorthAms"),
    (5, "Worlds"),
    (6, "NAUDC"),
    (16, "USUDC"),
];

pub(super) async fn event(
    pool: &AnyPool,
    campus: i64,
    name: &str,
    kind: i64,
    season: i32,
    month: u32,
) -> i64 {
    let id = tournament(pool, name, campus).await;
    sqlx::query("UPDATE core_tournament SET qual_type=$1,qual=$2,season=$3,date=$4,autoqual_bar=$5 WHERE id=$6")
        .bind(kind)
        .bind(kind == 0)
        .bind(season.to_string())
        .bind(format!("{season}-{month:02}-01"))
        .bind(i64::from(kind != 0))
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn admin(pool: &AnyPool, season: i32) -> (Router, Browser) {
    support::create_staff(pool).await;
    let app = black_rod::app(
        black_rod::AppState::new(pool.clone(), season)
            .with_release_root(&support::root())
            .with_session_secret(support::SECRET.to_owned()),
    );
    let (browser, _) = Browser::signin(&app, false, "/").await;
    (app, browser)
}

pub(super) async fn club_points(pool: &AnyPool, campus: i64, season: &str) -> f64 {
    sqlx::query_scalar(
        "SELECT CAST(COALESCE(SUM(points),0) AS DOUBLE PRECISION) FROM core_coty
         WHERE school_id=$1 AND season=$2",
    )
    .bind(campus)
    .bind(season)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub(super) async fn qualifications(
    pool: &AnyPool,
    person: i64,
    season: &str,
) -> Vec<(i64, Option<i64>)> {
    sqlx::query_as(
        "SELECT CAST(qual_type AS BIGINT),CAST(tournament_id AS BIGINT) FROM core_qual
         WHERE debater_id=$1 AND season=$2 ORDER BY qual_type",
    )
    .bind(person)
    .bind(season)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn enter(
    app: &Router,
    browser: &Browser,
    tournament: i64,
    recipients: &[i64],
    result: Option<(i64, i64, i64)>,
) -> (StatusCode, String) {
    let tournament = tournament.to_string();
    let recipient_ids: Vec<_> = recipients.iter().map(i64::to_string).collect();
    let mut fields = vec![
        ("tournament", tournament.as_str()),
        (
            "varsity_teams-TOTAL_FORMS",
            if result.is_some() { "1" } else { "0" },
        ),
        ("varsity_teams-INITIAL_FORMS", "0"),
        ("varsity_speakers-TOTAL_FORMS", "0"),
        ("varsity_speakers-INITIAL_FORMS", "0"),
        ("novice_teams-TOTAL_FORMS", "0"),
        ("novice_teams-INITIAL_FORMS", "0"),
        ("novice_speakers-TOTAL_FORMS", "0"),
        ("novice_speakers-INITIAL_FORMS", "0"),
        ("unplaced_teams-TOTAL_FORMS", "0"),
        ("unplaced_teams-INITIAL_FORMS", "0"),
    ];
    fields.extend(
        recipient_ids
            .iter()
            .map(|id| ("autoqual_debaters", id.as_str())),
    );
    let result_fields = result
        .map(|(first, second, place)| [first.to_string(), second.to_string(), place.to_string()]);
    if let Some([first, second, place]) = result_fields.as_ref() {
        fields.extend([
            ("varsity_teams-0-debater_one", first.as_str()),
            ("varsity_teams-0-debater_two", second.as_str()),
            ("varsity_teams-0-ORDER", place.as_str()),
            ("varsity_teams-0-counts_for_points", "on"),
        ]);
    }
    let (status, _, body) = browser.submit(app, ENTRY, &fields).await;
    (status, body)
}

pub(super) async fn save(
    app: &Router,
    browser: &Browser,
    event: i64,
    recipients: &[i64],
    result: Option<(i64, i64, i64)>,
) {
    let (status, body) = enter(app, browser, event, recipients, result).await;
    assert_eq!(
        status,
        StatusCode::FOUND,
        "Could not save tournament {event}: {body}"
    );
}

pub(super) async fn rebuild(app: &Router, browser: &Browser, season: &str, award: &str) {
    let (status, _, body) = browser
        .submit(
            app,
            "/core/rankings-recompute/",
            &[("season", season), ("ranking_type", award)],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["success"],
        true
    );
}

async fn get_json(app: &Router, path: &str) -> Value {
    let (status, _, body) =
        support::send(app, "GET", path, &[("accept", "application/json")], "").await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

pub(super) async fn manual_sources(pool: &AnyPool, person: i64) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT CAST(tournament_id AS BIGINT) FROM core_tournamentautoqual WHERE debater_id=$1 ORDER BY tournament_id",
    )
    .bind(person)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn assert_no_team_placements(pool: &AnyPool) {
    assert_eq!(
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM core_team),(SELECT COUNT(*) FROM core_teamresult)"
        )
        .fetch_one(pool)
        .await
        .unwrap(),
        (0, 0)
    );
}

#[tokio::test]
async fn individual_bp_qualifications_use_the_season_bonus_rule_on_save_and_rebuild() {
    for (year, expected_points) in [(2025, 6.0), (2026, 0.0), (2027, 0.0)] {
        let (_directory, pool) = support::empty_sqlite().await;
        let (app, browser) = admin(&pool, year).await;
        let season = year.to_string();
        for (kind, name) in BP_TYPES {
            let campus = school(&pool, &format!("{name} University")).await;
            let person = profile(&pool, "Individual Recipient", campus, Some(&season)).await;
            let event = event(&pool, campus, name, kind, year, 9).await;
            let verify = async || {
                assert_eq!(
                    qualifications(&pool, person, &season).await,
                    [(kind, Some(event))]
                );
                assert_eq!(manual_sources(&pool, person).await, [event]);
                assert_eq!(
                    club_points(&pool, campus, &season).await,
                    expected_points,
                    "{name} {season}"
                );
                let detail = get_json(
                    &app,
                    &format!("/api/schools/{campus}/detail/?season={year}"),
                )
                .await;
                let rows = detail["season_summary"]["coty_breakdown"]
                    .as_array()
                    .unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0]["debater"]["id"], person);
                assert_eq!(rows[0]["qualled"], true);
                assert_eq!(rows[0]["contribution"].as_f64(), Some(expected_points));
            };
            for _ in 0..2 {
                save(&app, &browser, event, &[person], None).await;
                verify().await;
            }
            for _ in 0..2 {
                rebuild(&app, &browser, &season, "coty").await;
                verify().await;
            }
            let path = format!("/core/tournaments/?season={year}");
            let (status, _, list) = support::send(&app, "GET", &path, &[], "").await;
            assert_eq!(status, StatusCode::OK, "{path}");
            let directory = Html::parse_document(&list);
            let links = Selector::parse("table tbody a").unwrap();
            let detail_url = format!("/core/tournaments/{event}");
            assert!(
                directory.select(&links).any(|link| {
                    link.attr("href") == Some(detail_url.as_str())
                        && link.text().collect::<String>().trim() == name
                }),
                "{name} {season}"
            );
        }
        assert_no_team_placements(&pool).await;
    }
}

#[tokio::test]
async fn bp_team_placements_qualify_without_a_current_season_club_bonus() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Placement University").await;
    let away = school(&pool, "Partner University").await;
    let (app, browser) = admin(&pool, 2026).await;
    for (kind, name) in BP_TYPES.into_iter().filter(|(kind, _)| *kind != 16) {
        let person = profile(&pool, "Winning Debater", campus, Some("2026")).await;
        let partner = profile(&pool, "Winning Partner", away, Some("2026")).await;
        let event = event(&pool, campus, name, kind, 2026, 9).await;
        save(&app, &browser, event, &[], Some((person, partner, 1))).await;
        assert_eq!(
            qualifications(&pool, person, "2026").await,
            [(kind, Some(event))]
        );
        assert!(manual_sources(&pool, person).await.is_empty());
        assert_eq!(club_points(&pool, campus, "2026").await, 0.0, "{name}");
    }
}

#[tokio::test]
async fn regular_qualification_adds_one_bonus_and_can_leave_a_bp_qualification_behind() {
    for bp_first in [true, false] {
        for rebuild_after_save in [true, false] {
            let (_directory, pool) = support::empty_sqlite().await;
            let campus = school(&pool, "Autoqual University").await;
            let away = school(&pool, "Partner University").await;
            let person = profile(&pool, "Individual Recipient", campus, Some("2026")).await;
            let partner = profile(&pool, "Regular Partner", away, Some("2026")).await;
            let bp = event(&pool, campus, "Yale IV", 2, 2026, 9).await;
            let regular = event(&pool, campus, "Regular Invitational", 0, 2026, 10).await;
            let (app, browser) = admin(&pool, 2026).await;
            let save_regular = async |place| {
                save(&app, &browser, regular, &[], Some((person, partner, place))).await;
                if rebuild_after_save {
                    rebuild(&app, &browser, "2026", "coty").await;
                }
            };
            if bp_first {
                save(&app, &browser, bp, &[person], None).await;
            }
            save_regular(4).await;
            assert_eq!(club_points(&pool, campus, "2026").await, 4.5);
            save_regular(1).await;
            if !bp_first {
                save(&app, &browser, bp, &[person], None).await;
            }
            if rebuild_after_save {
                rebuild(&app, &browser, "2026", "coty").await;
            }
            assert_eq!(
                qualifications(&pool, person, "2026").await,
                [(0, None), (2, Some(bp))]
            );
            assert_eq!(club_points(&pool, campus, "2026").await, 20.0);
            save_regular(4).await;
            assert_eq!(qualifications(&pool, person, "2026").await, [(2, Some(bp))]);
            assert_eq!(club_points(&pool, campus, "2026").await, 4.5);
        }
    }
}

#[tokio::test]
async fn result_entry_keeps_the_remaining_source_of_an_individual_qualification() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Autoqual University").await;
    let person = profile(&pool, "Individual Recipient", campus, Some("2026")).await;
    let first = event(
        &pool,
        campus,
        "First Gender Minority Invitational",
        10,
        2026,
        9,
    )
    .await;
    let second = event(
        &pool,
        campus,
        "Second Gender Minority Invitational",
        10,
        2026,
        10,
    )
    .await;
    let (app, browser) = admin(&pool, 2026).await;
    for event in [first, second] {
        save(&app, &browser, event, &[person], None).await;
    }
    assert_eq!(manual_sources(&pool, person).await, [first, second]);
    assert_eq!(
        qualifications(&pool, person, "2026").await,
        [(10, Some(first))]
    );
    assert_eq!(club_points(&pool, campus, "2026").await, 6.0);
    save(&app, &browser, first, &[], None).await;
    assert_eq!(manual_sources(&pool, person).await, [second]);
    assert_eq!(
        qualifications(&pool, person, "2026").await,
        [(10, Some(second))]
    );
    assert_eq!(club_points(&pool, campus, "2026").await, 6.0);
    save(&app, &browser, second, &[], None).await;
    assert!(manual_sources(&pool, person).await.is_empty());
    assert!(qualifications(&pool, person, "2026").await.is_empty());
    assert_eq!(club_points(&pool, campus, "2026").await, 0.0);
    assert_no_team_placements(&pool).await;
}

#[tokio::test]
async fn result_entry_displays_individual_recipients_and_rejects_invalid_entries() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Autoqual University").await;
    let person = profile(&pool, "Individual Recipient", campus, Some("2026")).await;
    let regular = event(&pool, campus, "Regular Invitational", 0, 2026, 9).await;
    let bp = event(&pool, campus, "USUDC", 16, 2026, 10).await;
    let (app, browser) = admin(&pool, 2026).await;

    for (event, recipient, error) in [
        (
            regular,
            person,
            "Choose an autoqual tournament type before entering recipients.",
        ),
        (bp, 99999, "Select a valid choice."),
    ] {
        let (status, markup) = enter(&app, &browser, event, &[recipient], None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(markup.contains(error));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_tournamentautoqual")
                .fetch_one(&pool)
                .await
                .unwrap(),
            0
        );
        assert!(qualifications(&pool, person, "2026").await.is_empty());
    }
    save(&app, &browser, bp, &[person], None).await;
    assert_eq!(manual_sources(&pool, person).await, [bp]);
    assert_eq!(
        qualifications(&pool, person, "2026").await,
        [(16, Some(bp))]
    );
    assert_eq!(club_points(&pool, campus, "2026").await, 0.0);
    let entry = format!("{ENTRY}?tournament={bp}");
    let (status, _, markup) = browser.get(&app, &entry).await;
    assert_eq!(status, StatusCode::OK);
    assert!(markup.contains("Individual autoqual recipients"));
    assert!(markup.contains("No team or placement is recorded"));
    let html = Html::parse_document(&markup);
    let selected = Selector::parse("select[name=autoqual_debaters] option[selected]").unwrap();
    let option = html.select(&selected).next().unwrap();
    assert_eq!(
        option.attr("value").unwrap().parse::<i64>().unwrap(),
        person
    );
    assert!(
        option
            .text()
            .collect::<String>()
            .contains("Individual Recipient")
    );
    let (status, _, detail) =
        support::send(&app, "GET", &format!("/core/tournaments/{bp}"), &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(detail.contains("Individual Autoqual Recipients"));
    assert!(detail.contains("Individual Recipient"));

    save(&app, &browser, bp, &[], None).await;
    assert!(manual_sources(&pool, person).await.is_empty());
    assert!(qualifications(&pool, person, "2026").await.is_empty());
    assert_no_team_placements(&pool).await;
}

#[tokio::test]
async fn club_popup_includes_every_scoring_result_and_only_the_contributors_visible_events() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Club University").await;
    let away = school(&pool, "Partner University").await;
    let person = profile(&pool, "First Contributor", campus, Some("2026")).await;
    let partner = profile(&pool, "Other Contributor", away, Some("2026")).await;
    let (app, browser) = admin(&pool, 2026).await;
    let bp = event(&pool, campus, "Yale IV", 2, 2026, 9).await;
    save(&app, &browser, bp, &[person], None).await;
    let qual = event(&pool, campus, "Regional Open", 4, 2026, 9).await;
    save(&app, &browser, qual, &[person], None).await;
    for index in 1..=6 {
        let title = format!(r#"Open "{index}" & Invitational"#);
        let open = event(&pool, campus, &title, 0, 2026, 10).await;
        save(&app, &browser, open, &[], Some((person, partner, 1))).await;
        if index == 1 {
            sqlx::query(
                "INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id)
                SELECT id, $1 FROM core_teamresult WHERE tournament_id=$2",
            )
            .bind(person)
            .bind(open)
            .execute(&pool)
            .await
            .unwrap();
        }
    }

    let (status, _, page) = browser.get(&app, "/?season=2026&default=coty").await;
    assert_eq!(status, StatusCode::OK);
    let markup = Html::parse_document(&page);
    let events = |id| {
        let selector = Selector::parse(&format!(
            "#coty [data-coty-sources] a[href*='/debaters/{id}?']"
        ))
        .unwrap();
        let link = markup.select(&selector).next().unwrap();
        let data = link
            .ancestors()
            .filter_map(scraper::ElementRef::wrap)
            .find_map(|node| node.attr("data-coty-sources"))
            .unwrap();
        serde_json::from_str::<Vec<Value>>(data).unwrap()
    };
    let sources = events(person);
    let labels = sources
        .iter()
        .filter_map(|source| source["qualification"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(labels, ["Yale IV", "Expansion"]);
    assert_eq!(
        sources
            .iter()
            .filter(|source| source["points"] == 14.0)
            .count(),
        5
    );
    assert!(
        !sources
            .iter()
            .any(|source| source["name"] == r#"Open "1" & Invitational"#)
    );
    let other = events(partner);
    assert_eq!(other.len(), 6);
    assert!(
        other
            .iter()
            .any(|source| source["name"] == r#"Open "1" & Invitational"#)
    );
    assert!(
        other
            .iter()
            .all(|source| source["place"] == 1 && source["points"] == 14.0)
    );
}

#[tokio::test]
async fn club_replay_places_the_bonus_on_the_later_regular_qualification() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Replay University").await;
    let away = school(&pool, "Partner University").await;
    let person = profile(&pool, "Individual Recipient", campus, Some("2026")).await;
    let partner = profile(&pool, "Regular Partner", away, Some("2026")).await;
    let bp = event(&pool, campus, "Yale IV", 2, 2026, 9).await;
    let regular = event(&pool, campus, "Regular Invitational", 0, 2026, 10).await;
    let (app, browser) = admin(&pool, 2026).await;
    save(&app, &browser, bp, &[person], None).await;
    save(&app, &browser, regular, &[], Some((person, partner, 1))).await;

    let replay = get_json(&app, "/api/standings/replay/?season=2026&board=coty").await;
    assert_eq!(
        replay["timeline_dates"],
        json!(["2026-09-01", "2026-10-01"])
    );
    let row = replay["standings"]["coty"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["school"]["id"] == campus)
        .unwrap();
    assert_eq!(row["points"].as_f64(), Some(20.0));
    let markers = row["all_markers"].as_array().unwrap();
    assert_eq!(markers.len(), 3);
    let manual = &markers[0];
    assert_eq!(manual["marker_type"], "autoqual");
    assert_eq!(manual["points"].as_f64(), Some(0.0));
    assert_eq!(manual["qualification"]["type"], 2);
    assert_eq!(manual["earned_on"], "2026-09-01");
    assert_eq!(manual["tournament"]["id"], bp);
    assert!(manual.get("place").unwrap().is_null());
    assert!(manual.get("result_id").unwrap().is_null());
    let bonus = markers
        .iter()
        .find(|marker| marker["marker_type"] == "qual_bonus")
        .unwrap();
    assert_eq!(bonus["points"].as_f64(), Some(6.0));
    assert_eq!(bonus["earned_on"], "2026-10-01");
    assert_eq!(bonus["tournament"]["id"], regular);
    assert_eq!(bonus["qualification"]["type"], 0);
}

#[tokio::test]
async fn rebuilding_the_current_club_board_corrects_an_old_bp_bonus_without_changing_previous_seasons()
 {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Autoqual University").await;
    let away = school(&pool, "Partner University").await;
    let person = profile(&pool, "Individual Recipient", campus, Some("2026")).await;
    let partner = profile(&pool, "Regular Partner", away, Some("2026")).await;
    let bp = event(&pool, campus, "Yale IV", 2, 2026, 9).await;
    let regular = event(&pool, campus, "Regular Invitational", 0, 2026, 10).await;
    let (app, browser) = admin(&pool, 2026).await;
    save(&app, &browser, bp, &[person], None).await;
    save(&app, &browser, regular, &[], Some((person, partner, 2))).await;
    sqlx::query("UPDATE core_coty SET points=16 WHERE school_id=$1 AND season='2026'")
        .bind(campus)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_coty (school_id,season,points,place,tied) VALUES ($1,'2025',16,1,FALSE)",
    )
    .bind(campus)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_qualpoints (debater_id,season,points) VALUES ($1,'2025',10)")
        .bind(person)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_qual (debater_id,season,qual_type,points,place,tied) VALUES ($1,'2025',2,-1,-1,FALSE)").bind(person).execute(&pool).await.unwrap();

    rebuild(&app, &browser, "2026", "coty").await;
    assert_eq!(club_points(&pool, campus, "2025").await, 16.0);
    assert_eq!(club_points(&pool, campus, "2026").await, 10.0);
    assert_eq!(qualifications(&pool, person, "2025").await, [(2, None)]);
    assert_eq!(qualifications(&pool, person, "2026").await, [(2, Some(bp))]);
}

#[tokio::test]
async fn historical_qualifications_show_the_event_and_preserve_the_original_bonus() {
    let (_directory, pool) = support::empty_sqlite().await;
    let (app, browser) = admin(&pool, 2026).await;
    let mut cases = Vec::new();
    for (index, (name, slot, label, filter)) in [
        ("HWS USUDC", 1, "USUDC", 16),
        ("Dartmouth USUDC", 2, "USUDC", 16),
        ("Penn IV", 2, "Penn IV", -1),
        ("Yale IV", 2, "Yale IV", 2),
        ("Brandeis IV", 1, "Brandeis IV", 1),
        ("College NAUDC", 3, "NAUDC", 6),
    ]
    .into_iter()
    .enumerate()
    {
        let campus = school(&pool, &format!("Campus {index}")).await;
        let person = profile(&pool, "Alex Speaker", campus, Some("2025")).await;
        let id = event(&pool, campus, name, slot, 2025, 9).await;
        save(&app, &browser, id, &[person], None).await;
        cases.push((campus, person, id, name, slot, label, filter));
    }
    let (_, _, page) = browser.get(&app, "/?season=2025&default=coty").await;
    let markup = Html::parse_document(&page);
    let replay = get_json(&app, "/api/standings/replay/?season=2025&board=coty").await;
    for (campus, person, id, name, slot, label, filter) in &cases {
        let path = format!("/api/schools/{campus}/detail/?season=2025");
        let summary = &get_json(&app, &path).await["season_summary"]["coty_breakdown"][0];
        assert_eq!(summary["auto_quals"], *label, "{name}");
        assert_eq!(summary["contribution"].as_f64(), Some(6.0));
        assert_eq!(
            qualifications(&pool, *person, "2025").await,
            [(*slot, Some(*id))]
        );
        let target = Selector::parse(&format!(
            "[data-coty-sources]:has(a[href*='/debaters/{person}?'])"
        ))
        .unwrap();
        let data = markup
            .select(&target)
            .next()
            .unwrap()
            .attr("data-coty-sources")
            .unwrap();
        let source = &serde_json::from_str::<Value>(data).unwrap()[0];
        assert_eq!(source["qualification"], *label);
        assert_eq!(source["name"], *name);
        let standing = replay["standings"]["coty"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["school"]["id"] == *campus)
            .unwrap();
        let marker = &standing["all_markers"][0];
        assert_eq!(marker["qualification"]["label"], *label);
        assert_eq!(marker["qualification"]["type"], *slot);
        assert_eq!(marker["points"].as_f64(), Some(6.0));
        let url = format!("/core/tournaments/?season=2025&qual_type={filter}");
        let (status, _, body) = browser.get(&app, &url).await;
        assert_eq!(status, StatusCode::OK);
        let directory = Html::parse_document(&body);
        let links = Selector::parse("table tbody a").unwrap();
        for (_, _, other, _, _, _, group) in &cases {
            let href = format!("/core/tournaments/{other}");
            assert_eq!(
                directory
                    .select(&links)
                    .any(|a| a.attr("href") == Some(href.as_str())),
                filter == group,
                "{url} {href}"
            );
        }
    }
}

#[tokio::test]
async fn speaker_placements_are_distinct_from_autoquals_on_event_and_debater_pages() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Example University").await;
    let person = profile(&pool, "Morgan Stone", campus, Some("2025")).await;
    let partner = profile(&pool, "Riley Lane", campus, Some("2025")).await;
    let (app, browser) = admin(&pool, 2025).await;
    let bp = event(&pool, campus, "HWS USUDC", 1, 2025, 9).await;
    sqlx::query("UPDATE core_tournament SET toty=FALSE, soty=FALSE, num_teams=-1, num_novice_debaters=-1 WHERE id=$1")
        .bind(bp).execute(&pool).await.unwrap();
    save(&app, &browser, bp, &[], Some((person, partner, 1))).await;
    assert_eq!(qualifications(&pool, person, "2025").await, [(1, Some(bp))]);
    let regular = event(&pool, campus, "Regional Open", 0, 2025, 10).await;
    for id in [bp, regular] {
        sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile) VALUES ($1,$2,1,1,FALSE,$3,FALSE)")
            .bind(person).bind(id).bind(id==regular).execute(&pool).await.unwrap();
        let url = format!("/core/tournaments/{id}");
        let (status, _, body) = support::send(&app, "GET", &url, &[], "").await;
        assert_eq!(status, StatusCode::OK);
        let doc = Html::parse_document(&body);
        let facts = doc
            .select(&Selector::parse(".event-facts").unwrap())
            .next()
            .unwrap()
            .text()
            .collect::<String>();
        assert_eq!(facts.contains("No APDA points"), id == bp, "{facts}");
        let link = doc
            .select(&Selector::parse("#varsity_speakers tbody a").unwrap())
            .next()
            .unwrap()
            .attr("href")
            .unwrap();
        let suffix = if id == bp { "?season=2025" } else { "" };
        assert_eq!(link, format!("/core/debaters/{person}{suffix}"));
        if id == bp {
            assert!(facts.contains("2 automatic bids to Nationals"), "{facts}");
            assert!(!facts.contains("-1"));
            assert_eq!(facts.matches("Not recorded").count(), 2);
        }
    }
    let url = format!("/core/debaters/{person}?season=2025");
    let (status, _, body) = support::send(&app, "GET", &url, &[], "").await;
    assert_eq!(status, StatusCode::OK);
    let doc = Html::parse_document(&body);
    let entries = doc
        .select(&Selector::parse(".recorded-rounds tr").unwrap())
        .map(|r| r.text().collect::<String>())
        .collect::<Vec<_>>();
    let notices = entries
        .iter()
        .filter(|s| s.contains("No APDA points"))
        .collect::<Vec<_>>();
    assert_eq!(notices.len(), 1, "{entries:?}");
    assert!(notices[0].contains("Speaker Award"));
    assert_eq!(club_points(&pool, campus, "2025").await, 12.0);
}

#[tokio::test]
async fn historical_seasons_use_their_own_points_qualification_bar() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let short = school(&pool, "Short Of The Bar College").await;
    let over = school(&pool, "Over The Bar College").await;
    let below = [
        profile(&pool, "Alex Below", short, Some("2017")).await,
        profile(&pool, "Blair Below", short, Some("2017")).await,
    ];
    let above = [
        profile(&pool, "Casey Above", over, Some("2017")).await,
        profile(&pool, "Drew Above", over, Some("2017")).await,
    ];
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Below Team','',FALSE),(2,'Above Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3),(2,$4)",
    )
    .bind(below[0])
    .bind(below[1])
    .bind(above[0])
    .bind(above[1])
    .execute(&pool)
    .await
    .unwrap();
    // At 32 teams a champion earns 14 and a finalist 10. The 2017-18 bar is
    // 19.5, so 14 points no longer qualifies, while 24 points still does.
    for (date, name, placements) in [
        ("2017-10-14", "Bar Open", vec![(1_i64, 1_i64), (2, 2)]),
        ("2017-11-11", "Bar Invitational", vec![(2, 1)]),
    ] {
        let event = tournament(&pool, name, short).await;
        sqlx::query("UPDATE core_tournament SET date=$1,season='2017',qual=TRUE WHERE id=$2")
            .bind(date)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        for (team, place) in placements {
            sqlx::query(
                "INSERT INTO core_teamresult
                 (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
                 VALUES ($1,$2,1,$3,TRUE,FALSE)",
            )
            .bind(event)
            .bind(team)
            .bind(place)
            .execute(&pool)
            .await
            .unwrap();
        }
    }
    let app = support::router(pool.clone());

    let replay = get_json(&app, "/api/standings/replay/?season=2017").await;
    let clubs = replay["standings"]["coty"].as_array().unwrap();
    let bonuses = |campus: i64| {
        let club = clubs
            .iter()
            .find(|club| club["school"]["id"] == campus)
            .unwrap_or_else(|| panic!("{campus}: {clubs:?}"));
        club["all_markers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|marker| marker["marker_type"] == "qual_bonus")
            .count()
    };
    assert_eq!(bonuses(short), 0);
    assert_eq!(bonuses(over), 2);

    let (browser, _) = Browser::signin(&app, false, "/").await;
    rebuild(&app, &browser, "2017", "coty").await;
    let points_quals = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(debater_id AS BIGINT) FROM core_qual
         WHERE season='2017' AND qual_type=0 ORDER BY debater_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(points_quals, above);
    let coty = sqlx::query_as::<_, (i64, f64)>(
        "SELECT CAST(school_id AS BIGINT),CAST(points AS DOUBLE PRECISION)
         FROM core_coty WHERE season='2017' ORDER BY school_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(coty, [(short, 28.0), (over, 60.0)]);
}
