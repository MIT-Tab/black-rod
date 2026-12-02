use std::fs;

use serde_json::{Value, json};

use super::people::{profile, school};
use crate::support;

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
