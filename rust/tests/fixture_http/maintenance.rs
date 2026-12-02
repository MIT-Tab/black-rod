use std::fs;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

#[tokio::test]
async fn canonical_export_selects_current_results_and_preserves_related_identities() {
    let (files, pool) = support::empty_sqlite().await;
    sqlx::raw_sql(
        "INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
            VALUES (1,'Host University','Host',TRUE,FALSE,FALSE),
                   (2,'Other College','Other',TRUE,FALSE,FALSE),
                   (3,'Unrelated School','Unrelated',TRUE,FALSE,FALSE);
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
         INSERT INTO core_speakerresult
                (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES (1,5,1,1,FALSE,TRUE,FALSE),(2,1,1,2,TRUE,TRUE,FALSE);
         INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES (1,2,1,1,FALSE,TRUE),(2,1,1,3,TRUE,TRUE);
         INSERT INTO core_qual (season,qual_type,debater_id,points,place,tournament_id,tied)
            VALUES ('2022',0,4,8,0,2,FALSE);",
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
            "tournaments":1,"schools":2,"school_lookups":1,"debater_alias_groups":1,
            "seed_debaters":2,"debaters":4,"teams":1,"quals":1,
        })
    );

    let tournament = &export["tournaments"][0];
    assert_eq!(tournament["name"], "New Open");
    assert_eq!(tournament["host_profile_path"], "/core/schools/1");
    assert_eq!(tournament["profile_path"], "/core/tournaments/2");
    let [speaker] = tournament["speaker_results"].as_array().unwrap().as_slice() else {
        panic!("expected one speaker result");
    };
    assert_eq!(speaker["debater_profile_path"], "/core/debaters/1");
    assert_eq!(speaker["debater_school_name"], "Host University");
    assert_eq!(speaker["tie"], true);
    let [team] = tournament["team_results"].as_array().unwrap().as_slice() else {
        panic!("expected one team result");
    };
    assert_eq!(team["team_profile_path"], "/core/teams/1");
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
    assert_eq!(alex["same_name_debater_ids"], json!([1, 3]));
    assert_eq!(alex["linked_debater_ids"], json!([1, 4]));
    assert_eq!(alex["year_end"], "2024");
    assert_eq!(export["school_lookups"][0]["server_name"], "hostu");
    assert_eq!(export["quals"][0]["debater_id"], 4);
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
    let first = profile(&pool, "Online First", campus, Some("2020")).await;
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
}
