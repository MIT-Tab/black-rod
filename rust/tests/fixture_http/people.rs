use std::collections::BTreeSet;

use axum::{
    Router,
    http::{StatusCode, header},
};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

async fn directory_json(app: &Router, path: &str) -> Value {
    let (status, _, body) =
        support::send(app, "GET", path, &[("accept", "application/json")], "").await;
    assert_eq!(status, StatusCode::OK, "{path}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn public_profile_api_serializes_optional_school_and_outreach_fields() {
    let (_directory, pool) = support::empty_sqlite().await;
    exercise_profile_serialization(&pool).await;
}

pub(super) async fn exercise_profile_serialization(pool: &AnyPool) {
    let campus_name = "Serialization Fixture School";
    let campus = school(pool, campus_name).await;
    let varsity = profile(pool, "Avery Rivera", campus, Some("2026")).await;
    let novice = profile(pool, "Casey Singh", campus, Some("2026")).await;
    let unaffiliated = profile(pool, "Morgan Li", campus, Some("2026")).await;
    sqlx::query("UPDATE core_school SET included_in_oty=FALSE WHERE id=$1")
        .bind(campus)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET status=0 WHERE id IN ($1,$2)")
        .bind(novice)
        .bind(unaffiliated)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET school_id=NULL WHERE id=$1")
        .bind(unaffiliated)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"UPDATE core_debater SET dino_to_contact_opt_in=TRUE,region='["west"]' WHERE id=$1"#,
    )
    .bind(varsity)
    .execute(pool)
    .await
    .unwrap();

    let app = support::router(pool.clone());
    let api_profile = async |id| directory_json(&app, &format!("/api/debaters/{id}/detail/")).await;
    let expected_school = json!({
        "id": campus, "name": campus_name, "included_in_oty": false,
        "url": format!("http://127.0.0.1/core/schools/{campus}"),
        "api_url": format!("http://127.0.0.1/api/schools/{campus}/detail/"),
    });
    let school_page = directory_json(&app, &format!("/api/schools/{campus}/detail/")).await;
    assert_eq!(school_page["school"], expected_school);
    let opted_in = api_profile(varsity).await;
    assert_eq!(
        opted_in["debater"],
        json!({
            "id": varsity, "name": "Avery Rivera", "first_name": "Avery", "last_name": "Rivera",
            "status": "Varsity", "status_code": 1,
            "school_id": campus, "school_name": campus_name, "school": expected_school,
            "regions": ["west"], "region_display": "West",
            "url": format!("http://127.0.0.1/core/debaters/{varsity}"),
            "api_url": format!("http://127.0.0.1/api/debaters/{varsity}/detail/"),
        })
    );

    let affiliated_novice = api_profile(novice).await;
    assert_eq!(affiliated_novice["debater"]["status"], "Novice");
    assert_eq!(affiliated_novice["debater"]["status_code"], 0);
    assert_eq!(affiliated_novice["debater"]["school"], expected_school);

    let without_school = api_profile(unaffiliated).await;
    assert_eq!(
        without_school["debater"],
        json!({
            "id": unaffiliated, "name": "Morgan Li", "first_name": "Morgan", "last_name": "Li",
            "status": "Novice", "status_code": 0, "school_id": null, "school_name": null, "school": null,
            "url": format!("http://127.0.0.1/core/debaters/{unaffiliated}"),
            "api_url": format!("http://127.0.0.1/api/debaters/{unaffiliated}/detail/"),
        })
    );
    assert_eq!(without_school["season_summaries"], json!([]));
    let path = format!("/core/debaters/{unaffiliated}");
    let (status, _, html) = support::send(&app, "GET", &path, &[], "").await;
    assert_eq!(status, StatusCode::OK);
    let page = Html::parse_document(&html);
    let headings = Selector::parse("h1").unwrap();
    assert!(
        page.select(&headings)
            .any(|heading| heading.text().collect::<String>().trim() == "Morgan Li"),
        "{path}"
    );

    sqlx::query("UPDATE core_debater SET dino_to_contact_opt_in=FALSE WHERE id=$1")
        .bind(varsity)
        .execute(pool)
        .await
        .unwrap();
    let opted_out = api_profile(varsity).await;
    let mut expected = opted_in["debater"].as_object().unwrap().clone();
    expected.remove("regions");
    expected.remove("region_display");
    assert_eq!(opted_out["debater"], Value::Object(expected));
}

#[tokio::test]
async fn public_debater_profile_displays_each_speaker_award_at_the_same_tournament() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Awards Fixture School").await;
    let scholar = profile(&pool, "Jordan Example", campus, Some("2025")).await;
    let event = tournament(&pool, "Awards Fixture Open", campus).await;
    sqlx::query(
        "INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES ($1,$2,1,3,FALSE,TRUE,FALSE),($1,$2,1,1,FALSE,TRUE,FALSE),($1,$2,1,2,FALSE,TRUE,FALSE)",
    )
    .bind(scholar)
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool);
    let api = directory_json(&app, &format!("/api/debaters/{scholar}/detail/")).await;
    assert_eq!(api["debater"]["name"], "Jordan Example");
    let tourney = &api["season_summaries"][0]["tournaments"][0];
    assert_eq!(tourney["tournament"]["id"], event);
    assert_eq!(tourney["team_results"], json!([]));
    let places: BTreeSet<_> = tourney["speaker_results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|award| award["place"].as_i64().unwrap())
        .collect();
    assert_eq!(places, BTreeSet::from([1, 2, 3]));

    let path = format!("/core/debaters/{scholar}?all=1");
    let (status, _, body) = support::send(&app, "GET", &path, &[], "").await;
    assert_eq!(status, StatusCode::OK);
    let document = Html::parse_document(&body);
    let tournament_link = Selector::parse(&format!("a[href='/core/tournaments/{event}']")).unwrap();
    assert!(
        document
            .select(&tournament_link)
            .any(|link| { link.text().collect::<String>().trim() == "Awards Fixture Open" })
    );
    let rows = Selector::parse("tbody tr").unwrap();
    let cells = Selector::parse("td.short-row").unwrap();
    let places: Vec<_> = document
        .select(&rows)
        .filter_map(|row| {
            let mut awards = row.select(&cells);
            let label = awards.next()?.text().collect::<String>();
            (label.trim() == "Varsity Speaker Award")
                .then(|| awards.next().unwrap().text().collect::<String>())
        })
        .collect();
    assert_eq!(places.len(), 3);
    assert_eq!(
        places
            .iter()
            .map(|place| place.trim())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["1st", "2nd", "3rd"])
    );
}

