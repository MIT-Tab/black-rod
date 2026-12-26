use super::*;
use crate::immaculate::near_miss;

async fn archived_clue_fixtures() -> sqlx::AnyPool {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::raw_sql(
            r#"INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic) VALUES
                (1,'Fixture University','',TRUE,FALSE,FALSE),(2,'Current Host','',TRUE,FALSE,FALSE),
                (3,'Third Host','',TRUE,FALSE,FALSE),(4,'Former Host','',TRUE,FALSE,FALSE);
            INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Linked Speaker'),(2,'Separate Initials');
            INSERT INTO core_debater (id,first_name,last_name,status,first_season,latest_season,school_id,
                alias_group_id,dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
            VALUES (1,'Avery','One',1,'2025','2025',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (2,'Émile','Evans',1,'2025','2025',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (3,'Casey','Mentor',1,'2020','2025',NULL,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (4,'Morgan','Hobby',1,'2024','2025',NULL,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (5,'Arden','Brown',1,NULL,NULL,NULL,2,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (6,'Cory','Ash',1,NULL,NULL,NULL,2,FALSE,FALSE,'[]',FALSE,'',FALSE);
            INSERT INTO core_tournament (id,name,short_name,manual_name,host_id,season,date,num_rounds,num_teams,
                num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,qual_type,autoqual_bar,name_suffix,online_qual_points)
            VALUES (1,'Nationals','','Nationals',1,'2025','2025-10-01',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,8,0,0,FALSE),
                   (2,'Current Open','','Current Open',2,'2025','2025-10-08',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (3,'Third Open','','Third Open',3,'2025','2025-10-15',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (4,'Former Open','','Former Open',4,'2021','2021-10-22',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (5,'Historical Open','','Historical Open',2,'2020','2020-10-01',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (6,'Future Open','','Future Open',4,'2027','2027-10-01',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (7,'Prior Open','','Prior Open',3,'2024','2024-10-12',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (8,'Round Only','','Round Only',1,'2025','2025-10-22',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
                   (9,'Unplaced Entry','','Unplaced Entry',1,'2025','2025-10-25',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE);
            INSERT INTO core_team (id,name,short_name,synthetic) VALUES
                (1,'Original Partnership','',FALSE),(2,'Linked Partnership','',FALSE),
                (3,'Solo Speaker','',FALSE),(4,'Other Team','',FALSE),(5,'Round Opponent','',FALSE);
            INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,1),(1,3),(2,2),(2,3),(3,1),(4,4),(5,3);
            INSERT INTO core_teamresult (id,team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points) VALUES
                (1,1,1,1,1,FALSE,TRUE),(2,1,1,0,1,FALSE,TRUE),(3,2,1,1,2,FALSE,TRUE),(4,2,2,1,3,FALSE,TRUE),
                (5,3,3,1,3,FALSE,TRUE),(6,4,1,1,3,FALSE,TRUE),(7,4,2,1,4,FALSE,TRUE),(8,4,3,1,5,FALSE,TRUE),
                (9,4,7,1,3,FALSE,TRUE),(10,3,9,1,-1,FALSE,FALSE);
            INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES (1,1),(10,1);
            INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES (1,2,1,1,FALSE,TRUE,TRUE),(2,1,0,1,FALSE,TRUE,FALSE),(2,1,1,3,FALSE,TRUE,FALSE),
                (1,3,0,2,FALSE,TRUE,FALSE),(1,3,1,2,TRUE,TRUE,FALSE),(4,3,1,1,FALSE,TRUE,FALSE),
                (5,3,1,1,FALSE,TRUE,FALSE),(6,4,1,1,FALSE,TRUE,FALSE);
            INSERT INTO core_round (tournament_id,gov_id,opp_id,round_number,victor,import_key,import_origin,metadata,round_label,stage)
            VALUES (8,3,5,1,1,'','','{}','P1','prelim'),(9,3,5,1,1,'','','{}','P1','prelim');
            INSERT INTO core_soty (season,debater_id,place,points,marker_one,marker_two,marker_three,marker_four,marker_five,marker_six,tied)
            VALUES ('2025',2,5,20,20,0,0,0,0,0,FALSE);"#,
        )
        .execute(&pool)
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn linked_careers_keep_private_awards_and_count_distinct_qualifying_events() {
    let pool = archived_clue_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 10, 16).unwrap();
    let catalog = load(&mut conn, day, &[]).await.unwrap();
    let people = |key: &str| {
        catalog.clues[key]
            .people
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>()
    };
    assert_eq!(catalog.aliases[&1], "a1");
    assert_eq!(catalog.aliases[&2], "a1");
    assert_eq!(people("school:1"), HashSet::from(["a1"]));
    assert_eq!(people("host:1:1"), HashSet::from(["a1", "d3"]));
    assert_eq!(people("event:Nationals:1"), HashSet::from(["a1", "d3"]));
    assert_eq!(
        catalog.clues["event:Nationals:8"].display.label,
        "Quarters or better at Nationals"
    );
    assert_eq!(people("top_speaker"), HashSet::from(["a1", "d3"]));
    assert_eq!(people("SOTY:10"), HashSet::from(["a1"]));
    assert_eq!(people("both_divisions"), HashSet::from(["a1"]));
    assert_eq!(catalog.clues["both_divisions"].frequency("a1"), 2.0);
    assert_eq!(people("placed_hosts:3"), HashSet::from(["a1"]));
    assert_eq!(people("matching_initials"), HashSet::from(["a1"]));
    assert_eq!(people("first_initial:E"), HashSet::from(["a1"]));
    assert_eq!(people("last_initial:E"), HashSet::from(["a1"]));
    assert_eq!(people("last_initial:O"), HashSet::from(["a1"]));
    assert_eq!(catalog.clues["partner:a1"].frequency("d3"), 2.0);
    assert_eq!(people("partner_school:1"), HashSet::from(["d3"]));
    assert_eq!(catalog.clues["partner_school:1"].frequency("d3"), 2.0);
    assert_eq!(people("attendance_semester:3"), HashSet::from(["a1", "d3"]));
    assert!(!catalog.clues.contains_key("attendance_semester:5"));
    assert_eq!(
        catalog.rarity["a1"].total(),
        super::rarity(1, 20.0, 0, 5).total()
    );
    let attendance = catalog.rarity["a1"].attendance.unwrap();
    assert_eq!(attendance.tournaments, 5);
    assert!(attendance.weighted.is_none());
    assert_eq!(
        catalog.clues["event:Nationals:1"].weighted_matches["a1"],
        1.5
    );
    assert_eq!(catalog.clues["top_speaker"].weighted_matches["a1"], 1.5);
    assert_eq!(catalog.clues["both_divisions"].weighted_matches["a1"], 2.25);
    for key in [
        "school:1",
        "partner:a1",
        "partner_school:1",
        "attendance_semester:3",
        "SOTY:10",
    ] {
        assert!(catalog.clues[key].weighted_matches.is_empty(), "{key}");
    }
}

#[tokio::test]
async fn nationals_qualification_clues_share_one_topic_but_count_different_seasons() {
    let pool = archived_clue_fixtures().await;
    sqlx::query(
        "INSERT INTO core_qual (season,debater_id,qual_type,points,place,tied) VALUES
            ('2023',1,0,0,0,FALSE),('2023',2,1,0,0,FALSE),('2024',2,0,0,0,FALSE),
            ('2025',1,0,0,0,FALSE),('2026',2,0,0,0,FALSE),
            ('2022',3,0,0,0,FALSE),('2024',3,1,0,0,FALSE),('2025',3,0,0,0,FALSE),
            ('2024',4,0,0,0,FALSE),('2024',4,1,0,0,FALSE),('2025',4,0,0,0,FALSE),
            ('2027',4,0,0,0,FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let progress = ["qualified".to_owned(), "qualified_consecutive".to_owned()];
    let catalog = load(&mut conn, "2026-12-25".parse().unwrap(), &progress)
        .await
        .unwrap();

    let any = &catalog.clues["qualified:3"];
    let consecutive = &catalog.clues["qualified_consecutive:3"];
    assert_eq!(any.topic, consecutive.topic);
    assert_eq!(any.people, HashSet::from(["a1".into(), "d3".into()]));
    assert_eq!(consecutive.people, HashSet::from(["a1".into()]));
    assert_eq!(any.frequency("a1"), 4.0);
    assert_eq!(consecutive.frequency("a1"), 2.0);
    let hint = |clue: &Category, person| {
        near_miss::explain(
            &catalog.progress,
            near_miss::threshold(&clue.display.key),
            person,
        )
    };
    assert_eq!(
        hint(any, "d4").as_deref(),
        Some("Qualified for Nationals in 2 seasons")
    );
    assert_eq!(
        hint(consecutive, "d3").as_deref(),
        Some("Longest Nationals qualification streak was 2 seasons")
    );
    assert_eq!(hint(any, "d3"), None);
}

#[tokio::test]
async fn event_speaker_clues_accept_either_division_once_per_tournament() {
    let pool = archived_clue_fixtures().await;
    sqlx::raw_sql(
        "UPDATE core_tournament SET qual_type=7 WHERE id=2;
         UPDATE core_tournament SET qual_type=13 WHERE id=3;
         UPDATE core_tournament SET qual_type=8 WHERE id=6;
         UPDATE core_speakerresult SET debater_id=5 WHERE tournament_id=6;
         UPDATE core_tournament SET qual_type=3 WHERE id=7;
         INSERT INTO core_speakerresult
            (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES (1,4,1,11,TRUE,TRUE,FALSE),(1,5,1,12,FALSE,TRUE,FALSE),
                (1,5,0,11,TRUE,TRUE,FALSE),(1,1,0,12,FALSE,TRUE,FALSE),
                (2,3,1,5,FALSE,TRUE,FALSE),(3,3,0,6,TRUE,TRUE,FALSE),
                (2,4,0,2,FALSE,TRUE,FALSE),(2,4,1,6,FALSE,TRUE,FALSE),
                (3,5,0,7,FALSE,TRUE,FALSE),(3,6,1,8,FALSE,TRUE,FALSE),
                (7,5,1,1,FALSE,TRUE,FALSE);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let progress = [
        "speaker:Nationals".into(),
        "speaker:Pro-Am".into(),
        "speaker:2".into(),
    ];
    let catalog = load(&mut conn, "2026-12-25".parse().unwrap(), &progress)
        .await
        .unwrap();
    let nats = &catalog.clues["speaker:Nationals:10"];
    let pro_am = &catalog.clues["speaker:Pro-Am:5"];
    assert_eq!(nats.topic, catalog.clues["event:Nationals:1"].topic);
    assert_eq!(pro_am.topic, catalog.clues["event:Pro-Am:4"].topic);
    assert_eq!(
        nats.people,
        HashSet::from(["d3".into(), "d4".into(), "a2".into()])
    );
    assert_eq!(
        pro_am.people,
        HashSet::from(["a1".into(), "d3".into(), "d4".into()])
    );
    assert_eq!(pro_am.frequency("a1"), 1.0);
    assert_eq!(pro_am.weighted_matches["a1"], 0.75);
    assert_eq!(nats.frequency("d3"), 1.0);
    assert_eq!(nats.weighted_matches["d3"], 1.5);
    assert_eq!(pro_am.frequency("d3"), 2.0);
    assert_eq!(pro_am.weighted_matches["d3"], 1.5);
    assert_eq!(nats.weighted_matches["d4"], 1.5);
    assert_eq!(catalog.progress["speaker:Nationals"]["a2"], -10);
    assert_eq!(catalog.progress["speaker:Pro-Am"]["d4"], -2);
    let hint =
        |key, person| near_miss::explain(&catalog.progress, near_miss::threshold(key), person);
    assert_eq!(hint("speaker:Pro-Am:5", "d4"), None);
    assert_eq!(
        hint("speaker:Nationals:10", "a1").as_deref(),
        Some("Best speaker rank across both divisions: 12th")
    );
    assert_eq!(
        hint("speaker:Pro-Am:5", "a2").as_deref(),
        Some("Best speaker rank across both divisions: 7th")
    );
    // The host clue explicitly says varsity. The same second-place novice finish cannot count.
    assert!(!catalog.clues["speaker:2:5"].people.contains("d4"));
    assert_eq!(
        hint("speaker:2:5", "d4").as_deref(),
        Some("Best varsity speaker rank: 6th")
    );
}

#[tokio::test]
async fn qual_points_distinguish_reaching_sixty_from_outright_school_leadership() {
    let pool = archived_clue_fixtures().await;
    sqlx::raw_sql(
        "UPDATE core_debater SET school_id=1 WHERE id IN (3,4);
         INSERT INTO core_qualpoints (season,debater_id,points) VALUES
            ('2021',1,60),('2021',2,60),('2021',3,59.75),
            ('2022',1,60.25),('2022',3,60.25),('2022',4,59.75),
            ('2023',1,30),('2023',2,31),('2023',4,40),
            ('2024',4,1),('2025',5,110),('2026',3,61),('2027',4,75);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let catalog = load(
        &mut conn,
        "2026-12-25".parse().unwrap(),
        &["qual_points".into()],
    )
    .await
    .unwrap();
    let leaders = &catalog.clues["school_qual_leader"];
    let sixty = &catalog.clues["qual_points:60"];
    assert_eq!(leaders.people, HashSet::from(["a1".into(), "d4".into()]));
    assert_eq!(leaders.frequency("a1"), 1.0);
    assert_eq!(leaders.frequency("d4"), 2.0);
    assert_eq!(
        sixty.people,
        HashSet::from(["a1".into(), "d3".into(), "a2".into()])
    );
    assert_eq!(sixty.frequency("a1"), 2.0);
    assert_eq!(sixty.frequency("d3"), 2.0);
    let threshold = near_miss::threshold(&sixty.display.key);
    assert_eq!(
        near_miss::explain(&catalog.progress, threshold, "d4").as_deref(),
        Some("Earned at most 59.75 qual points in one season")
    );
    assert_eq!(near_miss::explain(&catalog.progress, threshold, "d3"), None);
}

#[tokio::test]
async fn soty_climb_compares_best_linked_ranks_only_in_adjacent_completed_seasons() {
    let pool = archived_clue_fixtures().await;
    sqlx::query(
        "INSERT INTO core_soty (season,debater_id,place,points,marker_one,marker_two,marker_three,
            marker_four,marker_five,marker_six,tied)
         VALUES ('2024',1,15,20,0,0,0,0,0,0,FALSE),
                ('2023',3,25,1,0,0,0,0,0,0,FALSE),('2025',3,15,50,0,0,0,0,0,0,FALSE),
                ('2026',3,1,72,0,0,0,0,0,0,FALSE),
                ('2024',5,30,1,0,0,0,0,0,0,FALSE),('2024',6,14,2,0,0,0,0,0,0,FALSE),
                ('2025',6,5,25,0,0,0,0,0,0,FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let catalog = load(
        &mut conn,
        "2026-12-25".parse().unwrap(),
        &["soty_climb".into()],
    )
    .await
    .unwrap();
    let climb = &catalog.clues["soty_climb:10"];
    assert_eq!(climb.topic, catalog.clues["SOTY:10"].topic);
    assert_eq!(climb.people, HashSet::from(["a1".into()]));
    assert_eq!(catalog.progress["soty_climb"]["a2"], 9);
    assert!(!catalog.progress["soty_climb"].contains_key("d3"));
}

#[tokio::test]
async fn partnered_schools_counts_every_partnership_not_just_placements() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::raw_sql(
        r#"INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic) VALUES
            (1,'First School','',TRUE,FALSE,FALSE),(2,'Second School','',TRUE,FALSE,FALSE),
            (3,'Third School','',TRUE,FALSE,FALSE);
        INSERT INTO core_debater (id,first_name,last_name,status,first_season,latest_season,school_id,
            alias_group_id,dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
        VALUES (1,'Avery','Hybrid',1,'2025','2025',1,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
               (2,'Blair','Second',1,'2025','2025',2,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
               (3,'Casey','Third',1,'2025','2025',3,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
               (4,'Drew','First',1,'2025','2025',1,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE);
        INSERT INTO core_tournament (id,name,short_name,manual_name,host_id,season,date,num_rounds,num_teams,
            num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,qual_type,autoqual_bar,name_suffix,online_qual_points)
        VALUES (1,'First Open','','First Open',1,'2025','2025-10-01',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
               (2,'Second Open','','Second Open',2,'2025','2025-10-08',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE),
               (3,'Third Open','','Third Open',3,'2025','2025-10-15',5,16,0,32,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE);
        INSERT INTO core_team (id,name,short_name,synthetic) VALUES
            (1,'Hybrid Second','',FALSE),(2,'Hybrid Third','',FALSE),(3,'Hybrid First','',FALSE);
        INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,1),(1,2),(2,1),(2,3),(3,1),(3,4);
        INSERT INTO core_teamresult (id,team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points) VALUES
            (1,1,1,1,2,FALSE,TRUE),(2,2,2,1,-1,FALSE,FALSE),(3,3,3,1,4,FALSE,TRUE);"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 10, 16).unwrap();
    let progress = ["partner_schools".to_owned(), "partnered_schools".to_owned()];
    let catalog = load(&mut conn, day, &progress).await.unwrap();
    let hybrid = catalog.aliases[&1].as_str();
    let partnered = &catalog.clues["partnered_schools:3"];
    assert_eq!(partnered.people, HashSet::from([hybrid.to_owned()]));
    assert_eq!(
        partnered.display.label,
        "Partnered with debaters from 3+ different schools"
    );
    assert_eq!(partnered.topic, "partnered_schools");
    assert_eq!(partnered.topic, catalog.clues["partner_schools:2"].topic);
    assert!(!catalog.clues.contains_key("partnered_schools:2"));
    assert!(!catalog.clues.contains_key("partnered_schools:4"));
    assert!(!catalog.clues.contains_key("partner_schools:3"));
    assert_eq!(catalog.progress["partner_schools"][hybrid], 2);
    assert_eq!(catalog.progress["partnered_schools"][hybrid], 3);
}

#[test]
fn field_size_and_nationals_weight_the_same_tournament_count() {
    assert_eq!(tournament_weight(32, 0), 1.0);
    assert_eq!(tournament_weight(64, 0), 1.25);
    assert_eq!(tournament_weight(64, NATIONALS), 2.5);
    assert_eq!(tournament_weight(16, 0), 0.75);
    assert_eq!(tournament_weight(512, 0), 1.5);
    assert_eq!(tournament_weight(-1, 0), 1.0);
    assert_eq!(tournament_weight(-1, NATIONALS), 2.0);
}

#[test]
fn existing_breakdowns_keep_their_original_rarity_total() {
    let saved: CareerRarity = serde_json::from_value(serde_json::json!({
        "base": 64.0,
        "inactivity": 12.0,
        "standings_discount": 10.0,
        "career_discount": 4.0,
        "attendance_discount": 8.0,
        "prestige_discount": 3.6
    }))
    .unwrap();
    assert_eq!(saved.total(), 50.4);
    assert_eq!(saved.legacy_award_discount, Some(3.6));
    assert!(saved.attendance.is_none());

    let weighted_attendance: CareerRarity = serde_json::from_value(serde_json::json!({
        "base": 64.0,
        "inactivity": 12.0,
        "standings_discount": 10.0,
        "career_discount": 4.0,
        "attendance_discount": 8.0,
        "attendance": {
            "tournaments": 16,
            "weighted": 17.32
        }
    }))
    .unwrap();
    let attendance = weighted_attendance.attendance.unwrap();
    assert_eq!(attendance.tournaments, 16);
    assert_eq!(attendance.weighted, Some(17.32));

    let unweighted_json = serde_json::to_value(CareerRarity {
        attendance: Some(Attendance {
            tournaments: 5,
            weighted: None,
        }),
        ..CareerRarity::default()
    })
    .unwrap();
    assert_eq!(
        unweighted_json["attendance"],
        serde_json::json!({"tournaments": 5})
    );
}

#[tokio::test]
async fn linked_rarity_combines_career_spans_and_counts_seasonal_points_once() {
    let pool = archived_clue_fixtures().await;
    sqlx::raw_sql(
            "UPDATE core_debater SET first_season='2021',latest_season='2023' WHERE id=1;
            UPDATE core_debater SET first_season='2023',latest_season='2025',school_id=2 WHERE id=2;
            UPDATE core_soty SET season='2023',place=2,points=100 WHERE debater_id=2;
            INSERT INTO core_soty (season,debater_id,place,points,marker_one,marker_two,marker_three,
                marker_four,marker_five,marker_six,tied) VALUES ('2023',1,2,100,100,0,0,0,0,0,TRUE);
            INSERT INTO core_qualpoints (season,debater_id,points) VALUES
                ('2023',1,25),('2023',2,30),('2025',2,20),('2027',2,500);
            INSERT INTO core_toty (season,team_id,place,points,marker_one,marker_two,marker_three,
                marker_four,marker_five,marker_six,tied) VALUES ('2023',3,3,500,500,0,0,0,0,0,FALSE);",
        ).execute(&pool).await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let catalog = load(
        &mut conn,
        NaiveDate::from_ymd_opt(2026, 10, 16).unwrap(),
        &[],
    )
    .await
    .unwrap();
    assert_eq!(
        catalog.rarity["a1"].total(),
        super::rarity(1, 150.0, 4, 5).total()
    );
    assert_eq!(catalog.clues["SOTY:10"].frequency("a1"), 1.0);
    assert_eq!(catalog.clues["TOTY:10"].frequency("a1"), 1.0);
    assert!(catalog.clues["school:1"].people.contains("a1"));
    assert!(catalog.clues["school:2"].people.contains("a1"));
}

#[tokio::test]
async fn host_clues_need_recent_publication_evidence_and_hidden_partners_remain_answerable() {
    let pool = archived_clue_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 10, 16).unwrap();
    let catalog = load(&mut conn, day, &[]).await.unwrap();
    assert!(!catalog.clues.contains_key("speaker:4:5"));
    assert_eq!(
        catalog.clues["speaker:2:5"].people,
        HashSet::from(["a1".to_owned(), "d3".to_owned()])
    );
    assert_eq!(
        catalog.clues["partner:a1"].people,
        HashSet::from(["d3".to_owned()])
    );
    let expired = load(
        &mut conn,
        NaiveDate::from_ymd_opt(2030, 10, 16).unwrap(),
        &[],
    )
    .await
    .unwrap();
    assert!(!expired.clues.contains_key("partner:a1"));

    sqlx::query("INSERT INTO core_immaculategridhiddendebater (debater_id) VALUES (2)")
        .execute(&mut *conn)
        .await
        .unwrap();
    let hidden = load(&mut conn, day, &[]).await.unwrap();
    assert!(!hidden.clues.contains_key("partner:a1"));
    assert!(hidden.clues["SOTY:10"].people.contains("a1"));
    assert!(hidden.clues["host:1:1"].people.contains("a1"));
}

#[tokio::test]
async fn co_hosted_tournaments_answer_every_hosts_clues_but_are_one_host_in_a_season() {
    let pool = archived_clue_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 10, 16).unwrap();
    let before = load(&mut conn, day, &[]).await.unwrap();
    for key in ["host:4:4", "speaker:4:5"] {
        assert!(!before.clues.contains_key(key), "{key}");
    }

    // The last row repeats the main host, which must not count the tournament twice.
    sqlx::query(
        "INSERT INTO core_tournament_co_hosts (tournament_id,school_id) VALUES (1,4),(2,4),(2,2)",
    )
    .execute(&mut *conn)
    .await
    .unwrap();
    let catalog = load(&mut conn, day, &[]).await.unwrap();
    let people = |key: &str| {
        catalog.clues[key]
            .people
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>()
    };
    assert_eq!(people("host:4:4"), HashSet::from(["a1", "d3", "d4"]));
    assert_eq!(people("speaker:4:5"), HashSet::from(["a1", "d3"]));
    assert!(
        catalog.clues["host:4:4"]
            .display
            .label
            .ends_with("at a tournament hosted by Former Host")
    );
    assert_eq!(catalog.clues["host:4:4"].frequency("a1"), 2.0);
    for key in ["host:1:4", "host:2:4", "speaker:1:5", "speaker:2:5"] {
        assert_eq!(catalog.clues[key].people, before.clues[key].people, "{key}");
        assert_eq!(
            catalog.clues[key].frequency("a1"),
            before.clues[key].frequency("a1"),
            "{key}"
        );
    }
    // d4 placed at two tournaments that season, so the three schools behind them are not enough.
    assert_eq!(people("placed_hosts:3"), HashSet::from(["a1"]));
}

#[test]
fn latest_season_clues_share_a_topic_for_the_same_year_but_keep_their_own_answers() {
    let mut catalog = Catalog::default();
    for (person, latest) in [("d1", 2022), ("d2", 2023)] {
        let career = Career {
            first_season: Some(2022),
            latest_season: Some(latest),
            latest_affiliated: Some(2022),
            ..Career::default()
        };
        career_clues(&mut catalog, &HashMap::new(), person, &career);
    }

    let latest = &catalog.clues["latest:2022"];
    let affiliated = &catalog.clues["affiliated:2022"];
    assert_eq!(latest.people, HashSet::from(["d1".into()]));
    assert_eq!(affiliated.people, HashSet::from(["d1".into(), "d2".into()]));
    assert_eq!(latest.topic, affiliated.topic);
    assert_ne!(affiliated.topic, catalog.clues["latest:2023"].topic);
    assert_ne!(affiliated.topic, catalog.clues["first:2022"].topic);
}

#[test]
fn attendance_clues_count_qualifying_semesters_years_and_careers_separately() {
    let dates = (1..=6)
        .map(|day| NaiveDate::from_ymd_opt(2025, 2, day).unwrap())
        .chain((1..=5).map(|day| NaiveDate::from_ymd_opt(2025, 9, day).unwrap()));
    let attended = dates.zip(0_i64..).map(|(date, id)| (id, date)).collect();
    let mut catalog = Catalog::default();
    attendance_clues(&mut catalog, "d1", &attended);

    assert_eq!(catalog.clues["attendance_semester:3"].frequency("d1"), 2.0);
    assert_eq!(catalog.clues["attendance_semester:5"].frequency("d1"), 1.0);
    for key in ["attendance_year:10", "attendance_career:10"] {
        assert_eq!(catalog.clues[key].people, HashSet::from(["d1".to_owned()]));
    }
    for key in [
        "attendance_semester:8",
        "attendance_year:15",
        "attendance_career:20",
    ] {
        assert!(!catalog.clues.contains_key(key), "{key}");
    }
}

#[test]
fn rarity_rises_with_time_away_and_drops_with_standings_points_and_attendance() {
    let reference = rarity(4, 20.0, 0, 0).total();
    assert!(rarity(5, 20.0, 0, 0).total() > reference);
    assert!(rarity(4, 10.0, 0, 0).total() > reference);
    assert!(rarity(2, 100.0, 8, 0).total() < rarity(2, 100.0, 4, 0).total());
    assert!(rarity(2, 100.0, 4, 0).total() < rarity(2, 100.0, 1, 0).total());

    let scores: Vec<_> = (0..=16)
        .map(|age| rarity(age, 100.0, 0, 0).total())
        .collect();
    assert!((scores[2] - scores[0] - 1.0).abs() < 1e-9);
    assert!(scores[4] - scores[0] > 25.0);
    assert!(scores[6] - scores[4] > 15.0);
    assert!(scores[13] - scores[6] > 30.0);
    assert!(scores.windows(2).all(|pair| pair[0] <= pair[1]));

    let recent_discount = rarity(2, 0.0, 0, 0).total() - rarity(2, 0.0, 0, 20).total();
    let historical_discount = rarity(15, 0.0, 0, 0).total() - rarity(15, 0.0, 0, 20).total();
    assert!(recent_discount > 15.0);
    assert!(historical_discount > 0.0);
    assert!(historical_discount < recent_discount / 2.0);
}

#[tokio::test]
async fn tournament_award_clues_use_recent_results_and_match_speaks_by_tournament() {
    use sqlx::Connection;

    sqlx::any::install_default_drivers();
    let mut conn = AnyConnection::connect("sqlite::memory:").await.unwrap();
    for sql in [
        "CREATE TABLE core_tournament (id BIGINT, season TEXT, date TEXT, host_id BIGINT, qual_type BIGINT)",
        "CREATE TABLE core_team (id BIGINT, synthetic BOOLEAN)",
        "CREATE TABLE core_teamresult (team_id BIGINT, place BIGINT, type_of_place BIGINT, tournament_id BIGINT)",
        "CREATE TABLE core_speakerresult (debater_id BIGINT, place BIGINT, type_of_place BIGINT, tie BOOLEAN, tournament_id BIGINT, hidden_from_profile BOOLEAN DEFAULT FALSE)",
        "INSERT INTO core_tournament VALUES (1, '2026', '2026-09-11', NULL, 0), (2, '2026', '2026-10-09', NULL, 0), (3, '2022', '2023-04-14', NULL, 0)",
        "INSERT INTO core_team VALUES (1, FALSE), (2, FALSE), (3, FALSE), (4, FALSE), (6, FALSE)",
        "INSERT INTO core_teamresult VALUES (1, 2, 1, 1), (1, 8, 1, 1), (2, 6, 1, 1), (3, 9, 1, 2), (3, 1, 1, 3), (4, -1, 1, 1), (6, 1, 0, 2)",
        "INSERT INTO core_speakerresult (debater_id,place,type_of_place,tie,tournament_id) VALUES (5, 11, 0, TRUE, 1), (2, 2, 0, TRUE, 2), (3, 10, 1, FALSE, 2), (3, 1, 1, FALSE, 3), (3, 4, 0, FALSE, 3), (4, 1, 1, FALSE, 1), (4, 6, 0, FALSE, 1), (6, 6, 0, TRUE, 2)",
    ] {
        sqlx::query(sql).execute(&mut conn).await.unwrap();
    }
    let mut catalog = Catalog {
        aliases: (1..=4)
            .map(|id| (id, format!("d{id}")))
            .chain([(5, "d1".to_owned()), (6, "d6".to_owned())])
            .collect(),
        progress: [
            TOP_SPEAKER_TEAM_ROUND,
            TOP_SPEAKER_TEAM_FINALS,
            TOURNAMENT_WIN,
            RECENT_TOP_SPEAKER,
            NOVICE_SPEAKER,
        ]
        .into_iter()
        .map(|key| (key.into(), HashMap::new()))
        .collect(),
        ..Default::default()
    };
    let mut history = History {
        careers: catalog
            .aliases
            .values()
            .map(|person| (person.clone(), Career::default()))
            .collect(),
        teams: [1, 2, 3, 4, 6]
            .into_iter()
            .map(|id| (id, vec![id]))
            .collect(),
        ..Default::default()
    };
    let date = "2026-12-02";
    let recent_results_start = "2023-12-02".parse().unwrap();
    team_results(
        &mut conn,
        date,
        recent_results_start,
        &mut catalog,
        &mut history,
    )
    .await
    .unwrap();
    speaker_results(
        &mut conn,
        date,
        recent_results_start,
        "2023-08-01".parse().unwrap(),
        &mut catalog,
        &mut history,
    )
    .await
    .unwrap();

    for cutoff in [4, 8, 16] {
        let clue = &catalog.clues[&format!("{TOP_SPEAKER_TEAM_ROUND}:{cutoff}")];
        assert_eq!(clue.topic, TOP_SPEAKER_TEAM_ROUND);
        assert!(matches!(clue.occurrences["d1"], Occurrences::One(1)));
        assert!(!clue.people.contains("d2"));
        assert_eq!(clue.people.contains("d3"), cutoff == 16);
        assert!(!clue.people.contains("d4"));
    }
    let finals = &catalog.clues[TOP_SPEAKER_TEAM_FINALS];
    assert_eq!(finals.topic, TOP_SPEAKER_TEAM_ROUND);
    assert_eq!(
        finals.display.label,
        "Reached finals at a tournament where they were a top-10 speaker"
    );
    assert_eq!(
        finals.people,
        HashSet::from(["d1".to_owned(), "d3".to_owned(), "d6".to_owned()])
    );
    assert!(matches!(finals.occurrences["d3"], Occurrences::One(3)));
    assert_eq!(catalog.progress[TOP_SPEAKER_TEAM_FINALS]["d3"], -1);
    assert_eq!(catalog.progress[TOP_SPEAKER_TEAM_ROUND]["d3"], -9);
    let novice = &catalog.clues[TOP_FIVE_NOVICE_SPEAKER];
    assert_eq!(
        novice.display.label,
        "Earned a top-5 novice speaker award since the start of 2023–24"
    );
    assert_eq!(
        novice.people,
        HashSet::from(["d2".to_owned(), "d6".to_owned()])
    );
    assert_eq!(catalog.progress[NOVICE_SPEAKER]["d4"], -6);
    assert!(!catalog.progress[NOVICE_SPEAKER].contains_key("d3"));

    assert_eq!(
        catalog.clues[TOURNAMENT_WIN].people,
        HashSet::from(["d6".into()])
    );
    assert_eq!(catalog.progress[TOURNAMENT_WIN]["d3"], -9);
    assert_eq!(
        catalog.clues[RECENT_TOP_SPEAKER].people,
        HashSet::from(["d2".into(), "d4".into()])
    );
    assert_eq!(
        catalog.clues[RECENT_TOP_SPEAKER].topic,
        catalog.clues["top_speaker"].topic
    );
    assert_eq!(catalog.progress[RECENT_TOP_SPEAKER]["d3"], -10);
}
