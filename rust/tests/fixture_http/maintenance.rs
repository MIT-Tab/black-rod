use std::{collections::BTreeMap, fs};

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

#[tokio::test]
async fn short_name_audit_counts_each_award_once_and_keeps_schools_without_any() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    sqlx::raw_sql(
        "INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
            VALUES (1,'Awarded College','',TRUE,FALSE,FALSE),
                   (2,'Second College','second college',TRUE,FALSE,FALSE),
                   (3,'Quiet College','',TRUE,FALSE,FALSE),
                   (4,'Named College','Named',TRUE,FALSE,FALSE),
                   (5,'Temporary College','',TRUE,TRUE,FALSE);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut people = Vec::new();
    for (name, campus) in [
        ("Ada One", 1),
        ("Ben Two", 1),
        ("Cal Three", 2),
        ("Dee Four", 4),
    ] {
        people.push(profile(&pool, name, campus, None).await);
    }
    let team: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ('Pair','',FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    // Two members from one school share the team's award, so it counts once there.
    for person in &people[..3] {
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(team)
            .bind(person)
            .execute(&pool)
            .await
            .unwrap();
    }
    let zero = "marker_one,marker_two,marker_three,marker_four,marker_five,marker_six,place,tied";
    for (table, owner, id, season) in [
        ("core_toty", "team_id", team, "2024"),
        ("core_toty", "team_id", team, "2025"),
        ("core_soty", "debater_id", people[0], "2025"),
        ("core_soty", "debater_id", people[1], "2025"),
        ("core_soty", "debater_id", people[3], "2025"),
        ("core_noty", "debater_id", people[1], "2024"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} (season,points,{owner},{zero}) VALUES ($1,5,$2,0,0,0,0,0,0,1,FALSE)"
        )))
        .bind(season)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    }
    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (status, _, html) = admin.get(&app, "/core/admin/school-short-names/").await;
    assert_eq!(status, StatusCode::OK);
    let page = scraper::Html::parse_document(&html);
    let cell = scraper::Selector::parse("td.text-center").unwrap();
    let counts: Vec<Vec<i64>> = page
        .select(&scraper::Selector::parse("tbody tr").unwrap())
        .map(|row| {
            row.select(&cell)
                .filter_map(|cell| cell.text().collect::<String>().trim().parse().ok())
                .collect()
        })
        .filter(|counts: &Vec<i64>| !counts.is_empty())
        .collect();
    // TOTY, SOTY, NOTY, online quals, COTY, total. Most appearances first.
    assert_eq!(
        counts,
        [
            vec![2, 2, 1, 0, 0, 5],
            vec![2, 0, 0, 0, 0, 2],
            vec![0, 0, 0, 0, 0, 0],
        ]
    );
}