#[tokio::test]
async fn active_school_directory_caps_and_caches_schools_in_activity_order() {
    let (_directory, pool) = support::empty_sqlite().await;
    let inactive = school(&pool, "Inactive College").await;
    profile(&pool, "Old Graduate", inactive, Some("2023")).await;
    let empty = support::router(pool.clone());
    assert_eq!(
        directory_json(&empty, "/api/schools/").await,
        json!({"count":0,"schools":[]})
    );

    let busiest = school(&pool, "Zeta University").await;
    let boundary = school(&pool, "Boundary University").await;
    for name in ["Current One", "Current Two", "Current Three"] {
        profile(&pool, name, busiest, Some("2026")).await;
    }
    profile(&pool, "Boundary Speaker", boundary, Some("2024")).await;
    let app = support::router(pool.clone());
    let active_path = "/api/schools/";
    let all_path = "/api/schools/all/";
    let active = directory_json(&app, active_path).await;
    assert_eq!(active["count"], 2);
    assert_eq!(active["schools"][0]["id"], busiest);
    assert_eq!(active["schools"][0]["name"], "Zeta University");
    assert_eq!(active["schools"][1]["id"], boundary);
    let all = directory_json(&app, all_path).await;
    assert_eq!(all["count"], 3);
    assert_eq!(all["schools"][2]["id"], inactive);

    let mut additional = Vec::new();
    for number in 0..25 {
        let campus = school(&pool, &format!("District {number:02}")).await;
        profile(&pool, "District Member", campus, Some("2026")).await;
        additional.push(campus);
    }
    assert_eq!(directory_json(&app, active_path).await, active);
    assert_eq!(directory_json(&app, all_path).await, all);

    let fresh = support::router(pool);
    let expanded = directory_json(&fresh, active_path).await;
    assert_eq!(expanded["count"], 25);
    let ids: Vec<_> = expanded["schools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect();
    assert_eq!(
        ids,
        [busiest, boundary]
            .into_iter()
            .chain(additional.into_iter().take(23))
            .collect::<Vec<_>>()
    );
    let expanded = directory_json(&fresh, all_path).await;
    assert_eq!(expanded["count"], 28);
    assert!(
        expanded["schools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == inactive)
    );
}

#[tokio::test]
async fn school_rosters_use_five_season_cutoffs_and_rank_by_recent_competition() {
    let (_directory, pool) = support::empty_sqlite().await;
    let home = school(&pool, "Roster University").await;
    let rival = school(&pool, "Rival University").await;
    let empty = school(&pool, "Empty University").await;
    let latest = profile(&pool, "Casey Debater", home, Some("2026")).await;
    let novice = profile(&pool, "Avery Novice", home, Some("2026")).await;
    let boundary = profile(&pool, "Drew Boundary", home, Some("2021")).await;
    let no_results = profile(&pool, "Frank NoResults", home, Some("2026")).await;
    profile(&pool, "Old Graduate", home, Some("2020")).await;
    let visitor = profile(&pool, "Jordan Visitor", rival, Some("2026")).await;
    sqlx::query("UPDATE core_debater SET status=0 WHERE id=$1")
        .bind(novice)
        .execute(&pool)
        .await
        .unwrap();

    for (debater, campus, name, date, season) in [
        (latest, home, "November Open", "2026-11-01", "2026"),
        (novice, home, "September Open", "2026-09-01", "2026"),
        (boundary, home, "Historic Open", "2021-10-01", "2021"),
        (visitor, rival, "Rival Open", "2026-10-01", "2026"),
    ] {
        let event = tournament(&pool, name, campus).await;
        sqlx::query("UPDATE core_tournament SET date=$1,season=$2 WHERE id=$3")
            .bind(date)
            .bind(season)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        let team: i64 = sqlx::query_scalar(
            "INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)",
        ).bind(name).fetch_one(&pool).await.unwrap();
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(team)
            .bind(debater)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
                     VALUES ($1,$2,1,-1,FALSE,TRUE)")
            .bind(team).bind(event).execute(&pool).await.unwrap();
    }

    let app = support::router(pool);
    let schools = directory_json(&app, "/api/schools/all/").await;
    let school_ids: Vec<_> = schools["schools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect();
    assert_eq!(school_ids, [home, rival, empty]);
    let roster = directory_json(&app, &format!("/api/debaters/{home}/")).await;
    assert_eq!(roster["school"]["id"], home);
    assert_eq!(roster["school"]["name"], "Roster University");
    assert_eq!(roster["count"], 4);
    let people = roster["debaters"].as_array().unwrap();
    let ids: Vec<_> = people
        .iter()
        .map(|person| person["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [latest, novice, boundary, no_results]);
    assert_eq!(people[1]["first_name"], "Avery");
    assert_eq!(people[1]["last_name"], "Novice");
    assert_eq!(people[1]["status"], "Novice");
    assert_eq!(people[1]["school_id"], home);
    assert_eq!(people[1]["school_name"], "Roster University");
    let empty_roster = directory_json(&app, &format!("/api/debaters/{empty}/")).await;
    assert_eq!(empty_roster["count"], 0);
    assert_eq!(empty_roster["debaters"], json!([]));
    assert_eq!(
        support::send(
            &app,
            "GET",
            "/api/debaters/9999/",
            &[("accept", "application/json")],
            ""
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn school_directory_sorts_paginates_and_resolves_autocomplete_labels() {
    let (_directory, pool) = support::empty_sqlite().await;
    let mut ids = Vec::new();
    for index in (0..27).rev() {
        let campus = school(&pool, &format!("Directory School {index:02}")).await;
        ids.push(campus);
    }
    ids.reverse();
    sqlx::query("UPDATE core_school SET short_name='SpecificAlias' WHERE id=$1")
        .bind(ids[5])
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool);
    let list = async |query: &str| {
        let path = format!("/core/schools/?{query}");
        let (status, _, body) = support::send(&app, "GET", &path, &[], "").await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let links =
            Selector::parse("table tbody td:nth-child(2) a[href^='/core/schools/']").unwrap();
        Html::parse_document(&body)
            .select(&links)
            .map(|link| {
                (
                    link.attr("href").unwrap().to_owned(),
                    link.text().collect::<String>().trim().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };
    let expected = |index: usize| {
        (
            format!("/core/schools/{}", ids[index]),
            format!("Directory School {index:02}"),
        )
    };
    assert_eq!(
        list("sort=name").await,
        (0..25).map(expected).collect::<Vec<_>>()
    );
    assert_eq!(list("sort=name&page=2").await, [expected(25), expected(26)]);
    assert_eq!(
        list("sort=-name&per_page=3").await,
        [expected(26), expected(25), expected(24)]
    );
    assert_eq!(list("name__icontains=school+05").await, [expected(5)]);
    assert_eq!(
        list("sort=name&region=Northeast").await,
        (0..25).map(expected).collect::<Vec<_>>()
    );

    let autocomplete = "/core/schools/autocomplete";
    let all = directory_json(&app, autocomplete).await;
    assert_eq!(all["results"].as_array().unwrap().len(), 10);
    assert_eq!(all["results"][0]["id"], ids[0].to_string());
    assert_eq!(all["pagination"]["more"], true);
    let second = directory_json(&app, &format!("{autocomplete}?page=2")).await;
    assert_eq!(second["results"][0]["id"], ids[10].to_string());
    let matched = directory_json(&app, &format!("{autocomplete}?q=specificalias")).await;
    let rows = matched["results"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], ids[5].to_string());
    assert_eq!(rows[0]["text"], format!("<{}> Directory School 05", ids[5]));
    assert_eq!(matched["pagination"]["more"], false);
}

#[tokio::test]
async fn school_profile_keeps_season_rosters_qualification_and_host_history_in_sync() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Seasonal University").await;
    let other = school(&pool, "Outside College").await;
    let senior = profile(&pool, "Avery Veteran", campus, Some("2024")).await;
    let rookie = profile(&pool, "Casey Newcomer", campus, Some("2024")).await;
    let later = profile(&pool, "Drew Later", campus, Some("2026")).await;
    let unknown = profile(&pool, "Unknown Season", campus, None).await;
    profile(&pool, "Outside Member", other, Some("2024")).await;
    sqlx::query("UPDATE core_debater SET first_season='2022',latest_season='2025' WHERE id=$1")
        .bind(senior)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET latest_season='2026' WHERE id=$1")
        .bind(rookie)
        .execute(&pool)
        .await
        .unwrap();
    let old = tournament(&pool, "Historical Open", campus).await;
    let new = tournament(&pool, "Current Open", campus).await;
    let outside = tournament(&pool, "Outside Open", other).await;
    for (event, season, date) in [
        (old, "2024", "2024-10-12"),
        (new, "2026", "2026-10-12"),
        (outside, "2025", "2025-10-05"),
    ] {
        sqlx::query("UPDATE core_tournament SET season=$1,date=$2 WHERE id=$3")
            .bind(season)
            .bind(date)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO core_qualpoints (season,debater_id,points) VALUES ('2024',$1,10),('2026',$2,4)")
        .bind(senior).bind(later).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_qual (season,qual_type,debater_id,points,place,tied,tournament_id)
        VALUES ('2024',2,$1,-1,-1,FALSE,$2)",
    )
    .bind(senior)
    .bind(old)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_coty (season,school_id,place,points,tied) VALUES ('2024',$1,2,16,FALSE),('2026',$1,3,4,FALSE)")
        .bind(campus).execute(&pool).await.unwrap();

    let app = support::router(pool);
    let profile = format!("/core/schools/{campus}");
    let roster_links = |body: &str| {
        Html::parse_document(body)
            .select(&Selector::parse("#members tbody a").unwrap())
            .map(|link| link.attr("href").unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    for path in [profile.clone(), format!("{profile}?season=")] {
        let (status, _, body) = support::send(&app, "GET", &path, &[], "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            roster_links(&body),
            [rookie, later].map(|id| format!("/core/debaters/{id}?season=2026"))
        );
    }
    let api = async |query: &str| {
        directory_json(&app, &format!("/api/schools/{campus}/detail/?{query}")).await
    };
    let historic = api("season=2024").await;
    let roster = |summary: &Value| {
        summary["season_summary"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["debater"]["id"].as_i64().unwrap(),
                    row["years_on_team"].as_i64().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(historic["season"], "2024");
    assert_eq!(roster(&historic), [(senior, 3), (rookie, 1)]);
    assert_eq!(roster(&api("season=2026").await), [(rookie, 3), (later, 1)]);
    let awards = historic["season_summary"]["coty_breakdown"]
        .as_array()
        .unwrap();
    let award = awards
        .iter()
        .find(|entry| entry["debater"]["id"] == senior)
        .unwrap();
    assert_eq!(award["qualled"], true);
    assert_eq!(award["points"].as_f64(), Some(10.0));
    assert_eq!(award["contribution"].as_f64(), Some(16.0));
    assert_eq!(historic["coty_history"][0]["season"], "2026");
    assert_eq!(historic["coty_history"][1]["points"].as_f64(), Some(16.0));
    assert_eq!(historic["hosted_tournaments"][0]["id"], new);
    assert_eq!(historic["hosted_tournaments"][1]["id"], old);
    assert_eq!(historic["hosted_tournaments"].as_array().unwrap().len(), 2);
    let limited = api("season=2024&limit=1").await;
    assert_eq!(limited["coty_history"].as_array().unwrap().len(), 1);
    assert_eq!(limited["hosted_tournaments"].as_array().unwrap().len(), 1);
    assert_eq!(roster(&limited), [(senior, 3), (rookie, 1)]);

    let (status, _, body) = support::send(
        &app,
        "GET",
        &format!("{profile}?season=2024&default=coty"),
        &[],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let html = Html::parse_document(&body);
    assert!(
        html.select(&Selector::parse("#coty.active.show").unwrap())
            .next()
            .is_some()
    );
    let names: Vec<_> = html
        .select(&Selector::parse("#members tbody a").unwrap())
        .map(|link| link.text().collect::<String>().trim().to_owned())
        .collect();
    assert_eq!(names, ["Avery Veteran", "Casey Newcomer"]);
    let award = html
        .select(&Selector::parse("#coty tbody").unwrap())
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    assert!(award.contains("Avery Veteran"));
    assert!(award.contains("10 (16)"));
    assert!(body.contains("Historical Open"));
    assert!(body.contains("Current Open"));
    assert!(!body.contains("Outside Open"));
    assert!(!body.contains(&format!("/core/debaters/{unknown}?")));
}

#[tokio::test]
async fn outreach_directories_respect_role_opt_ins_and_group_linked_profiles() {
    let (_directory, pool) = support::empty_sqlite().await;
    let home = school(&pool, "Northern University").await;
    let former = school(&pool, "Former College").await;
    let judge = profile(&pool, "Casey Judge", home, Some("2024")).await;
    let alias = profile(&pool, "Casey Judge", former, Some("2022")).await;
    let varsity = profile(&pool, "Active Speaker", home, Some("2026")).await;
    let organizer = profile(&pool, "Morgan Organizer", home, Some("2026")).await;
    let hidden = profile(&pool, "Synthetic Role", home, Some("2025")).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Judge Alias')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE core_debater SET status=2,dino_judge_contact_opt_in=TRUE,alias_group_id=1,
        region=$1,email='private@example.invalid' WHERE id IN ($2,$3)",
    )
    .bind(json!(["north"]).to_string())
    .bind(judge)
    .bind(alias)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE core_debater SET dino_judge_contact_opt_in=TRUE WHERE id=$1")
        .bind(varsity)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET dino_to_contact_opt_in=TRUE,region=$1 WHERE id=$2")
        .bind(json!(["south"]).to_string())
        .bind(organizer)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET synthetic=TRUE,status=2,dino_judge_contact_opt_in=TRUE,dino_to_contact_opt_in=TRUE WHERE id=$1")
        .bind(hidden).execute(&pool).await.unwrap();

    let app = support::router(pool);
    let entries = Selector::parse("table tbody tr").unwrap();
    let people = Selector::parse("td:nth-child(2) a").unwrap();
    let directory = async |path: &str| {
        let (status, _, body) = support::send(&app, "GET", path, &[], "").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!body.contains("private@example.invalid"));
        Html::parse_document(&body)
            .select(&entries)
            .filter_map(|row| {
                let first = row.select(&people).next()?;
                Some((
                    first.text().collect::<String>(),
                    row.text().collect::<String>(),
                ))
            })
            .collect::<Vec<_>>()
    };
    let judges = directory("/core/dino-judges/?region=north").await;
    assert_eq!(judges.len(), 1);
    assert_eq!(judges[0].0.trim(), "Casey");
    for label in [
        "Judge",
        "Northern University",
        "Former College",
        "North",
        "2024-25",
    ] {
        assert!(judges[0].1.contains(label), "missing {label}");
    }
    assert!(
        directory("/core/dino-judges/?region=south")
            .await
            .is_empty()
    );
    let officials = directory("/core/dino-tos/").await;
    assert_eq!(officials.len(), 1);
    assert_eq!(officials[0].0.trim(), "Morgan");
    assert!(officials[0].1.contains("Organizer"));
    assert!(officials[0].1.contains("South"));
}

#[tokio::test]
async fn hybrid_team_detail_shows_public_rosters_and_separates_awards_from_participation() {
    let (_directory, pool) = support::empty_sqlite().await;
    let north = school(&pool, "Northern School").await;
    let south = school(&pool, "Southern College").await;
    let first = profile(&pool, "Avery North", north, Some("2025")).await;
    let second = profile(&pool, "Casey South", south, Some("2025")).await;
    let hidden = profile(&pool, "Synthetic Teammate", north, Some("2025")).await;
    let rival = profile(&pool, "Drew Opponent", south, Some("2025")).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(hidden)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES
        (1,'Hybrid Partnership','',FALSE),(2,'Outside Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(1,$3),(2,$4)",
    )
    .bind(first)
    .bind(second)
    .bind(hidden)
    .bind(rival)
    .execute(&pool)
    .await
    .unwrap();
    let past = tournament(&pool, "First Award Open", north).await;
    let recent = tournament(&pool, "Second Award Open", south).await;
    let participation = tournament(&pool, "Participation Only Open", south).await;
    for (id, date) in [
        (past, "2025-09-10"),
        (recent, "2025-10-11"),
        (participation, "2025-11-08"),
    ] {
        sqlx::query("UPDATE core_tournament SET date=$1 WHERE id=$2")
            .bind(date)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES(1,$1,1,1,TRUE,FALSE),(1,$2,1,3,TRUE,FALSE)").bind(past).bind(recent).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_toty (season,team_id,points,place,tied,marker_one,marker_two,marker_three,
        marker_four,marker_five,marker_six) VALUES ('2025',1,18,2,FALSE,18,0,0,0,0,0)").execute(&pool).await.unwrap();
    let round: i64 = sqlx::query_scalar("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,
        import_key,import_origin,metadata,round_label,stage) VALUES (6,1,1,2,$1,'','','{}','V04','outround') RETURNING CAST(id AS BIGINT)")
        .bind(participation).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_roundstats (round_id,debater_id,speaks,ranks,debater_role,metadata,score_index,source_status,stage)
        VALUES ($1,$2,NULL,NULL,NULL,'{}',1,'','outround')").bind(round).bind(first).execute(&pool).await.unwrap();

    let app = support::router(pool);
    let api = directory_json(&app, "/api/teams/1/detail/").await;
    assert_eq!(api["team"]["name"], "Hybrid Partnership");
    assert_eq!(api["team"]["hybrid"], true);
    let roster = api["team"]["debaters"].as_array().unwrap();
    let members: BTreeSet<_> = roster
        .iter()
        .map(|person| {
            (
                person["id"].as_i64().unwrap(),
                person["school"]["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        members,
        BTreeSet::from([(first, "Northern School"), (second, "Southern College")])
    );
    assert_eq!(api["toty_history"][0]["points"].as_f64(), Some(18.0));
    let events = api["tournaments"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["tournament"]["id"], past);
    assert_eq!(events[0]["team_result"]["place"], 1);
    assert_eq!(events[1]["tournament"]["id"], recent);
    assert_eq!(events[1]["team_result"]["place"], 3);
    assert_eq!(events[2]["tournament"]["id"], participation);
    assert_eq!(events[2]["kind"], "participation");
    assert_eq!(events[2]["tab_card"][0]["stats"][0]["speaks"], Value::Null);
    assert_eq!(events[2]["tab_card"][0]["stats"][0]["ranks"], Value::Null);
    assert_eq!(events[2]["tab_card"][0]["stats"][0]["role"], "");
    for (path, show_participation) in [("/core/teams/1", false), ("/core/teams/1?all=1", true)] {
        let (status, _, body) = support::send(&app, "GET", path, &[], "").await;
        assert_eq!(status, StatusCode::OK);
        for name in [
            "Avery North",
            "Casey South",
            "Hybrid Partnership",
            "Northern School",
            "Southern College",
            "First Award Open",
            "Second Award Open",
        ] {
            assert!(body.contains(name), "missing {name}");
        }
        assert!(!body.contains("Synthetic Teammate"));
        assert_eq!(body.contains("Participation Only Open"), show_participation);
        let doc = Html::parse_document(&body);
        assert!(
            doc.select(&Selector::parse("h5.card-title a[href$='default=toty']").unwrap())
                .next()
                .is_none()
        );
    }
    assert_eq!(
        support::send(&app, "GET", "/core/teams/99999", &[], "")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn team_edit_requires_two_distinct_debaters_and_updates_the_public_roster() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Team Form University").await;
    let first = profile(&pool, "Avery One", campus, Some("2026")).await;
    let second = profile(&pool, "Casey Two", campus, Some("2026")).await;
    let alternate = profile(&pool, "Morgan Three", campus, Some("2026")).await;
    sqlx::query("INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Form Team','Original',FALSE)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2)")
        .bind(first)
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let path = "/core/teams/1/edit";
    let submit = async |members: &[i64]| {
        let ids: Vec<_> = members.iter().map(i64::to_string).collect();
        let mut fields = vec![("short_name", "Updated")];
        fields.extend(ids.iter().map(|id| ("debaters", id.as_str())));
        admin.submit(&app, path, &fields).await
    };
    let roster = || {
        sqlx::query_scalar::<_, i64>("SELECT CAST(debater_id AS BIGINT) FROM core_team_debaters WHERE team_id=1 ORDER BY debater_id")
        .fetch_all(&pool)
    };
    for invalid in [&[first][..], &[first, first], &[first, second, alternate]] {
        let (status, _, body) = submit(invalid).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("All teams must have 2 debaters"));
        assert_eq!(roster().await.unwrap(), [first, second]);
    }
    let (status, headers, _) = submit(&[first, alternate]).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[header::LOCATION], "/core/teams/1");
    assert_eq!(roster().await.unwrap(), [first, alternate]);
    let (status, _, detail) = support::send(&app, "GET", "/core/teams/1", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(detail.contains("Avery One") && detail.contains("Morgan Three"));
    assert!(!detail.contains("Casey Two"));
    let (status, _, options) = admin.get(&app, "/core/teams/autocomplete?q=Morgan").await;
    assert_eq!(status, StatusCode::OK);
    let options: Value = serde_json::from_str(&options).unwrap();
    let label = options["results"][0]["text"].as_str().unwrap();
    assert!(label.contains("Team Form University"));
    assert!(label.contains("Avery One") && label.contains("Morgan Three"));
}

#[tokio::test]
async fn forum_lookup_requires_the_linked_oauth_identity_and_returns_only_public_fields() {
    let (_directory, pool) = support::empty_sqlite().await;
    let user = support::create_user(&pool, "linked-profile").await;
    let school_id = school(&pool, "Forum University").await;
    let first = profile(&pool, "Alex Example", school_id, None).await;
    let second = profile(&pool, "Alex Example", school_id, None).await;
    sqlx::query("UPDATE core_debater SET school_id=NULL WHERE id=$1")
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    let hidden = profile(&pool, "Synthetic Record", school_id, None).await;
    let pending = profile(&pool, "Pending Record", school_id, None).await;
    profile(&pool, "Alex Example", school_id, None).await;
    sqlx::query("UPDATE core_debater SET user_id=$1,email='private@example.invalid' WHERE id IN ($2,$3,$4,$5)")
        .bind(user).bind(first).bind(second).bind(hidden).bind(pending).execute(&pool).await.unwrap();
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(hidden)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET temporary=TRUE WHERE id=$1")
        .bind(pending)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO socialaccount_socialaccount (provider,uid,last_login,date_joined,user_id,extra_data)
        VALUES ('apdaonline','42',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,$1,'{}')")
        .bind(user).execute(&pool).await.unwrap();
    let app = support::router(pool.clone());
    let disabled = black_rod::app(
        support::state(pool.clone()).with_private_tokens(black_rod::PrivateTokens::default()),
    );
    let (browser, _) = Browser::signin_as(&app, "linked-profile", false, "/").await;
    let lookup = async |app: &axum::Router, token: &str, id: Value, status: StatusCode| {
        let (actual, headers, body) = support::send(
            app,
            "POST",
            "/api/private/forum-profiles/",
            &[
                ("content-type", "application/json"),
                ("accept", "application/json"),
                ("authorization", token),
                ("cookie", &browser.cookie),
            ],
            &json!({"wordpress_user_id":id}).to_string(),
        )
        .await;
        assert_eq!(actual, status, "{body}");
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        serde_json::from_str::<Value>(&body).unwrap()
    };
    let bearer = "Bearer fixture-forum";
    for token in ["", "Bearer wrong"] {
        lookup(&app, token, json!(42), StatusCode::UNAUTHORIZED).await;
    }
    lookup(&disabled, bearer, json!(42), StatusCode::UNAUTHORIZED).await;
    for invalid in [
        json!(true),
        json!(0),
        json!(-1),
        json!("42"),
        json!(4.2),
        Value::Null,
        json!([]),
    ] {
        lookup(&app, bearer, invalid, StatusCode::BAD_REQUEST).await;
    }
    let empty = json!({"debaters":[]});
    assert_eq!(lookup(&app, bearer, json!(43), StatusCode::OK).await, empty);
    let mut matching = lookup(&app, bearer, json!(42), StatusCode::OK).await;
    matching["debaters"]
        .as_array_mut()
        .unwrap()
        .sort_by_key(|row| row["id"].as_i64().unwrap());
    assert_eq!(
        matching,
        json!({"debaters":[
            {"id":first,"name":"Alex Example","school":"Forum University"},
            {"id":second,"name":"Alex Example","school":null},
        ]})
    );

    for (change, restore) in [
        (
            "UPDATE socialaccount_socialaccount SET provider='other'",
            "UPDATE socialaccount_socialaccount SET provider='apdaonline'",
        ),
        (
            "UPDATE core_user SET is_active=FALSE",
            "UPDATE core_user SET is_active=TRUE",
        ),
    ] {
        sqlx::query(change).execute(&pool).await.unwrap();
        assert_eq!(lookup(&app, bearer, json!(42), StatusCode::OK).await, empty);
        sqlx::query(restore).execute(&pool).await.unwrap();
    }
    sqlx::query("UPDATE core_debater SET user_id=NULL")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(lookup(&app, bearer, json!(42), StatusCode::OK).await, empty);
    sqlx::query("UPDATE core_debater SET user_id=$1 WHERE id=$2")
        .bind(user)
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM socialaccount_socialaccount")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(lookup(&app, bearer, json!(42), StatusCode::OK).await, empty);
}

#[tokio::test]
async fn reindex_and_profile_mutations_refresh_search_in_both_workers() {
    let (directory, pool) = support::empty_sqlite().await;
    let home = school(&pool, "Search Fixture University").await;
    support::create_staff(&pool).await;
    let read_only_url = format!(
        "sqlite://{}?mode=ro",
        directory.path().join("test.sqlite").display()
    );
    let peer = black_rod::migrations::connect_for_migration(&read_only_url)
        .await
        .unwrap();
    let writer = support::state(pool.clone()).with_release_root(directory.path());
    let reader = support::state(peer).with_release_root(directory.path());
    let workers = [black_rod::app(writer.clone()), black_rod::app(reader)];
    let matches = Selector::parse("tbody td > a:first-child").unwrap();
    let search = async |app: &axum::Router| {
        let (status, _, body) = support::send(app, "GET", "/search/?q=Indexrefresh", &[], "").await;
        assert_eq!(status, StatusCode::OK);
        Html::parse_document(&body)
            .select(&matches)
            .map(|link| {
                (
                    link.attr("href").unwrap().to_owned(),
                    link.text().collect::<String>(),
                )
            })
            .collect::<BTreeSet<_>>()
    };
    for worker in &workers {
        assert!(search(worker).await.is_empty());
    }
    let saved = profile(&pool, "Indexrefresh Person", home, None).await;
    let saved_link = format!("/core/debaters/{saved}");
    for worker in &workers {
        assert!(search(worker).await.is_empty());
    }
    writer
        .run_command(
            "reindex_haystack",
            &["--using=default".into(), "--remove-old".into()],
        )
        .await
        .unwrap();
    for worker in &workers {
        assert_eq!(
            search(worker).await,
            BTreeSet::from([(saved_link.clone(), "Indexrefresh Person".into())])
        );
    }

    let (admin, _) = Browser::signin(&workers[0], false, "/").await;
    let edited = admin
        .submit(
            &workers[0],
            &format!("/admin/core/debater/{saved}/change/"),
            &[
                ("first_name", "Indexrefresh"),
                ("last_name", "Renamed"),
                ("status", "1"),
                ("school", &home.to_string()),
            ],
        )
        .await;
    assert_eq!(edited.0, StatusCode::FOUND);
    let renamed = (saved_link, "Indexrefresh Renamed".to_owned());
    for worker in &workers {
        assert_eq!(search(worker).await, BTreeSet::from([renamed.clone()]));
    }

    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Indexed Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1)")
        .bind(saved)
        .execute(&pool)
        .await
        .unwrap();
    let duplicate = profile(&pool, "Indexrefresh Renamed", home, None).await;
    let duplicate = (format!("/core/debaters/{duplicate}"), renamed.1.clone());
    let deleted = profile(&pool, "Indexrefresh Deleted", home, None).await;
    let hidden = profile(&pool, "Indexrefresh Hidden", home, None).await;
    writer.run_command("reindex_haystack", &[]).await.unwrap();
    for worker in &workers {
        assert_eq!(
            search(worker).await,
            BTreeSet::from([
                renamed.clone(),
                duplicate.clone(),
                (
                    format!("/core/debaters/{deleted}"),
                    "Indexrefresh Deleted".into()
                ),
                (
                    format!("/core/debaters/{hidden}"),
                    "Indexrefresh Hidden".into()
                ),
            ])
        );
    }
    sqlx::query("DELETE FROM core_debater WHERE id=$1")
        .bind(deleted)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(hidden)
        .execute(&pool)
        .await
        .unwrap();
    for worker in &workers {
        assert_eq!(
            search(worker).await,
            BTreeSet::from([renamed.clone(), duplicate.clone()])
        );
    }
    writer
        .run_command(
            "clean_duplicate_debaters",
            &["--min-id".into(), saved.to_string(), "--confirm".into()],
        )
        .await
        .unwrap();
    for worker in &workers {
        assert_eq!(search(worker).await, BTreeSet::from([renamed.clone()]));
    }
}

#[tokio::test]
async fn partner_chart_honors_its_feature_flag_and_omits_synthetic_partnerships() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Partner University").await;
    let person = profile(&pool, "Casey Primary", campus, Some("2025")).await;
    let partner = profile(&pool, "Real Partner", campus, Some("2025")).await;
    let synthetic = profile(&pool, "Synthetic Partner", campus, Some("2025")).await;
    let rival = profile(&pool, "Jordan Opposition", campus, Some("2025")).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(synthetic)
        .execute(&pool)
        .await
        .unwrap();
    for (id, name, hidden) in [
        (1_i64, "Real Partnership", false),
        (2, "Mixed Team", false),
        (3, "Synthetic Partnership", true),
        (4, "Opposition Team", false),
    ] {
        sqlx::query("INSERT INTO core_team (id,name,short_name,synthetic) VALUES ($1,$2,'',$3)")
            .bind(id)
            .bind(name)
            .bind(hidden)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id) VALUES
        (1,$1),(1,$2),(2,$1),(2,$3),(3,$1),(3,$3),(4,$4)",
    )
    .bind(person)
    .bind(partner)
    .bind(synthetic)
    .bind(rival)
    .execute(&pool)
    .await
    .unwrap();
    let event = tournament(&pool, "Partnership Open", campus).await;
    sqlx::query(
        "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,
        import_key,import_origin,metadata,round_label,stage) VALUES
        (1,1,1,4,$1,'','','{}','P1','prelim'),(2,1,4,1,$1,'','','{}','P2','prelim'),
        (3,1,2,4,$1,'','','{}','P3','prelim'),(4,1,3,4,$1,'','','{}','P4','prelim')",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let path = format!("/core/debaters/{person}?all=1");
    let default = support::router(pool.clone());
    let enabled = black_rod::app(support::state(pool).with_debater_profile_features(false, true));
    let label = Selector::parse("[role='img'][aria-label='Partner rounds distribution pie chart']")
        .unwrap();
    for (router, visible) in [(&default, false), (&enabled, true)] {
        let (status, _, body) = support::send(router, "GET", &path, &[], "").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Real Partner"));
        assert!(body.contains("Real Partnership"));
        assert!(!body.contains("Synthetic Partner"));
        assert!(!body.contains("Synthetic Partnership"));
        let document = Html::parse_document(&body);
        let chart = document.select(&label).next();
        assert_eq!(chart.is_some(), visible);
        assert_eq!(body.contains("Partner Breakdown"), visible);
        if let Some(chart) = chart {
            assert!(chart.attr("style").unwrap().contains("conic-gradient("));
            assert!(body.contains("Total partnered rounds: 2"));
        }
    }
}

#[tokio::test]
async fn profile_owner_can_save_a_valid_elo_override_without_editing_linked_profiles() {
    let (_directory, pool) = support::empty_sqlite().await;
    let owner = support::create_user(&pool, "profile-opt-owner").await;
    support::create_user(&pool, "profile-opt-other").await;
    let campus = school(&pool, "Profile University").await;
    let alternate = school(&pool, "Alternate School").await;
    let primary = profile(&pool, "Avery Owner", campus, None).await;
    let linked = profile(&pool, "Avery Owner", alternate, Some("2024")).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Avery Owner')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(primary)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET user_id=$1 WHERE id=$2")
        .bind(owner)
        .bind(primary)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let path = format!("/core/debater/{primary}/edit-profile/");
    let primary_page = format!("/core/debaters/{primary}");
    let alias_link = format!("/core/debaters/{linked}");
    let public = support::send(&app, "GET", &primary_page, &[], "").await;
    assert_eq!(public.0, StatusCode::OK);
    assert!(public.2.contains("Also Debated Under"));
    let public_html = Html::parse_document(&public.2);
    let selector = Selector::parse(&format!("a[href='{alias_link}']")).unwrap();
    assert_eq!(
        public_html
            .select(&selector)
            .next()
            .unwrap()
            .text()
            .collect::<String>(),
        "Avery Owner"
    );
    assert!(public.2.contains("(Alternate School)"));
    assert_eq!(
        support::send(&app, "GET", &path, &[], "").await.0,
        StatusCode::FOUND
    );
    let (browser, _) = Browser::signin_as(&app, "profile-opt-owner", false, "/").await;
    let (other, _) = Browser::signin_as(&app, "profile-opt-other", false, "/").await;
    let fields = |setting| {
        [
            ("first_name", "Avery"),
            ("last_name", "Owner"),
            ("status", "1"),
            ("first_season", ""),
            ("latest_season", ""),
            ("elo_manual_opt", setting),
        ]
    };
    let saved_settings = || {
        sqlx::query_scalar::<_, String>(
            "SELECT elo_manual_opt FROM core_debater WHERE id IN ($1,$2) ORDER BY id",
        )
        .bind(primary)
        .bind(linked)
        .fetch_all(&pool)
    };
    assert_eq!(
        other.submit(&app, &path, &fields("opt_out")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        browser
            .get(&app, &format!("/core/debater/{linked}/edit-profile/"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        browser.submit(&app, &path, &fields("invalid")).await.0,
        StatusCode::OK
    );
    assert_eq!(saved_settings().await.unwrap(), ["", ""]);
    let (status, headers, _) = browser.submit(&app, &path, &fields("opt_out")).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[header::LOCATION], primary_page);
    assert_eq!(saved_settings().await.unwrap(), ["opt_out", ""]);
    let edit = browser.get(&app, &path).await;
    assert_eq!(edit.0, StatusCode::OK);
    assert!(
        Html::parse_document(&edit.2)
            .select(
                &Selector::parse("select[name='elo_manual_opt'] option[value='opt_out'][selected]")
                    .unwrap()
            )
            .next()
            .is_some()
    );
}

#[tokio::test]
async fn public_directories_and_profiles_hide_synthetic_records() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Visible School").await;
    let hidden_school = school(&pool, "Synthetic School").await;
    let debater = profile(&pool, "Visible Debater", campus, Some("2026")).await;
    let partner = profile(&pool, "Visible Partner", campus, Some("2026")).await;
    let hidden_debater = profile(&pool, "Synthetic Debater", campus, Some("2026")).await;
    sqlx::query("UPDATE core_school SET synthetic=TRUE WHERE id=$1")
        .bind(hidden_school)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(hidden_debater)
        .execute(&pool)
        .await
        .unwrap();

    let add_team = |name: &'static str, synthetic| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',$2)
             RETURNING CAST(id AS BIGINT)",
        )
        .bind(name)
        .bind(synthetic)
        .fetch_one(&pool)
    };
    let team = add_team("Visible Team", false).await.unwrap();
    let hidden_team = add_team("Synthetic Team", true).await.unwrap();
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$3),($1,$4),($1,$5),($2,$3),($2,$5)",
    )
    .bind(team)
    .bind(hidden_team)
    .bind(debater)
    .bind(partner)
    .bind(hidden_debater)
    .execute(&pool)
    .await
    .unwrap();

    let app = support::router(pool);
    let get = async |path: &str| support::send(&app, "GET", path, &[], "").await;
    let links = Selector::parse("tbody a[href]").unwrap();
    for (directory, visible_id, hidden_id) in [
        ("schools", campus, hidden_school),
        ("debaters", debater, hidden_debater),
        ("teams", team, hidden_team),
    ] {
        let (status, _, body) = get(&format!("/core/{directory}/")).await;
        assert_eq!(status, StatusCode::OK, "{directory}");
        let visible = format!("/core/{directory}/{visible_id}");
        let hidden = format!("/core/{directory}/{hidden_id}");
        let document = Html::parse_document(&body);
        let hrefs: BTreeSet<_> = document
            .select(&links)
            .filter_map(|link| link.attr("href"))
            .collect();
        assert!(hrefs.contains(visible.as_str()), "missing {visible}");
        assert!(!hrefs.contains(hidden.as_str()), "exposed {hidden}");
        assert_eq!(get(&hidden).await.0, StatusCode::NOT_FOUND, "{hidden}");
        let missing = if directory == "schools" {
            "/core/schools/99999?season=2024".to_owned()
        } else {
            format!("/core/{directory}/99999")
        };
        assert_eq!(get(&missing).await.0, StatusCode::NOT_FOUND, "{missing}");
    }

    for query in [
        "search=Visible",
        &format!("school={campus}"),
        "name__icontains=visible",
    ] {
        let (status, _, body) = get(&format!("/core/teams/?{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}");
        let team_link = format!("/core/teams/{team}");
        let document = Html::parse_document(&body);
        assert!(
            document.select(&links).any(|link| {
                link.attr("href") == Some(team_link.as_str())
                    && link.text().collect::<String>().trim() == "Visible Team"
            }),
            "{query}"
        );
    }
    let (status, _, body) = get(&format!("/core/teams/{team}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Visible Partner"));
    assert!(!body.contains("Synthetic Debater"));
    let (status, _, body) = get(&format!("/core/debaters/{debater}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Visible Team"));
    assert!(!body.contains("Synthetic Team"));
    assert!(!body.contains("Synthetic Debater"));
}

#[tokio::test]
async fn public_debater_directory_filters_by_school_and_name() {
    let (_directory, pool) = support::empty_sqlite().await;
    let academy = school(&pool, "Northern Academy").await;
    let college = school(&pool, "Southern College").await;
    let alex = profile(&pool, "Alex Rivera", academy, Some("2026")).await;
    let sam = profile(&pool, "Sam Shah", academy, Some("2026")).await;
    let other = profile(&pool, "Alex Smith", college, Some("2026")).await;
    let app = support::router(pool);
    let names = Selector::parse("tbody td:nth-child(2) a[href^='/core/debaters/']").unwrap();
    let results = async |query: &str| {
        let path = format!("/core/debaters/{query}");
        let (status, _, body) = support::send(&app, "GET", &path, &[], "").await;
        assert_eq!(status, StatusCode::OK, "{path}");
        Html::parse_document(&body)
            .select(&names)
            .map(|name| {
                name.attr("href")
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .parse::<i64>()
                    .unwrap()
            })
            .collect::<BTreeSet<_>>()
    };

    assert_eq!(results("").await, BTreeSet::from([alex, sam, other]));
    assert!(results("?search=Alex").await.contains(&alex));
    assert_eq!(results("?q=alex").await, BTreeSet::from([alex, other]));
    assert_eq!(results("?q=Alex++Rivera").await, BTreeSet::from([alex]));
    assert_eq!(
        results("?q=northern+academy").await,
        BTreeSet::from([alex, sam])
    );
    assert_eq!(results(&format!("?q={sam}")).await, BTreeSet::from([sam]));
    assert_eq!(
        results(&format!("?q=Alex&school={college}")).await,
        BTreeSet::from([other])
    );
    assert!(results("?q=%25").await.is_empty());
    assert!(results("?q=_").await.is_empty());
    assert_eq!(
        results(&format!("?school={academy}")).await,
        BTreeSet::from([alex, sam])
    );
    assert_eq!(
        results("?school__name__icontains=college").await,
        BTreeSet::from([other])
    );
    assert_eq!(
        results("?first_name__icontains=alex").await,
        BTreeSet::from([alex, other])
    );
    assert_eq!(
        results(&format!("?school={academy}&first_name__icontains=alex")).await,
        BTreeSet::from([alex])
    );
    assert!(
        results(&format!("?school={college}&last_name__icontains=Rivera"))
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn debater_autocomplete_filters_by_school_and_permission() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Fixture Academy").await;
    let rival = school(&pool, "Another Academy").await;
    let visible = profile(&pool, "Jordan SearchFixture", campus, None).await;
    profile(&pool, "Casey SearchFixture", rival, None).await;
    let temporary = profile(&pool, "Pending SearchFixture", campus, None).await;
    let synthetic = profile(&pool, "Imported SearchFixture", campus, None).await;
    sqlx::query("UPDATE core_debater SET temporary=TRUE WHERE id=$1")
        .bind(temporary)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(synthetic)
        .execute(&pool)
        .await
        .unwrap();
    support::create_staff(&pool).await;
    support::create_user(&pool, "autocomplete-user").await;

    let app = support::router(pool);
    let (staff, _) = Browser::signin(&app, false, "/").await;
    let (regular, _) = Browser::signin_as(&app, "autocomplete-user", false, "/").await;
    let get = async |browser: Option<&Browser>, query: &str| {
        let url = format!("/core/debaters/autocomplete?{query}");
        let (status, headers, body) = match browser {
            Some(browser) => browser.get(&app, &url).await,
            None => support::send(&app, "GET", &url, &[], "").await,
        };
        assert_eq!(status, StatusCode::OK, "{url}: {body}");
        assert_eq!(headers[axum::http::header::VARY], "Cookie");
        serde_json::from_str::<Value>(&body).unwrap()["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|result| result["id"].as_str().unwrap().parse::<i64>().unwrap())
            .collect::<Vec<_>>()
    };
    for (browser, permitted) in [(None, false), (Some(&regular), false), (Some(&staff), true)] {
        for (id, synthetic_only, expected) in [
            (visible, false, true),
            (temporary, false, permitted),
            (synthetic, true, permitted),
            (synthetic, false, false),
        ] {
            let query = format!("q={id}&synthetic={}", u8::from(synthetic_only));
            let expected = expected.then_some(id).into_iter().collect::<Vec<_>>();
            assert_eq!(
                get(browser, &query).await,
                expected,
                "{query}, permitted={permitted}"
            );
        }
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", "SearchFixture")
        .append_pair("forward", &json!({"school":campus}).to_string())
        .finish();
    assert_eq!(get(None, &query).await, [visible]);
}

#[tokio::test]
async fn merge_suggestions_exclude_synthetic_and_pending_debaters() {
    let (_directory, pool) = support::empty_sqlite().await;
    let actor = support::create_staff(&pool).await;
    let home = school(&pool, "Merge Suggestion School").await;
    let empty = profile(&pool, "Morgan Carter", home, Some("2026")).await;
    let experienced = profile(&pool, "Morgan Carter", home, Some("2026")).await;
    let synthetic = profile(&pool, "Morgan Carter", home, Some("2026")).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE,temporary=TRUE WHERE id=$1")
        .bind(synthetic)
        .execute(&pool)
        .await
        .unwrap();
    let event = tournament(&pool, "Debater Award Fixture", home).await;
    sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)").bind(experienced).bind(event).execute(&pool).await.unwrap();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let path = "/core/admin/merge-suggestions/";
    let suggested = admin.get(&app, path).await;
    assert_eq!(suggested.0, StatusCode::OK);
    let rows = Selector::parse("tr[data-debater-one][data-debater-two]").unwrap();
    let doc = Html::parse_document(&suggested.2);
    let pairs: Vec<BTreeSet<i64>> = doc
        .select(&rows)
        .map(|row| {
            ["data-debater-one", "data-debater-two"]
                .map(|key| row.attr(key).unwrap().parse().unwrap())
                .into()
        })
        .collect();
    assert_eq!(pairs, [BTreeSet::from([empty, experienced])]);
    let low = empty.to_string();
    let high = experienced.to_string();
    let input = [
        ("debater_one", low.as_str()),
        ("debater_two", high.as_str()),
    ];
    let queued = admin.submit(&app, path, &input).await;
    assert_eq!(queued.0, StatusCode::OK);
    let result: Value = serde_json::from_str(&queued.2).unwrap();
    assert_eq!(result["success"], true);
    let duplicate = admin.submit(&app, path, &input).await;
    let result: Value = serde_json::from_str(&duplicate.2).unwrap();
    assert_eq!(result["success"], false);
    let requests = sqlx::query_as::<_, (i64, i64, i64)>("SELECT CAST(primary_debater_id AS BIGINT),CAST(secondary_debater_id AS BIGINT),CAST(requested_by_id AS BIGINT)
        FROM core_mergedebaterrequest WHERE status='pending'").fetch_all(&pool).await.unwrap();
    assert_eq!(requests, [(experienced, empty, actor)]);
    let updated = admin.get(&app, &format!("{path}?refresh=1")).await;
    assert_eq!(updated.0, StatusCode::OK);
    assert!(
        Html::parse_document(&updated.2)
            .select(&rows)
            .next()
            .is_none()
    );
}

const LINKS: &str = "/core/admin/debater-aliases/";

async fn memberships(pool: &AnyPool, start: i64, end: i64) -> Vec<Option<i64>> {
    sqlx::query_scalar("SELECT CAST(alias_group_id AS BIGINT) FROM core_debater WHERE id BETWEEN $1 AND $2 ORDER BY id")
        .bind(start).bind(end).fetch_all(pool).await.unwrap()
}

fn revision(markup: &str) -> String {
    let page = Html::parse_document(markup);
    page.select(&Selector::parse("input[name=revision]").unwrap())
        .next()
        .unwrap()
        .attr("value")
        .unwrap()
        .to_owned()
}

async fn link_profiles(app: &Router, browser: &Browser, a: i64, b: i64) -> String {
    let review = browser
        .get(app, &format!("{LINKS}?debater_one={a}&debater_two={b}"))
        .await;
    assert_eq!(review.0, StatusCode::OK);
    assert!(review.2.contains("Each keeps its own results"));
    let result = browser
        .submit(
            app,
            LINKS,
            &[
                ("action", "link"),
                ("debater_one", &a.to_string()),
                ("debater_two", &b.to_string()),
                ("revision", &revision(&review.2)),
            ],
        )
        .await;
    assert_eq!(result.0, StatusCode::FOUND);
    assert_eq!(
        result.1[header::LOCATION],
        format!("{LINKS}?debater_one={a}")
    );
    support::cookie(&result.1, "profile_link_undo")
        .unwrap()
        .0
        .to_owned()
}

fn proposed_aliases(markup: &str) -> Vec<BTreeSet<i64>> {
    let page = Html::parse_document(markup);
    let forms = Selector::parse("form:has(input[name='debater_one'])").unwrap();
    let people = Selector::parse("input[name='debater_one'], input[name='debater_two']").unwrap();
    page.select(&forms)
        .map(|form| {
            form.select(&people)
                .map(|input| input.attr("value").unwrap().parse().unwrap())
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn alias_suggestions_prioritize_known_seasons_and_combine_existing_groups() {
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let first = school(&pool, "Coverage North University").await;
    let second = school(&pool, "Coverage South University").await;
    let known_a = profile(&pool, "CoverageKnown AliasFixture", first, Some("2025")).await;
    let known_b = profile(&pool, "CoverageKnown AliasFixture", second, Some("2025")).await;
    let missing_a = profile(&pool, "CoverageMissing AliasFixture", first, None).await;
    let missing_b = profile(&pool, "CoverageMissing AliasFixture", second, None).await;
    let old_a = profile(&pool, "CoverageOld AliasFixture", first, Some("1999")).await;
    let old_b = profile(&pool, "CoverageOld AliasFixture", second, Some("1999")).await;
    sqlx::query("UPDATE core_debater SET recovered=TRUE WHERE id=$1")
        .bind(old_a)
        .execute(&pool)
        .await
        .unwrap();
    let known_pair = BTreeSet::from([known_a, known_b]);
    let missing_pair = BTreeSet::from([missing_a, missing_b]);
    let old_pair = BTreeSet::from([old_a, old_b]);

    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/admin/").await;
    let path = "/core/admin/debater-aliases/";
    let list = browser.get(&app, path).await;
    assert_eq!(list.0, StatusCode::OK);
    let pairs = proposed_aliases(&list.2);
    let first_position = pairs.iter().position(|pair| pair == &known_pair).unwrap();
    let second_position = pairs.iter().position(|pair| pair == &missing_pair).unwrap();
    assert!(first_position < second_position);
    assert_eq!(pairs.last(), Some(&old_pair));

    link_profiles(&app, &browser, known_a, known_b).await;
    link_profiles(&app, &browser, missing_a, missing_b).await;
    let prior = memberships(&pool, known_a, missing_b).await;
    let undo = link_profiles(&app, &browser, known_a, missing_a).await;
    let groups: Vec<i64> = sqlx::query_scalar(
        "SELECT CAST(alias_group_id AS BIGINT) FROM core_debater WHERE id IN ($1,$2,$3,$4)
         ORDER BY id",
    )
    .bind(known_a)
    .bind(known_b)
    .bind(missing_a)
    .bind(missing_b)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(groups.len(), 4);
    assert!(groups.iter().all(|group| *group == groups[0]));
    let labels: Vec<String> = sqlx::query_scalar(
        "SELECT label FROM core_debateraliasgroup WHERE label LIKE 'Coverage% AliasFixture'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(labels, ["CoverageKnown AliasFixture"]);

    let list = browser.get(&app, path).await;
    assert_eq!(list.0, StatusCode::OK);
    let pairs = proposed_aliases(&list.2);
    assert!(!pairs.contains(&known_pair));
    assert!(!pairs.contains(&missing_pair));
    browser
        .submit(&app, path, &[("action", "undo"), ("undo", &undo)])
        .await;
    assert_eq!(memberships(&pool, known_a, missing_b).await, prior);
}

#[tokio::test]
async fn school_admin_merge_request_requires_privileged_review_and_preserves_audit_names() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let reviewer = support::create_staff(&pool).await;
    let requester: i64 = sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
         is_active,is_staff,is_superuser,can_view_private_videos)
         SELECT 'coverage-requester',password,'merge@example.invalid','','',CURRENT_TIMESTAMP,
                TRUE,FALSE,FALSE,FALSE FROM core_user WHERE id=$1 RETURNING CAST(id AS BIGINT)",
    )
    .bind(reviewer)
    .fetch_one(&pool)
    .await
    .unwrap();
    let campus = school(&pool, "Coverage Merge School").await;
    sqlx::query(
        r#"INSERT INTO core_schooladmin (created_at,school_id,user_id,"primary")
           VALUES (CURRENT_TIMESTAMP,$1,$2,TRUE)"#,
    )
    .bind(campus)
    .bind(requester)
    .execute(&pool)
    .await
    .unwrap();
    let primary = profile(&pool, "CoverageMerge Keep", campus, Some("2026")).await;
    let duplicate = profile(&pool, "CoverageMerge Duplicate", campus, Some("2025")).await;
    profile(&pool, "CoverageMerge Archived", campus, Some("2024")).await;
    let synthetic = profile(&pool, "CoverageMerge Synthetic", campus, Some("2026")).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE,temporary=TRUE WHERE id=$1")
        .bind(synthetic)
        .execute(&pool)
        .await
        .unwrap();

    let app = support::router(pool.clone());
    let create = "/core/merge-debaters/request/";
    let review = "/core/merge-debaters/review/";
    let anonymous = support::send(&app, "GET", create, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::FOUND);
    assert_eq!(
        anonymous.1[header::LOCATION],
        format!("/auth/login?next={create}")
    );
    let (school_admin, _) = Browser::signin_as(&app, "coverage-requester", false, "/").await;
    let form = school_admin.get(&app, create).await;
    assert_eq!(form.0, StatusCode::OK);
    assert!(!form.2.contains("CoverageMerge Keep"));
    assert_eq!(
        school_admin.get(&app, review).await.0,
        StatusCode::FORBIDDEN
    );

    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", "CoverageMerge")
        .append_pair("forward", &json!({"school": campus}).to_string())
        .finish();
    let search = school_admin
        .get(&app, &format!("/core/debaters/autocomplete/merge?{query}"))
        .await;
    assert_eq!(search.0, StatusCode::OK);
    let payload: Value = serde_json::from_str(&search.2).unwrap();
    let actual_ids: BTreeSet<&str> = payload["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["id"].as_str().unwrap())
        .collect();
    let primary_value = primary.to_string();
    let duplicate_value = duplicate.to_string();
    assert_eq!(
        actual_ids,
        BTreeSet::from([primary_value.as_str(), duplicate_value.as_str()])
    );

    let school_value = campus.to_string();
    let request_fields = [
        ("school_one", school_value.as_str()),
        ("school_two", school_value.as_str()),
        ("debater_one", primary_value.as_str()),
        ("debater_two", duplicate_value.as_str()),
        ("keep_debater", "debater_one"),
    ];
    assert_eq!(
        school_admin.submit(&app, create, &request_fields).await.0,
        StatusCode::FOUND
    );
    let repeated = school_admin.submit(&app, create, &request_fields).await;
    assert_eq!(repeated.0, StatusCode::OK);
    let pending: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT CAST(id AS BIGINT),primary_school_name,secondary_school_name
         FROM core_mergedebaterrequest WHERE requested_by_id=$1 AND status='pending'",
    )
    .bind(requester)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(pending.len(), 1);
    let (request, first_school, second_school) = &pending[0];
    assert_eq!(first_school, "Coverage Merge School");
    assert_eq!(second_school, first_school);
    let selected: (i64, i64, String, String) = sqlx::query_as(
        "SELECT CAST(primary_debater_id AS BIGINT),CAST(secondary_debater_id AS BIGINT),
                primary_name,secondary_name FROM core_mergedebaterrequest WHERE id=$1",
    )
    .bind(request)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        selected,
        (
            primary,
            duplicate,
            "CoverageMerge Keep".into(),
            "CoverageMerge Duplicate".into()
        )
    );
    let request_value = request.to_string();
    let approval = [
        ("action", "approve"),
        ("request_id", request_value.as_str()),
    ];
    assert_eq!(
        school_admin.submit(&app, review, &approval).await.0,
        StatusCode::FORBIDDEN
    );
    let (superuser, _) = Browser::signin(&app, false, "/").await;
    assert_eq!(superuser.get(&app, review).await.0, StatusCode::OK);
    assert_eq!(
        superuser.submit(&app, review, &approval).await.0,
        StatusCode::FOUND
    );

    let saved: (String, String, Option<i64>, i64) = sqlx::query_as(
        "SELECT status,secondary_name,CAST(secondary_debater_id AS BIGINT),
         CAST(processed_by_id AS BIGINT) FROM core_mergedebaterrequest WHERE id=$1",
    )
    .bind(request)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        saved,
        (
            "approved".into(),
            "CoverageMerge Duplicate".into(),
            None,
            reviewer
        )
    );
    let remaining: Vec<i64> =
        sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_debater WHERE id IN ($1,$2)")
            .bind(primary)
            .bind(duplicate)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, [primary]);
}

#[tokio::test]
async fn debater_forms_normalize_names_and_only_keep_regions_with_an_outreach_opt_in() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Fixture Directory University").await;
    let another = school(&pool, "Fixture Other Campus").await;
    let alternate = profile(&pool, "Jamie North", another, Some("2026")).await;
    sqlx::query("UPDATE core_debater SET status=2, dino_to_contact_opt_in=TRUE,region='[\"north\"]' WHERE id=$1")
        .bind(alternate).execute(&pool).await.unwrap();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let campus_id = campus.to_string();
    let create = async |first: &str, last: &str| {
        let result = admin
            .submit(
                &app,
                "/core/debaters/create",
                &[
                    ("first_name", first),
                    ("last_name", last),
                    ("school", campus_id.as_str()),
                ],
            )
            .await;
        assert_eq!(result.0, StatusCode::FOUND, "{}", result.2);
        let location = result.1[header::LOCATION].to_str().unwrap().to_owned();
        let id = location.rsplit('/').next().unwrap().parse::<i64>().unwrap();
        (location, id)
    };
    let (canonical, profile) = create("  <i title='a>b'>Riley</i>  ", "<b>West</b>").await;
    let (_, fallback) = create("<b></b>", "  <em>Entry</em>   ").await;
    assert_eq!(canonical, format!("/core/debaters/{profile}"));
    let public = async |id| directory_json(&app, &format!("/api/debaters/{id}/detail/")).await;
    let created = public(profile).await;
    assert_eq!(created["debater"]["name"], "Riley West");
    assert_eq!(created["debater"]["first_name"], "Riley");
    assert_eq!(created["debater"]["last_name"], "West");
    assert_eq!(created["debater"]["status_code"], 1);
    assert_eq!(created["debater"]["school"]["id"], campus);
    assert_eq!(public(fallback).await["debater"]["name"], "Removed Entry");

    sqlx::query("UPDATE core_debater SET status=0 WHERE id=$1")
        .bind(fallback)
        .execute(&pool)
        .await
        .unwrap();
    let rows = Selector::parse("table tbody a[href]").unwrap();
    for (status, id) in [(0, fallback), (1, profile)] {
        let (code, _, markup) = admin
            .get(
                &app,
                &format!("/core/debaters/?school={campus}&status={status}"),
            )
            .await;
        assert_eq!(code, StatusCode::OK);
        let page = Html::parse_document(&markup);
        let paths: BTreeSet<_> = page
            .select(&rows)
            .filter_map(|link| link.attr("href"))
            .filter(|path| path.starts_with("/core/debaters/"))
            .collect();
        let found = format!("/core/debaters/{id}");
        assert_eq!(paths, BTreeSet::from([found.as_str()]));
    }

    let edit = format!("/core/debater/{profile}/edit-profile/");
    let update = async |opted_in| {
        let mut fields = vec![
            ("first_name", "Riley"),
            ("last_name", "West"),
            ("status", "2"),
            ("first_season", "2026"),
            ("latest_season", "2026"),
            ("region", "west"),
        ];
        if opted_in {
            fields.push(("dino_to_contact_opt_in", "on"));
        }
        let (status, _, body) = admin.submit(&app, &edit, &fields).await;
        assert_eq!(status, StatusCode::FOUND, "{body}");
    };
    let stored = async || {
        let (flag, regions): (i64, String) = sqlx::query_as(
            "SELECT CAST(dino_to_contact_opt_in AS BIGINT),CAST(region AS TEXT) FROM core_debater WHERE id=$1",
        ).bind(profile).fetch_one(&pool).await.unwrap();
        (flag, serde_json::from_str::<Value>(&regions).unwrap())
    };
    update(false).await;
    assert_eq!(stored().await, (0, json!([])));
    update(true).await;
    assert_eq!(stored().await, (1, json!(["west"])));
    assert_eq!(public(profile).await["debater"]["region_display"], "West");
    for (region, id) in [("west", profile), ("north", alternate)] {
        let (status, _, markup) = admin
            .get(&app, &format!("/core/dino-tos/?region={region}"))
            .await;
        assert_eq!(status, StatusCode::OK);
        let page = Html::parse_document(&markup);
        let paths: BTreeSet<_> = page
            .select(&rows)
            .filter_map(|link| link.attr("href"))
            .filter(|path| path.starts_with("/core/debaters/"))
            .collect();
        let found = format!("/core/debaters/{id}");
        assert_eq!(paths, BTreeSet::from([found.as_str()]));
    }
    update(false).await;
    assert_eq!(stored().await, (0, json!([])));
    let final_profile = public(profile).await;
    assert!(final_profile["debater"].get("region_display").is_none());
    assert!(final_profile["debater"].get("regions").is_none());
    let last_only = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_debater (first_name,last_name,status,school_id,dino_judge_contact_opt_in,
            dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
         VALUES ('','Only Last',1,$1,FALSE,FALSE,'[]',FALSE,'',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(campus)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(public(last_only).await["debater"]["name"], "Only Last");
}

#[tokio::test]
async fn profile_partner_links_escape_names_and_handle_solo_rosters() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Profile Partner University").await;
    let partner_school = school(&pool, "<em>Partner School</em>").await;
    let person = profile(&pool, "Fixture Owner", campus, Some("2025")).await;
    let partner = profile(
        &pool,
        "<b>Partner</b> Example",
        partner_school,
        Some("2025"),
    )
    .await;
    let duo = tournament(&pool, "Two Person Open", campus).await;
    let solo = tournament(&pool, "Solo Open", campus).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic)
                 VALUES (1,'Two Person Team','',FALSE),(2,'Solo Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$1)")
        .bind(person)
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
         VALUES ($1,1,1,1,TRUE,FALSE),($2,2,1,1,TRUE,FALSE)",
    )
    .bind(duo).bind(solo).execute(&pool).await.unwrap();
    let app = support::router(pool);
    let (status, _, markup) = support::send(
        &app,
        "GET",
        &format!("/core/debaters/{person}?all=1"),
        &[],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let doc = Html::parse_document(&markup);
    let partner_links = Selector::parse(&format!("a[href='/core/debaters/{partner}']")).unwrap();
    let school_links =
        Selector::parse(&format!("a[href='/core/schools/{partner_school}']")).unwrap();
    let tags = Selector::parse("em,b").unwrap();
    let links: Vec<_> = doc.select(&partner_links).collect();
    assert!(links.len() >= 2);
    for link in links {
        assert_eq!(link.text().collect::<String>(), "<b>Partner</b> Example");
        assert!(link.select(&tags).next().is_none());
    }
    let school = doc.select(&school_links).next().unwrap();
    assert_eq!(school.text().collect::<String>(), "<em>Partner School</em>");
    assert!(school.select(&tags).next().is_none());
    assert!(
        doc.root_element()
            .text()
            .any(|text| text.contains("NO PARTNER"))
    );
}

#[tokio::test]
async fn team_directory_escapes_stored_names_and_keeps_single_and_two_person_rosters() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Fixture Team School").await;
    let first = profile(&pool, "Example Speaker", campus, Some("2026")).await;
    let other = profile(&pool, "Plain Partner", campus, Some("2026")).await;
    let literal = "<b>Example</b> & Co";
    sqlx::query("UPDATE core_debater SET first_name=$1,last_name='' WHERE id=$2")
        .bind(literal)
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Solo Fixture','',FALSE),(2,'Duo Fixture','',FALSE)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(2,$1),(2,$2)")
        .bind(first)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool);
    let (status, _, markup) = support::send(&app, "GET", "/core/teams/", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    let page = Html::parse_document(&markup);
    let team_rows = Selector::parse("table tbody tr").unwrap();
    let links = Selector::parse("a[href]").unwrap();
    let tags = Selector::parse("b").unwrap();
    let debater_link = format!("/core/debaters/{first}");
    for (team_id, name, count) in [(1, "Solo Fixture", 1), (2, "Duo Fixture", 2)] {
        let team_link = format!("/core/teams/{team_id}");
        let row = page
            .select(&team_rows)
            .find(|row| {
                row.select(&links).any(|link| {
                    link.attr("href") == Some(team_link.as_str())
                        && link.text().collect::<String>() == name
                })
            })
            .unwrap();
        let roster: Vec<_> = row
            .select(&links)
            .filter(|link| link.attr("href").unwrap().starts_with("/core/debaters/"))
            .collect();
        assert_eq!(roster.len(), count);
        let stored = roster
            .iter()
            .find(|link| link.attr("href") == Some(debater_link.as_str()))
            .unwrap();
        assert_eq!(stored.text().collect::<String>(), literal);
        assert!(stored.select(&tags).next().is_none());
        if count == 2 {
            assert!(
                roster
                    .iter()
                    .any(|link| link.text().collect::<String>() == "Plain Partner")
            );
        }
        let api = directory_json(&app, &format!("/api/teams/{team_id}/detail/")).await;
        assert_eq!(api["team"]["name"], name);
        assert_eq!(api["team"]["hybrid"], false);
        assert_eq!(api["team"]["debaters"].as_array().unwrap().len(), count);
    }
}

#[tokio::test]
async fn tied_speakers_keep_the_first_rank_on_both_pages_and_in_both_divisions() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Tie Fixture School").await;
    let event = tournament(&pool, "Tie Fixture Open", campus).await;
    let mut people = Vec::new();
    for first in ["Alice", "Bob", "Caroline", "Devin", "Eva", "Frank", "Greta"] {
        let name = format!("{first} Example");
        people.push(profile(&pool, &name, campus, Some("2025")).await);
    }
    let places = [1, 7, 8, 9, 10, 11, 14];
    let flags = [true, false, true, false, true, true, true];
    for division in [0, 1] {
        for (i, &person) in people.iter().enumerate() {
            sqlx::query(
                "INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
                 VALUES ($1,$2,$3,$4,$5,FALSE,FALSE)",
            )
            .bind(person)
            .bind(event)
            .bind(division)
            .bind(places[i])
            .bind(flags[i])
            .execute(&pool)
            .await
            .unwrap();
        }
    }
    let app = support::router(pool);
    let data = directory_json(&app, &format!("/api/tournaments/{event}/detail/")).await;
    let ranks = [1, 7, 7, 9, 9, 9, 14];
    let tied = [false, true, true, true, true, true, false];
    for division in ["novice", "varsity"] {
        let results = &data["speaker_awards"][division];
        for (i, &rank) in ranks.iter().enumerate() {
            assert_eq!(results[i]["place"], places[i]);
            assert_eq!(results[i]["tie"], flags[i]);
            assert_eq!(results[i]["display_place"], rank);
            assert_eq!(results[i]["tie_display"], tied[i]);
        }
    }
    for (i, person) in people.iter().enumerate() {
        let path = format!("/core/debaters/{person}?all=1");
        let (status, _, body) = support::send(&app, "GET", &path, &[], "").await;
        assert_eq!(status, StatusCode::OK);
        let document = Html::parse_document(&body);
        let award = Selector::parse(".recorded-rounds tbody tr td.short-row:nth-child(3)").unwrap();
        let expected = [
            "1st",
            "7th (Tie)",
            "7th (Tie)",
            "9th (Tie)",
            "9th (Tie)",
            "9th (Tie)",
            "14th",
        ][i];
        let labels: Vec<_> = document
            .select(&award)
            .map(|cell| cell.text().collect::<String>().trim().to_owned())
            .collect();
        assert_eq!(labels, [expected, expected]);
    }
}

#[tokio::test]
async fn debater_forms_review_links_and_preserve_the_group_on_later_edits() {
    let (_dir, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    exercise_profile_links(&pool).await;
}

pub(super) async fn exercise_profile_links(pool: &AnyPool) {
    let campus = school(pool, "Profile Link College").await;
    let anchor = profile(pool, "Robin Fields", campus, Some("2018")).await;
    let other = profile(pool, "Robyn Field", campus, Some("2023")).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let create = format!("/core/debaters/create?link_to={anchor}");
    let initial = admin.get(&app, &create).await;
    assert_eq!(initial.0, StatusCode::OK);
    let has_target = |body: &str| {
        let selector = Selector::parse(&format!(
            "#id_existing_debater option[value='{anchor}'][selected]"
        ))
        .unwrap();
        Html::parse_document(body)
            .select(&selector)
            .next()
            .is_some()
    };
    assert!(has_target(&initial.2));
    assert!(initial.2.contains("value=\"Robin\""));
    assert!(!initial.2.contains("id_alias_group"));
    let fields = [
        ("first_name", "R."),
        ("last_name", "Field"),
        ("school", &campus.to_string()),
        ("existing_debater", &anchor.to_string()),
    ];
    let missing = admin
        .submit(&app, &create, &[fields[0], fields[1], fields[3]])
        .await;
    assert!(missing.2.contains("This field is required.") && has_target(&missing.2));
    let saved = admin.submit(&app, &create, &fields).await;
    assert_eq!(saved.0, StatusCode::FOUND);
    let created: i64 = sqlx::query_scalar(
        "SELECT CAST(id AS BIGINT) FROM core_debater
        WHERE school_id=$1 AND first_name='R.' AND last_name='Field'",
    )
    .bind(campus)
    .fetch_one(pool)
    .await
    .unwrap();
    let review = |first, second| format!("{LINKS}?debater_one={first}&debater_two={second}");
    assert_eq!(saved.1[header::LOCATION], review(anchor, created));
    assert_eq!(memberships(pool, anchor, created).await, [None, None, None]);
    link_profiles(&app, &admin, anchor, created).await;
    let initial_group = memberships(pool, anchor, created).await;
    assert!(has_target(&admin.get(&app, &create).await.2));
    let edit = format!("/core/debaters/{created}/edit");
    let update = admin.submit(&app, &edit, &fields[..3]).await;
    assert_eq!(update.0, StatusCode::FOUND);
    assert_eq!(memberships(pool, anchor, created).await, initial_group);
    let invalid = admin.submit(&app, &edit, &fields).await;
    assert!(invalid.2.contains("These profiles are already linked."));
    let mut fields = fields;
    let id = other.to_string();
    fields[3].1 = &id;
    let update = admin.submit(&app, &edit, &fields).await;
    assert_eq!(update.1[header::LOCATION], review(other, created));
    assert_eq!(memberships(pool, anchor, created).await, initial_group);
    let token = link_profiles(&app, &admin, other, created).await;
    assert_eq!(
        memberships(pool, anchor, created).await,
        [initial_group[0]; 3]
    );
    admin
        .submit(&app, LINKS, &[("action", "undo"), ("undo", &token)])
        .await;
    assert_eq!(memberships(pool, anchor, created).await, initial_group);
    // Removing the last link retires its group. Undo must restore the same
    // group ID, including on PostgreSQL where it is an identity column.
    let path = format!("{LINKS}?debater_one={anchor}");
    let remove = admin
        .submit(
            &app,
            LINKS,
            &[
                ("action", "unlink"),
                ("debater_one", &anchor.to_string()),
                ("debater_two", &created.to_string()),
                ("revision", &revision(&admin.get(&app, &path).await.2)),
            ],
        )
        .await;
    assert_eq!(memberships(pool, anchor, created).await, [None; 3]);
    let undo = support::cookie(&remove.1, "profile_link_undo").unwrap().0;
    admin
        .submit(&app, LINKS, &[("action", "undo"), ("undo", undo)])
        .await;
    assert_eq!(memberships(pool, anchor, created).await, initial_group);
}

#[tokio::test]
async fn profile_links_search_review_relink_and_undo_are_scoped_to_the_selected_profiles() {
    let (_dir, pool) = support::empty_sqlite().await;
    let staff = support::create_staff(&pool).await;
    sqlx::query("INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
        is_active,is_staff,is_superuser,can_view_private_videos)
        SELECT 'regular', password,'','','',CURRENT_TIMESTAMP,TRUE,TRUE,FALSE,FALSE FROM core_user WHERE id=$1")
        .bind(staff).execute(&pool).await.unwrap();
    let campus = school(&pool, "Lakeside Academy").await;
    let one = profile(&pool, "Charlie Finch", campus, Some("2025")).await;
    let two = profile(&pool, "Robin Wren", campus, Some("2012")).await;
    let three = profile(&pool, "Rae Wren", campus, None).await;
    let synthetic = profile(&pool, "Synthetic Wren", campus, None).await;
    let temporary = profile(&pool, "Temporary Wren", campus, None).await;
    sqlx::query("UPDATE core_debater SET synthetic=id=$1, temporary=id=$2, recovered=id=$3")
        .bind(synthetic)
        .bind(temporary)
        .bind(two)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (ordinary, _) = Browser::signin_as(&app, "regular", false, "/").await;
    let detail = format!("/core/debaters/{one}");
    let path = format!("{LINKS}?debater_one={one}");
    assert_eq!(ordinary.get(&app, &path).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        ordinary.submit(&app, LINKS, &[]).await.0,
        StatusCode::FORBIDDEN
    );
    assert!(!ordinary.get(&app, &detail).await.2.contains(&path));
    assert!(admin.get(&app, &detail).await.2.contains(&path));
    for q in [
        "wren+lake".to_owned(),
        format!("%23{two}"),
        format!("https%3A%2F%2Fexample.invalid%2Fcore%2Fdebaters%2F{two}%3Fseason%3D2012"),
    ] {
        let matches = admin.get(&app, &format!("{path}&q={q}")).await;
        assert!(matches.2.contains("Robin Wren"));
        assert!(matches.2.contains("Recovered"));
        assert!(!matches.2.contains("Temporary Wren"));
        assert!(!matches.2.contains("Synthetic Wren"));
    }
    assert!(
        !admin
            .get(&app, &format!("{path}&q=%25"))
            .await
            .2
            .contains("Robin Wren")
    );
    let stale = revision(
        &admin
            .get(&app, &format!("{path}&debater_two={three}"))
            .await
            .2,
    );
    for invalid in [one, temporary, synthetic, 999999] {
        let invalid = admin
            .get(&app, &format!("{path}&debater_two={invalid}"))
            .await;
        assert!(!invalid.2.contains("value=\"link\""));
    }
    sqlx::query("UPDATE core_debater SET first_name='Raye' WHERE id=$1")
        .bind(three)
        .execute(&pool)
        .await
        .unwrap();
    admin
        .submit(
            &app,
            LINKS,
            &[
                ("action", "link"),
                ("debater_one", &one.to_string()),
                ("debater_two", &three.to_string()),
                ("revision", &stale),
            ],
        )
        .await;
    assert_eq!(memberships(&pool, one, three).await, [None; 3]);
    let stale = revision(
        &admin
            .get(&app, &format!("{path}&debater_two={three}"))
            .await
            .2,
    );
    let old_undo = link_profiles(&app, &admin, one, two).await;
    let once = memberships(&pool, one, three).await;
    assert!(once[0].is_some() && once[0] == once[1] && once[2].is_none());
    let public = support::send(&app, "GET", &detail, &[], "").await.2;
    assert!(public.contains("Also Debated Under") && public.contains("Robin Wren"));
    assert!(!public.contains("Manage linked profiles"));
    let linked = admin.get(&app, &format!("{path}&q=Wren")).await.2;
    assert_eq!(linked.matches("Review link with").count(), 1);
    admin
        .submit(
            &app,
            LINKS,
            &[
                ("action", "link"),
                ("debater_one", &one.to_string()),
                ("debater_two", &three.to_string()),
                ("revision", &stale),
            ],
        )
        .await;
    assert_eq!(memberships(&pool, one, three).await, once);
    link_profiles(&app, &admin, one, three).await;
    let all = memberships(&pool, one, three).await;
    assert_eq!(all, vec![once[0]; 3]);
    admin
        .submit(&app, LINKS, &[("action", "undo"), ("undo", &old_undo)])
        .await;
    assert_eq!(memberships(&pool, one, three).await, all);
    let remove = admin
        .submit(
            &app,
            LINKS,
            &[
                ("action", "unlink"),
                ("debater_one", &one.to_string()),
                ("debater_two", &two.to_string()),
                ("revision", &revision(&admin.get(&app, &path).await.2)),
            ],
        )
        .await;
    assert_eq!(
        memberships(&pool, one, three).await,
        vec![once[0], None, once[0]]
    );
    let undo = support::cookie(&remove.1, "profile_link_undo").unwrap().0;
    admin
        .submit(&app, LINKS, &[("action", "undo"), ("undo", undo)])
        .await;
    assert_eq!(memberships(&pool, one, three).await, all);
}

#[tokio::test]
async fn linked_school_counts_distinct_tournaments_across_profiles_and_preserves_recorded_schools()
{
    let (_dir, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let brief = school(&pool, "Brief College").await;
    let frequent = school(&pool, "Frequent University").await;
    let former = profile(&pool, "Echo Former", brief, Some("2026")).await;
    let current = profile(&pool, "Echo Transfer", frequent, Some("2024")).await;
    let extra = profile(&pool, "Echo Alternate", frequent, Some("2023")).await;
    let one = tournament(&pool, "First", brief).await;
    let two = tournament(&pool, "Second", brief).await;
    let three = tournament(&pool, "Third", frequent).await;
    sqlx::raw_sql(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES
        (1,'Former Team','',FALSE),(2,'Other Team','',FALSE),(3,'Imported Team','',TRUE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(3,$2)")
        .bind(former)
        .bind(current)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,1,2,$1,'','manual','{}','P1','prelim'), (2,2,1,2,$1,'','manual','{}','P2','prelim'),
               (1,1,2,3,$2,'import-1','manual','{}','P1','prelim'),(1,0,1,2,$3,'','manual','{}','P1','prelim')")
        .bind(one).bind(two).bind(three).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES (1,$1,1,1,TRUE,FALSE)").bind(one).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$3,1,1,FALSE,TRUE,FALSE),($2,$4,1,1,FALSE,TRUE,FALSE)")
        .bind(former).bind(extra).bind(one).bind(three).execute(&pool).await.unwrap();
    // Warm the public pages on a separate worker before editing any links.
    let app = support::router(pool.clone());
    let reader = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let grid = async |q: &str| {
        let result = admin
            .get(&app, &format!("/immaculate-grid/search/?q={q}"))
            .await;
        assert_eq!(result.0, StatusCode::OK);
        serde_json::from_str::<Value>(&result.2).unwrap()["results"][0].clone()
    };
    let get = async |path: &str| {
        let result = support::send(&reader, "GET", path, &[], "").await;
        assert_eq!(result.0, StatusCode::OK, "{path}");
        result.2
    };
    let detail = format!("/core/debaters/{former}");
    assert!(get(&detail).await.contains("Brief College"));
    assert!(
        get(&format!("/core/debaters/?id={former}"))
            .await
            .contains("Brief College")
    );
    assert!(
        get("/search/?q=Echo+Former")
            .await
            .contains("Brief College")
    );
    assert!(get("/stats/").await.contains("Brief College"));
    link_profiles(&app, &admin, former, current).await;
    // One event each despite multiple ballots and awards. The latest school wins a tie.
    assert_eq!(grid("Echo+Transfer").await["school"], "Brief College");
    let undo = link_profiles(&app, &admin, former, extra).await;
    for (q, id) in [
        ("Echo+Transfer", current),
        ("Echo+Alternate", extra),
        ("Echo+Former", former),
    ] {
        let row = grid(q).await;
        assert_eq!(row["id"], id);
        assert_eq!(row["school"], "Frequent University");
    }
    let profile = get(&detail).await;
    assert!(profile.contains("Echo Former, Frequent University"));
    assert!(profile.contains("Results here are for"));
    assert!(profile.contains("Brief College"));
    let cell_text = |markup: &str, selector: &str| {
        Html::parse_document(markup)
            .select(&Selector::parse(selector).unwrap())
            .next()
            .expect("school cell")
            .text()
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let search = get("/search/?q=Echo+Former").await;
    assert_eq!(
        cell_text(
            &search,
            &format!("tbody td > a[href='/core/schools/{frequent}']")
        ),
        "Frequent University"
    );
    let directory = get(&format!("/core/debaters/?id={former}")).await;
    assert_eq!(
        cell_text(&directory, "tbody tr td:nth-child(4)"),
        "Frequent University"
    );
    let filtered = get(&format!(
        "/core/debaters/?school={frequent}&school__name__icontains=Frequent&sort=school_name"
    ))
    .await;
    let doc = Html::parse_document(&filtered);
    let school_cells = Selector::parse("tbody tr td:nth-child(4)").unwrap();
    assert_eq!(doc.select(&school_cells).count(), 3);
    assert!(
        doc.select(&school_cells)
            .all(|c| c.text().collect::<String>().trim() == "Frequent University")
    );
    let results = get("/core/debaters/partnership-paths/autocomplete/?q=Echo+Former").await;
    assert!(results.contains("Echo Former (Frequent University)"));
    let picker = get("/core/debaters/autocomplete?q=Echo+Former").await;
    let picker: Value = serde_json::from_str(&picker).unwrap();
    let former_id = former.to_string();
    let choice = picker["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == former_id)
        .unwrap();
    assert_eq!(
        choice["text"],
        format!("<{former}> Echo Former (Frequent University) · Brief College profile")
    );
    assert_eq!(choice["text"], choice["selected_text"]);
    let stats = get("/stats/").await;
    assert_eq!(
        cell_text(
            &stats,
            &format!("tbody tr:has(a[href='/core/debaters/{former}']) td:nth-child(3) a")
        ),
        "Frequent University"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(school_id AS BIGINT) FROM core_debater WHERE id=$1"
        )
        .bind(former)
        .fetch_one(&pool)
        .await
        .unwrap(),
        brief
    );
    admin
        .submit(&app, LINKS, &[("action", "undo"), ("undo", &undo)])
        .await;
    assert_eq!(grid("Echo+Transfer").await["school"], "Brief College");
    assert!(!get(&detail).await.contains("Results here are for"));
    assert_eq!(
        cell_text(
            &get("/stats/").await,
            &format!("tbody tr:has(a[href='/core/debaters/{former}']) td:nth-child(3) a")
        ),
        "Brief College"
    );
}