#[tokio::test]
async fn canonical_export_selects_current_results_and_preserves_related_identities() {
    let (files, pool) = support::empty_sqlite().await;
    sqlx::raw_sql(
        "INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
            VALUES (1,'Host University','Host',TRUE,FALSE,FALSE),
                   (2,'Other College','Other',TRUE,FALSE,FALSE),
                   (3,'Unrelated School','Unrelated',TRUE,FALSE,FALSE),
                   (4,'Partner Institute','Partner',TRUE,FALSE,FALSE);
         INSERT INTO core_schoollookup (server_name,school_id)
            VALUES ('hostu',1),('unrelated',3);
         INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Alex Smith');
         INSERT INTO core_debater (id,first_name,last_name,status,school_id,first_season,latest_season,
                alias_group_id,dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,
                elo_manual_opt,synthetic)
            VALUES (1,'Alex','Smith',1,1,'2021','2024',1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (2,'Blair','Jones',1,2,'2021','2024',NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (3,'Alex','Smith',1,2,'2018','2020',NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (4,'Alexander','Smith',1,1,'2019','2020',1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (5,'Old','Timer',1,3,'2020','2020',NULL,FALSE,FALSE,'[]',FALSE,'',FALSE);
         INSERT INTO core_team (id,name,short_name,synthetic)
            VALUES (1,'Host University SJ','Host SJ',FALSE),(2,'Old Team','Old',FALSE);
         INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,1),(1,2),(2,5);
         INSERT INTO core_tournament (id,name,manual_name,short_name,host_id,date,season,num_rounds,
                num_teams,num_novice_teams,num_debaters,num_novice_debaters,
                qual,noty,soty,toty,qual_type,autoqual_bar,name_suffix,online_qual_points)
            VALUES (1,'Old Open','Old Open','Old',3,'2021-02-01','2020',5,
                    2,0,4,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (2,'New Open','New Open','New',1,'2022-02-01','2021',5,
                    2,0,4,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE);
         INSERT INTO core_tournament_co_hosts (tournament_id,school_id) VALUES (2,4);
         INSERT INTO core_speakerresult
                (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES (1,5,1,1,FALSE,TRUE,FALSE),(2,1,1,2,TRUE,TRUE,FALSE);
         INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES (1,2,1,1,FALSE,TRUE),(2,1,1,3,TRUE,TRUE);
         INSERT INTO core_qual (season,qual_type,debater_id,points,place,tournament_id,tied)
            VALUES ('2022',1,4,-1,-1,2,FALSE);",
    )
    .execute(&pool)
    .await
    .unwrap();

    let state = support::state(pool);
    let output = files.path().join("exports/canonical.json");
    let output_arg = format!("--output={}", output.display());
    let invalid = state
        .run_command(
            "export_canonical_import_data",
            &["--starting-season=bad".into(), output_arg.clone()],
        )
        .await
        .unwrap_err();
    assert!(invalid.to_string().contains("Invalid --starting-season"));
    assert!(!output.exists());
    state
        .run_command(
            "export_canonical_import_data",
            &["--starting-season=2021".into(), output_arg],
        )
        .await
        .unwrap();
    let export: Value = serde_json::from_reader(fs::File::open(output).unwrap()).unwrap();
    assert_eq!(export["schema_version"], 2);
    assert_eq!(export["starting_season"], "2021");
    assert_eq!(
        export["counts"],
        json!({
            "tournaments":1,"schools":3,"school_lookups":1,"debater_alias_groups":1,
            "seed_debaters":2,"debaters":4,"teams":1,"quals":1,
        })
    );

    let tournament = &export["tournaments"][0];
    assert_eq!(tournament["id"], 2);
    assert_eq!(tournament["name"], "New Open");
    assert_eq!(tournament["host_id"], 1);
    assert_eq!(tournament["host_profile_path"], "/core/schools/1");
    assert_eq!(
        tournament["co_hosts"],
        json!([{"id":4,"name":"Partner Institute","profile_path":"/core/schools/4"}])
    );
    assert_eq!(tournament["profile_path"], "/core/tournaments/2");
    let [speaker] = tournament["speaker_results"].as_array().unwrap().as_slice() else {
        panic!("expected one speaker result");
    };
    assert_eq!(speaker["debater_profile_path"], "/core/debaters/1");
    assert_eq!(speaker["debater_id"], 1);
    assert_eq!(speaker["debater_name"], "Alex Smith");
    assert_eq!(speaker["debater_school_name"], "Host University");
    assert_eq!(speaker["debater_first_season"], "2021");
    assert_eq!(speaker["debater_latest_season"], "2024");
    assert_eq!(speaker["debater_in_export"], true);
    assert_eq!(speaker["tie"], true);
    let [team] = tournament["team_results"].as_array().unwrap().as_slice() else {
        panic!("expected one team result");
    };
    assert_eq!(team["team_profile_path"], "/core/teams/1");
    assert_eq!(team["team_id"], 1);
    assert_eq!(team["team_name"], "Host University SJ");
    assert_eq!(team["ghost_points"], true);
    let team_members: Vec<_> = team["debaters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|person| person["id"].as_i64().unwrap())
        .collect();
    assert_eq!(team_members, [1, 2]);
    let alex = &export["debaters"][0];
    assert_eq!(alex["id"], 1);
    assert_eq!(alex["school_name"], "Host University");
    assert_eq!(alex["same_name_debater_ids"], json!([1, 3]));
    assert_eq!(alex["linked_debater_ids"], json!([1, 4]));
    assert_eq!(alex["year_start"], "2021");
    assert_eq!(alex["year_end"], "2024");
    assert_eq!(alex["profile_path"], "/core/debaters/1");
    assert_eq!(export["debaters"][3]["linked_debater_ids"], json!([1, 4]));
    let ids = |model: &str| {
        export[model]
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("debaters"), [1, 2, 3, 4]);
    assert_eq!(ids("schools"), [1, 2, 4]);
    assert_eq!(ids("debater_alias_groups"), [1]);
    assert_eq!(export["school_lookups"][0]["server_name"], "hostu");
    assert_eq!(export["quals"][0]["debater_id"], 4);
    assert_eq!(export["quals"][0]["season"], "2022");
    assert_eq!(export["quals"][0]["qual_type"], 1);
    assert_eq!(export["quals"][0]["qual_type_display"], "Brandeis IV");
    assert_eq!(export["quals"][0]["tournament_id"], 2);
    assert_eq!(export["quals"][0]["tournament_name"], "New Open");
    assert_eq!(
        export["quals"][0]["tournament_profile_path"],
        "/core/tournaments/2"
    );
}

#[tokio::test]
async fn rebuilding_synthetic_team_names_handles_hybrids_and_respects_dry_run() {
    let (_files, pool) = support::empty_sqlite().await;
    let home = school(&pool, "Very Long University Name").await;
    let other = school(&pool, "Another College Name").await;
    sqlx::query("UPDATE core_school SET short_name=CASE id WHEN $1 THEN 'VLU' ELSE 'ACN' END")
        .bind(home)
        .execute(&pool)
        .await
        .unwrap();
    let real_one = profile(&pool, "Avery Stone", home, None).await;
    let real_two = profile(&pool, "Blair Knight", other, None).await;
    let imported_one = profile(&pool, "Synthetic Stone", home, None).await;
    let imported_two = profile(&pool, "Synthetic Young", home, None).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id IN ($1,$2)")
        .bind(imported_one)
        .bind(imported_two)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Imported Source Team','Src Team',TRUE),
                (2,'Canonical Imported Name','Canonical Short',FALSE),
                (3,'Imported Roster','Imported',TRUE),
                (4,'No Roster Yet','None',TRUE);",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (team, [first, second]) in [
        (1, [real_one, real_two]),
        (2, [real_one, real_two]),
        (3, [imported_one, imported_two]),
    ] {
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
            .bind(team)
            .bind(first)
            .bind(second)
            .execute(&pool)
            .await
            .unwrap();
    }

    let state = support::state(pool.clone());
    let labels = || {
        sqlx::query_as::<_, (String, String)>("SELECT name,short_name FROM core_team ORDER BY id")
            .fetch_all(&pool)
    };
    let original = labels().await.unwrap();
    state
        .run_command("rebuild_synthetic_team_names", &["--dry-run".into()])
        .await
        .unwrap();
    assert_eq!(labels().await.unwrap(), original);
    state
        .run_command("rebuild_synthetic_team_names", &[])
        .await
        .unwrap();
    let renamed = labels().await.unwrap();
    assert_eq!(
        renamed,
        [
            (
                "Very Long University Name / Another College Name SK".into(),
                "VLU / ACN SK".into()
            ),
            original[1].clone(),
            ("Very Long University Name SY".into(), "VLU SY".into()),
            original[3].clone(),
        ]
    );
    state
        .run_command("rebuild_synthetic_team_names", &[])
        .await
        .unwrap();
    assert_eq!(labels().await.unwrap(), renamed);
}

#[tokio::test]
async fn maintenance_commands_rebuild_short_names_and_remove_only_empty_duplicates() {
    let (_files, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Fixture University").await;
    sqlx::query("UPDATE core_school SET short_name='FU' WHERE id=$1")
        .bind(host)
        .execute(&pool)
        .await
        .unwrap();
    let saved = profile(&pool, "Duplicate Speaker", host, None).await;
    let hidden = profile(&pool, "Duplicate Speaker", host, None).await;
    let orphan = profile(&pool, "Duplicate Speaker", host, None).await;
    let other = profile(&pool, "Unique Speaker", host, None).await;
    sqlx::query("UPDATE core_debater SET temporary=TRUE WHERE id=$1")
        .bind(hidden)
        .execute(&pool)
        .await
        .unwrap();
    let event = tournament(&pool, "Fixture University (APDA Meeting)", host).await;
    let roster = team(&pool, "Fixture University DS", saved).await;
    sqlx::query(
        "INSERT INTO core_debateralias (source_name,normalized_name,debater_id,created_at,updated_at)
        VALUES ('Unused table name','unused table name',$1,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
    )
    .bind(orphan)
    .execute(&pool)
    .await
    .unwrap();
    let state = support::state(pool.clone());
    let command = |mode: &str| vec!["--min-id".to_owned(), saved.to_string(), mode.to_owned()];
    state
        .run_command("clean_duplicate_debaters", &command("--dry-run"))
        .await
        .unwrap();
    assert_eq!(
        ids(
            &pool,
            "SELECT CAST(id AS BIGINT) FROM core_debater ORDER BY id"
        )
        .await,
        [saved, hidden, orphan, other]
    );
    state
        .run_command("clean_duplicate_debaters", &command("--confirm"))
        .await
        .unwrap();
    assert_eq!(
        ids(
            &pool,
            "SELECT CAST(id AS BIGINT) FROM core_debater ORDER BY id"
        )
        .await,
        [saved, hidden, other]
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_debateralias")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    let read_names = || async {
        let event = sqlx::query_as::<_, (String, String)>(
            "SELECT name,short_name FROM core_tournament WHERE id=$1",
        )
        .bind(event)
        .fetch_one(&pool)
        .await
        .unwrap();
        let team = sqlx::query_as::<_, (String, String)>(
            "SELECT name,short_name FROM core_team WHERE id=$1",
        )
        .bind(roster)
        .fetch_one(&pool)
        .await
        .unwrap();
        (event, team)
    };
    let original = read_names().await;
    state
        .run_command("shorten_names", &["--dry-run".into()])
        .await
        .unwrap();
    assert_eq!(read_names().await, original);
    state.run_command("shorten_names", &[]).await.unwrap();
    let shortened = read_names().await;
    let ((event_name, _), (team_name, _)) = original;
    assert_eq!(
        shortened,
        ((event_name, "FU".into()), (team_name, "FU DS".into()))
    );
    state.run_command("shorten_names", &[]).await.unwrap();
    assert_eq!(read_names().await, shortened);
}

async fn team(pool: &AnyPool, name: &str, speaker: i64) -> i64 {
    let id: i64 = sqlx::query_scalar("INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)")
        .bind(name).fetch_one(pool).await.unwrap();
    sqlx::query("INSERT INTO core_team_debaters(team_id,debater_id) VALUES ($1,$2)")
        .bind(id)
        .bind(speaker)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn ids(pool: &AnyPool, sql: &'static str) -> Vec<i64> {
    sqlx::query_scalar(sql).fetch_all(pool).await.unwrap()
}

#[tokio::test]
async fn online_qualification_uses_scoring_results_without_creating_club_standings() {
    let (_files, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Online Qualification University").await;
    let first = profile(&pool, "Online First", campus, Some("2019")).await;
    let second = profile(&pool, "Online Second", campus, Some("2020")).await;
    let excluded = profile(&pool, "Excluded Result", campus, Some("2020")).await;
    let winners = team(&pool, "Online Winners", first).await;
    let non_scoring = team(&pool, "Online Non-Scoring Entry", excluded).await;
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
        .bind(winners)
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    let event = tournament(&pool, "Online Points Open", campus).await;
    sqlx::query("UPDATE core_tournament SET season='2020',date='2020-10-12',online_qual_points=TRUE WHERE id=$1")
        .bind(event).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES ($1,$3,1,1,FALSE,TRUE),($2,$3,1,2,FALSE,FALSE)")
        .bind(winners).bind(non_scoring).bind(event).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_coty (school_id,season,points,place,tied)
        VALUES ($1,'2020',50,1,FALSE),($1,'2022',10,1,FALSE)",
    )
    .bind(campus)
    .execute(&pool)
    .await
    .unwrap();

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    for _ in 0..2 {
        let response = admin
            .submit(
                &app,
                "/core/rankings-recompute/",
                &[("season", "2020"), ("ranking_type", "coty")],
            )
            .await;
        assert_eq!(response.0, StatusCode::OK);
        assert_eq!(
            serde_json::from_str::<Value>(&response.2).unwrap()["success"],
            true,
            "{}",
            response.2
        );
        let standings = sqlx::query_as::<_, (i64, f64, i64, i64)>("SELECT CAST(debater_id AS BIGINT),points,CAST(place AS BIGINT),
            CAST(CASE WHEN tied THEN 1 ELSE 0 END AS BIGINT) FROM core_onlinequal WHERE season='2020' ORDER BY debater_id")
            .fetch_all(&pool).await.unwrap();
        assert_eq!(standings, [(first, 12.5, 1, 1), (second, 12.5, 1, 1)]);
        assert_eq!(ids(&pool, "SELECT CAST(debater_id AS BIGINT) FROM core_qual WHERE season='2020' AND qual_type=0 ORDER BY debater_id").await, [first, second]);
    }
    let club =
        sqlx::query_as::<_, (String, f64)>("SELECT season,points FROM core_coty ORDER BY season")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(club, [("2022".to_owned(), 10.0)]);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT latest_season FROM core_debater WHERE id=$1")
            .bind(first)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "2020"
    );
}

#[tokio::test]
async fn historical_school_qualification_summary_uses_saved_points_and_qualifications() {
    let (_files, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Historical Qualification School").await;
    let both = profile(&pool, "Avery Awarded", campus, Some("2025")).await;
    let points_only = profile(&pool, "Blair Points", campus, Some("2025")).await;
    let qual_only = profile(&pool, "Casey Qualifier", campus, Some("2025")).await;
    let capped = profile(&pool, "Drew Capped", campus, Some("2025")).await;
    let event = tournament(&pool, "Prior Qualification Open", campus).await;
    let path = format!("/api/schools/{campus}/detail/?season=2025");
    let app = support::router(pool.clone());
    let breakdown = async || {
        let (status, _, body) =
            support::send(&app, "GET", &path, &[("accept", "application/json")], "").await;
        assert_eq!(status, StatusCode::OK);
        let school: Value = serde_json::from_str(&body).unwrap();
        school["season_summary"]["coty_breakdown"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| {
                (
                    value["debater"]["id"].as_i64().unwrap(),
                    (
                        value["points"].as_f64().unwrap(),
                        value["qualled"].as_bool().unwrap(),
                        value["contribution"].as_f64().unwrap(),
                        value["auto_quals"].as_str().unwrap().to_owned(),
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    assert!(breakdown().await.is_empty());
    sqlx::query(
        "INSERT INTO core_qualpoints (season,debater_id,points) VALUES
        ('2025',$1,40),('2025',$2,40),('2025',$3,65)",
    )
    .bind(both)
    .bind(points_only)
    .bind(capped)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_qual (season,debater_id,qual_type,points,place,tied,tournament_id)
        VALUES ('2025',$1,0,-1,-1,FALSE,$4),('2025',$2,4,-1,-1,FALSE,$4),
               ('2025',$3,1,-1,-1,FALSE,$4),('2025',$3,2,-1,-1,FALSE,$4)",
    )
    .bind(both)
    .bind(qual_only)
    .bind(capped)
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();

    let stored = async || {
        sqlx::query_as::<_, (String, String)>(
            "SELECT
             (SELECT json_group_array(json_array(id,debater_id,points)) FROM core_qualpoints),
             (SELECT json_group_array(json_array(id,debater_id,qual_type,tournament_id)) FROM core_qual)",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let before = stored().await;
    for _ in 0..2 {
        assert_eq!(
            breakdown().await,
            BTreeMap::from([
                (both, (40.0, true, 46.0, "".into())),
                (points_only, (40.0, false, 40.0, "".into())),
                (qual_only, (0.0, true, 6.0, "Expansion".into())),
                (capped, (65.0, true, 66.0, "Brandeis IV, Yale IV".into())),
            ])
        );
    }
    assert_eq!(stored().await, before);
}

#[tokio::test]
async fn club_rebuild_scopes_changes_to_a_season_and_preserves_round_only_teams() {
    let (_files, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Offline Points School").await;
    let first = profile(&pool, "Avery Finalist", campus, Some("2025")).await;
    let second = profile(&pool, "Blair Finalist", campus, Some("2025")).await;
    let stale = profile(&pool, "Casey Stale", campus, Some("2026")).await;
    let round_only = profile(&pool, "Drew Participant", campus, Some("2026")).await;
    let historic = profile(&pool, "Ellis Historic", campus, Some("2024")).await;
    let excluded = profile(&pool, "Francis NonScoring", campus, Some("2025")).await;
    let scoring_team = team(&pool, "Finalists", first).await;
    let stale_team = team(&pool, "Stale Team", stale).await;
    let round_team = team(&pool, "Round-Only Team", round_only).await;
    let historic_team = team(&pool, "Historic Team", historic).await;
    let excluded_team = team(&pool, "Non-Scoring Team", excluded).await;
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
        .bind(scoring_team)
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    let early = tournament(&pool, "Historical Team Open", campus).await;
    let scored = tournament(&pool, "Club Qualification Open", campus).await;
    let unscored = tournament(&pool, "Non-Scoring Open", campus).await;
    for (id, season, date, kind, bar) in [
        (early, "2024", "2024-10-12", 4, 4),
        (scored, "2026", "2026-10-10", 4, 4),
        (unscored, "2026", "2026-10-24", 4, 4),
    ] {
        sqlx::query("UPDATE core_tournament SET season=$1,date=$2,qual=TRUE,qual_type=$3,autoqual_bar=$4 WHERE id=$5")
            .bind(season).bind(date).bind(kind).bind(bar).bind(id).execute(&pool).await.unwrap();
    }
    for (roster, event, place, eligible) in [
        (historic_team, early, 1, true),
        (scoring_team, scored, 3, true),
        (excluded_team, unscored, 1, false),
    ] {
        sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES ($1,$2,1,$3,FALSE,$4)")
            .bind(roster).bind(event).bind(place).bind(eligible).execute(&pool).await.unwrap();
    }
    let round: i64 = sqlx::query_scalar("INSERT INTO core_round
        (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,$1,$2,$3,'','manual','{}','P1','prelim') RETURNING CAST(id AS BIGINT)")
        .bind(round_team).bind(scoring_team).bind(scored).fetch_one(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_qualpoints (season,debater_id,points)
        VALUES ('2024',$1,13),('2026',$2,5)",
    )
    .bind(historic)
    .bind(stale)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_qual (season,debater_id,qual_type,points,place,tied)
        VALUES ('2024',$1,0,-1,-1,FALSE),('2026',$2,0,-1,-1,FALSE)",
    )
    .bind(historic)
    .bind(stale)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_coty (season,school_id,points,place,tied) VALUES ('2024',$1,19,1,FALSE)",
    )
    .bind(campus)
    .execute(&pool)
    .await
    .unwrap();

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let rebuild = async || {
        let (status, _, body) = admin
            .submit(
                &app,
                "/core/rankings-recompute/",
                &[("season", "2026"), ("ranking_type", "coty")],
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["success"],
            true
        );
    };
    let standings = async || {
        let points = sqlx::query_as::<_, (String, i64, f64)>(
            "SELECT season,CAST(debater_id AS BIGINT),CAST(points AS DOUBLE PRECISION)
             FROM core_qualpoints ORDER BY season,debater_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let qualified = sqlx::query_as::<_, (String, i64, i64, Option<i64>)>(
            "SELECT season,CAST(debater_id AS BIGINT),CAST(qual_type AS BIGINT),CAST(tournament_id AS BIGINT)
             FROM core_qual ORDER BY season,debater_id",
        ).fetch_all(&pool).await.unwrap();
        let clubs = sqlx::query_as::<_, (String, i64, f64)>(
            "SELECT season,CAST(school_id AS BIGINT),CAST(points AS DOUBLE PRECISION)
             FROM core_coty ORDER BY season,school_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        (points, qualified, clubs)
    };
    rebuild().await;
    let before_nationals = standings().await;
    assert_eq!(
        before_nationals.0,
        [
            ("2024".to_owned(), historic, 13.0),
            ("2026".to_owned(), first, 4.5),
            ("2026".to_owned(), second, 4.5)
        ]
    );
    assert_eq!(
        before_nationals.1,
        [
            ("2024".to_owned(), historic, 0, None),
            ("2026".to_owned(), first, 4, Some(scored)),
            ("2026".to_owned(), second, 4, Some(scored))
        ]
    );
    assert_eq!(
        before_nationals.2,
        [
            ("2024".to_owned(), campus, 19.0),
            ("2026".to_owned(), campus, 21.0)
        ]
    );
    let nationals = tournament(&pool, "Nationals", campus).await;
    sqlx::query(
        "UPDATE core_tournament SET season='2026',date='2027-04-15',qual_type=8,qual=FALSE,
        autoqual_bar=16,num_teams=64 WHERE id=$1",
    )
    .bind(nationals)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES ($1,$2,1,10,FALSE,TRUE)").bind(scoring_team).bind(nationals).execute(&pool).await.unwrap();
    rebuild().await;
    assert_eq!(standings().await, before_nationals);
    assert_eq!(
        ids(
            &pool,
            "SELECT CAST(id AS BIGINT) FROM core_team ORDER BY id"
        )
        .await,
        [
            scoring_team,
            stale_team,
            round_team,
            historic_team,
            excluded_team
        ]
    );
    assert_eq!(
        sqlx::query_as::<_, (i64, i64, i64)>("SELECT CAST(id AS BIGINT),CAST(gov_id AS BIGINT),CAST(opp_id AS BIGINT) FROM core_round")
          .fetch_one(&pool).await.unwrap(),
        (round, round_team, scoring_team)
    );
    let years: Vec<String> = sqlx::query_scalar(
        "SELECT latest_season FROM core_debater WHERE id IN ($1,$2,$3) ORDER BY id",
    )
    .bind(first)
    .bind(second)
    .bind(historic)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(years, ["2026", "2026", "2024"]);
}

#[tokio::test]
async fn reconstruct_all_point_qualifications_skips_the_current_and_online_seasons() {
    let (_files, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Qualification Backfill School").await;
    let past = profile(&pool, "Avery Historic", campus, Some("2023")).await;
    let current = profile(&pool, "Blair Current", campus, Some("2025")).await;
    let online = profile(&pool, "Casey Online", campus, Some("2021")).await;
    sqlx::query(
        "INSERT INTO core_qualpoints (season,debater_id,points)
         VALUES ('2023',$1,9),('2025',$2,30),('2021',$3,30)",
    )
    .bind(past)
    .bind(current)
    .bind(online)
    .execute(&pool)
    .await
    .unwrap();
    let state = black_rod::AppState::new(pool.clone(), 2025);
    state
        .run_command("reconstruct_historical_point_quals", &["--all".into()])
        .await
        .unwrap();
    let rows = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT season,CAST(debater_id AS BIGINT),CAST(qual_type AS BIGINT) FROM core_qual",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows, [("2023".to_owned(), past, 0)]);
}

#[tokio::test]
async fn qualification_commands_preserve_historical_awards_and_rebuild_current_totals() {
    let (_files, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Qualification University").await;
    let excluded = school(&pool, "Non-Member College").await;
    sqlx::query("UPDATE core_school SET included_in_oty=FALSE WHERE id=$1")
        .bind(excluded)
        .execute(&pool)
        .await
        .unwrap();
    let [winner, low, already, outside, unused, synthetic] = [
        profile(&pool, "Future Winner", host, Some("2025")).await,
        profile(&pool, "Near Miss", host, None).await,
        profile(&pool, "Already Qualified", host, None).await,
        profile(&pool, "Outside Entrant", excluded, None).await,
        profile(&pool, "Unused Entrant", host, None).await,
        profile(&pool, "Synthetic Entrant", host, None).await,
    ];
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(synthetic)
        .execute(&pool)
        .await
        .unwrap();
    for (person, points) in [
        (winner, 11.5),
        (low, 11.25),
        (already, 12.0),
        (outside, 40.0),
    ] {
        sqlx::query("INSERT INTO core_qualpoints(season,debater_id,points) VALUES ('2025',$1,$2)")
            .bind(person)
            .bind(points)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO core_qual(season,debater_id,qual_type,points,place,tied)
        VALUES ('2025',$1,2,-1,-1,FALSE)",
    )
    .bind(already)
    .execute(&pool)
    .await
    .unwrap();
    let state = support::state(pool.clone());
    let historical = || async {
        sqlx::query_as::<_, (i64, i64)>("SELECT CAST(debater_id AS BIGINT),CAST(qual_type AS BIGINT) FROM core_qual WHERE season='2025' ORDER BY debater_id")
            .fetch_all(&pool).await.unwrap()
    };
    state
        .run_command(
            "reconstruct_historical_point_quals",
            &["--season=2025".into(), "--dry-run".into()],
        )
        .await
        .unwrap();
    assert_eq!(historical().await, [(already, 2)]);
    for _ in 0..2 {
        state
            .run_command(
                "reconstruct_historical_point_quals",
                &[
                    "--season=2025".into(),
                    "--season=2021".into(),
                    "--season=2026".into(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(historical().await, [(winner, 0), (already, 2)]);
    }
    for _ in 0..2 {
        state.run_command("seed_qual_bars", &[]).await.unwrap();
    }
    let bars = sqlx::query_as::<_, (String, f64)>(
        "SELECT season,CAST(points AS DOUBLE PRECISION) FROM core_qualbar ORDER BY season",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(bars, [("2025".into(), 11.5)]);

    let prior = tournament(&pool, "Prior Ranking Fixture", host).await;
    sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)").bind(prior).bind(already).execute(&pool).await.unwrap();
    let event = tournament(&pool, "Current Ranking Fixture", host).await;
    sqlx::query("UPDATE core_tournament SET season='2026',date='2026-10-12',qual=TRUE WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    let contender = team(&pool, "Future Winner", winner).await;
    let loser = team(&pool, "Outside Entrant", outside).await;
    let empty = team(&pool, "Round without recorded results", unused).await;
    let imported = team(&pool, "Synthetic roster from import", synthetic).await;
    for person in [winner, outside, unused, synthetic] {
        sqlx::query("INSERT INTO core_qualpoints(season,debater_id,points) VALUES ('2026',$1,9)")
            .bind(person)
            .execute(&pool)
            .await
            .unwrap();
    }
    for (roster, place) in [(contender, 1), (loser, 2)] {
        sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points) VALUES ($1,$2,1,$3,FALSE,TRUE)")
            .bind(event).bind(roster).bind(place).execute(&pool).await.unwrap();
    }
    for roster in [empty, imported] {
        sqlx::query("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
            VALUES (1,1,$1,$2,$3,'','manual','{}','P1','prelim')").bind(roster).bind(loser).bind(event).execute(&pool).await.unwrap();
    }
    state.run_command("redo_rankings", &[]).await.unwrap();
    assert_eq!(
        ids(
            &pool,
            "SELECT CAST(id AS BIGINT) FROM core_team ORDER BY id"
        )
        .await,
        [contender, loser, imported]
    );
    assert_eq!(
        ids(&pool, "SELECT CAST(gov_id AS BIGINT) FROM core_round").await,
        [imported]
    );
    let current = sqlx::query_as::<_, (i64, f64)>("SELECT CAST(debater_id AS BIGINT),CAST(points AS DOUBLE PRECISION) FROM core_qualpoints WHERE season='2026' ORDER BY debater_id").fetch_all(&pool).await.unwrap();
    assert_eq!(current, [(winner, 14.0), (unused, 9.0), (synthetic, 9.0)]);
    assert_eq!(
        ids(
            &pool,
            "SELECT CAST(debater_id AS BIGINT) FROM core_qual WHERE season='2026' AND qual_type=0"
        )
        .await,
        [winner]
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT latest_season FROM core_debater WHERE id=$1")
            .bind(winner)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "2026"
    );

    for command in ["update_otys", "rerank_current_awards"] {
        state.run_command(command, &[]).await.unwrap();
        let winners: Vec<i64> = ids(
            &pool,
            "SELECT CAST(team_id AS BIGINT) FROM core_toty WHERE season='2026' AND place=1",
        )
        .await;
        assert_eq!(winners, [contender]);
        assert_eq!(historical().await, [(winner, 0), (already, 2)]);
    }
}

#[tokio::test]
async fn award_rebuilds_select_eligible_markers_for_each_ranking() {
    let (_files, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Award Rebuild School").await;
    let rival = school(&pool, "Hybrid Rival School").await;
    let victor = profile(&pool, "Avery Awarded", campus, Some("2025")).await;
    let partner = profile(&pool, "Blair Partner", campus, Some("2025")).await;
    let hybrid_member = profile(&pool, "Casey Hybrid", rival, Some("2025")).await;
    let excluded = profile(&pool, "Drew Excluded", campus, Some("2025")).await;
    let unaffiliated = profile(&pool, "Ellis NoSchool", campus, Some("2025")).await;
    sqlx::query("UPDATE core_debater SET school_id=NULL WHERE id=$1")
        .bind(unaffiliated)
        .execute(&pool)
        .await
        .unwrap();
    let previous = team(&pool, "Former Team", victor).await;
    let winner = team(&pool, "Reaffirmed Team", victor).await;
    let hybrid = team(&pool, "Hybrid Team", victor).await;
    let non_scoring = team(&pool, "Non-Scoring Team", excluded).await;
    let without_results = team(&pool, "Team Without Awards", partner).await;
    let tied = team(&pool, "Tied Team", partner).await;
    let no_members: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ('Empty Roster','',FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($3,$4)")
        .bind(winner)
        .bind(partner)
        .bind(hybrid)
        .bind(hybrid_member)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_totyreaff (season,old_team_id,new_team_id,reaff_date)
        VALUES ('2025',$1,$2,'2025-11-01')",
    )
    .bind(previous)
    .bind(winner)
    .execute(&pool)
    .await
    .unwrap();
    let opening = tournament(&pool, "Opening Award", campus).await;
    let later = tournament(&pool, "Later Award", campus).await;
    let tied_first = tournament(&pool, "First Tie Award", campus).await;
    let tied_second = tournament(&pool, "Second Tie Award", campus).await;
    let novices = tournament(&pool, "Historical Novice Award", campus).await;
    sqlx::query("UPDATE core_tournament SET season='2019',date='2019-10-12',noty=TRUE,num_novice_debaters=20 WHERE id=$1")
        .bind(novices).execute(&pool).await.unwrap();
    for (roster, event, place, scoring) in [
        (previous, opening, 1, true),
        (winner, later, 2, true),
        (hybrid, opening, 3, true),
        (non_scoring, opening, 4, false),
        (no_members, later, 1, true),
        (tied, tied_first, 1, true),
        (tied, tied_second, 2, true),
    ] {
        sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES ($1,$2,1,$3,FALSE,$4)")
            .bind(roster).bind(event).bind(place).bind(scoring).execute(&pool).await.unwrap();
    }
    for (person, event, division, place, scoring) in [
        (victor, opening, 1, 1, true),
        (victor, later, 1, 2, true),
        (unaffiliated, opening, 1, 2, true),
        (excluded, opening, 1, 3, false),
        (victor, novices, 0, 1, true),
    ] {
        sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES ($1,$2,$3,$4,FALSE,$5,FALSE)")
            .bind(person).bind(event).bind(division).bind(place).bind(scoring).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO core_toty (season,team_id,points,place,tied,marker_one,marker_two,marker_three,
        marker_four,marker_five,marker_six)
        VALUES ('2024',$1,11,3,FALSE,11,0,0,0,0,0),('2025',$2,0,99,FALSE,0,0,0,0,0,0)")
        .bind(previous).bind(non_scoring).execute(&pool).await.unwrap();

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    for (ranking, season) in [("toty", "2025"), ("soty", "2025"), ("noty", "2019")] {
        let (status, _, body) = admin
            .submit(
                &app,
                "/core/rankings-recompute/",
                &[("season", season), ("ranking_type", ranking)],
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{ranking}: {body}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["success"],
            true
        );
    }

    let teams = sqlx::query_as::<_, (String, i64, f64, f64, f64, i64, i64)>(
        "SELECT season,CAST(team_id AS BIGINT),CAST(points AS DOUBLE PRECISION),
         CAST(marker_one AS DOUBLE PRECISION),CAST(marker_two AS DOUBLE PRECISION),
         CAST(place AS BIGINT),CAST(CASE WHEN tied THEN 1 ELSE 0 END AS BIGINT)
         FROM core_toty ORDER BY season,team_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        teams,
        [
            ("2024".to_owned(), previous, 11.0, 11.0, 0.0, 3, 0),
            ("2025".to_owned(), winner, 24.0, 14.0, 10.0, 1, 1),
            ("2025".to_owned(), tied, 24.0, 14.0, 10.0, 1, 1),
        ]
    );
    let speakers = sqlx::query_as::<_, (i64, f64, f64, f64)>(
        "SELECT CAST(debater_id AS BIGINT),CAST(points AS DOUBLE PRECISION),
         CAST(marker_one AS DOUBLE PRECISION),CAST(marker_two AS DOUBLE PRECISION)
         FROM core_soty WHERE season='2025'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(speakers, [(victor, 25.5, 14.0, 11.5)]);
    let novice = sqlx::query_as::<_, (i64, f64)>(
        "SELECT CAST(debater_id AS BIGINT),CAST(points AS DOUBLE PRECISION) FROM core_noty WHERE season='2019'",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(novice, [(victor, 12.0)]);
    assert!(
        !ids(&pool, "SELECT CAST(team_id AS BIGINT) FROM core_toty")
            .await
            .contains(&without_results)
    );
}

type SavedAward = (i64, f64, f64, f64, f64, Option<i64>, i64, i64);

async fn saved_teams(pool: &AnyPool) -> Vec<SavedAward> {
    sqlx::query_as(
        "SELECT CAST(team_id AS BIGINT),points,marker_one,marker_two,marker_three,
         CAST(tournament_three_id AS BIGINT),CAST(place AS BIGINT),CAST(CASE WHEN tied THEN 1 ELSE 0 END AS BIGINT)
         FROM core_toty WHERE season='2025' ORDER BY team_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn team_rebuild_keeps_the_order_dependent_rules_and_rolls_back_whole() {
    let (_files, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let home = school(&pool, "Home School").await;
    let away = school(&pool, "Away School").await;
    let barred = school(&pool, "Barred School").await;
    sqlx::query("UPDATE core_school SET included_in_oty=FALSE WHERE id=$1")
        .bind(barred)
        .execute(&pool)
        .await
        .unwrap();
    let mut events = Vec::new();
    for name in ["One", "Two", "Three", "Four", "Five", "Six", "Seven"] {
        events.push(tournament(&pool, &format!("Order {name}"), home).await);
    }
    let local = profile(&pool, "Local Speaker", home, Some("2025")).await;
    let visitor = profile(&pool, "Visiting Speaker", away, Some("2025")).await;
    let outsider = profile(&pool, "Barred Speaker", barred, Some("2025")).await;

    // The barred team clears every team with a barred member, so a three-school team
    // survives only if it is recalculated afterwards.
    let before = team(&pool, "Three Schools Before", local).await;
    let barred_team = team(&pool, "Barred Team", outsider).await;
    let after = team(&pool, "Three Schools After", local).await;
    let mixed = team(&pool, "Two Schools", local).await;
    let shrunk = team(&pool, "Fewer Results", local).await;
    let ghost = team(&pool, "Ghost Points", local).await;
    let emptied = team(&pool, "Deleted Results", local).await;
    for (roster, member) in [
        (before, visitor),
        (before, outsider),
        (after, visitor),
        (after, outsider),
        (mixed, visitor),
    ] {
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(roster)
            .bind(member)
            .execute(&pool)
            .await
            .unwrap();
    }
    for (roster, event, place, ghosted) in [
        (before, 0, 1, false),
        (barred_team, 1, 2, false),
        (after, 2, 1, false),
        (mixed, 3, 1, false),
        // Equal points: the first result entered takes the first slot.
        (shrunk, 5, 1, false),
        (shrunk, 4, 1, false),
        (ghost, 6, 2, true),
    ] {
        sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES ($1,$2,1,$3,$4,TRUE)")
            .bind(roster).bind(events[event]).bind(place).bind(ghosted).execute(&pool).await.unwrap();
    }
    for roster in [before, barred_team, after, mixed, shrunk, emptied] {
        sqlx::query("INSERT INTO core_toty (season,team_id,points,place,tied,marker_one,marker_two,marker_three,
            marker_four,marker_five,marker_six,tournament_three_id) VALUES ('2025',$1,9,7,FALSE,5,3,1,0,0,0,$2)")
            .bind(roster).bind(events[6]).execute(&pool).await.unwrap();
    }
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let recompute = async || {
        let fields = [("season", "2025"), ("ranking_type", "toty")];
        let (_, _, body) = admin
            .submit(&app, "/core/rankings-recompute/", &fields)
            .await;
        serde_json::from_str::<Value>(&body).unwrap()["success"] == json!(true)
    };

    // The row for Ghost Points is inserted after the deletions and updates.
    let untouched = saved_teams(&pool).await;
    sqlx::query("CREATE TRIGGER refuse_award BEFORE INSERT ON core_toty BEGIN SELECT RAISE(ABORT,'refused'); END")
        .execute(&pool).await.unwrap();
    assert!(!recompute().await);
    assert_eq!(saved_teams(&pool).await, untouched);
    sqlx::query("DROP TRIGGER refuse_award")
        .execute(&pool)
        .await
        .unwrap();

    assert!(recompute().await);
    let saved = saved_teams(&pool).await;
    let owners = saved.iter().map(|row| row.0).collect::<Vec<_>>();
    assert_eq!(owners, [after, mixed, shrunk, ghost]);
    // Its row was cleared first, so nothing is left over from the old one.
    assert_eq!(saved[0], (after, 14.0, 14.0, 0.0, 0.0, None, 2, 0));
    // An updated row keeps the slots its remaining results do not fill.
    let leftover = Some(events[6]);
    // A team from exactly two schools is left alone.
    assert_eq!((saved[1].1, saved[1].2, saved[1].5), (9.0, 5.0, leftover));
    assert_eq!(saved[2], (shrunk, 28.0, 14.0, 14.0, 1.0, leftover, 1, 0));
    let slots: (i64, i64) = sqlx::query_as(
        "SELECT CAST(tournament_one_id AS BIGINT),CAST(tournament_two_id AS BIGINT) FROM core_toty WHERE team_id=$1",
    )
    .bind(shrunk).fetch_one(&pool).await.unwrap();
    assert_eq!(slots, (events[5], events[4]));

    assert!(recompute().await);
    assert_eq!(saved_teams(&pool).await, saved);
}

#[tokio::test]
async fn novice_and_season_commands_scope_changes_to_participation() {
    let (_files, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Season Fixture School").await;
    let current_only = profile(&pool, "Current Entrant", host, None).await;
    let returning = profile(&pool, "Returning Entrant", host, None).await;
    let absentee = profile(&pool, "No Shows", host, Some("2024")).await;
    let recent = tournament(&pool, "Current Season Registration", host).await;
    let old = tournament(&pool, "Prior Season Registration", host).await;
    sqlx::query("UPDATE core_tournament SET season='2026' WHERE id=$1")
        .bind(recent)
        .execute(&pool)
        .await
        .unwrap();
    for (debater, event, place) in [
        (current_only, recent, 1),
        (returning, recent, 2),
        (returning, old, 1),
    ] {
        sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile) VALUES ($1,$2,1,$3,FALSE,TRUE,FALSE)")
            .bind(event).bind(debater).bind(place).execute(&pool).await.unwrap();
    }
    let state = support::state(pool.clone());
    let seasons = |person| {
        let pool = &pool;
        async move {
            sqlx::query_as::<_, (Option<String>, Option<String>, i64)>("SELECT first_season,latest_season,CAST(status AS BIGINT) FROM core_debater WHERE id=$1")
                .bind(person).fetch_one(pool).await.unwrap()
        }
    };
    state
        .run_command("fix_novice_debaters", &["--dry-run".into()])
        .await
        .unwrap();
    assert_eq!(seasons(current_only).await, (None, None, 1));
    state
        .run_command("fix_novice_debaters", &["--confirm".into()])
        .await
        .unwrap();
    assert_eq!(
        seasons(current_only).await,
        (Some("2026".into()), Some("2026".into()), 0)
    );
    assert_eq!(seasons(returning).await, (None, None, 1));

    state
        .run_command(
            "seed_season_filters",
            &["--first-only".into(), "--active-in-season=2026".into()],
        )
        .await
        .unwrap();
    assert_eq!(seasons(returning).await, (Some("2025".into()), None, 1));
    assert_eq!(
        seasons(absentee).await,
        (Some("2024".into()), Some("2024".into()), 1)
    );
    state
        .run_command("seed_season_filters", &["--latest-only".into()])
        .await
        .unwrap();
    assert_eq!(
        seasons(returning).await,
        (Some("2025".into()), Some("2026".into()), 1)
    );
    assert_eq!(seasons(absentee).await, (Some("2024".into()), None, 1));

    sqlx::query(
        "UPDATE core_debater SET first_season='keep-first',latest_season='stale' WHERE id=$1",
    )
    .bind(returning)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE core_debater SET latest_season='keep-latest' WHERE id=$1")
        .bind(current_only)
        .execute(&pool)
        .await
        .unwrap();
    state
        .run_command(
            "seed_season_filters",
            &[
                "--latest-only".into(),
                "--active-in-season".into(),
                "2025".into(),
            ],
        )
        .await
        .unwrap();
    assert_eq!(
        seasons(returning).await,
        (Some("keep-first".into()), Some("2026".into()), 1)
    );
    assert_eq!(
        seasons(current_only).await,
        (Some("2026".into()), Some("keep-latest".into()), 0)
    );
    assert_eq!(seasons(absentee).await, (Some("2024".into()), None, 1));
}
