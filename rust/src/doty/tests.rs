use serde_json::Value;

use super::*;

const ALEX: i64 = 1;
const PARTNER: i64 = 2;
const SPECIALIST: i64 = 3;

async fn fixture() -> AnyPool {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
         VALUES (1,'DOTY School','',TRUE,FALSE,FALSE),(2,'Excluded School','',FALSE,FALSE,FALSE);
         INSERT INTO core_debater (id,first_name,last_name,status,school_id,
            dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
         VALUES (1,'Alex','Speaker',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                (2,'Blair','Partner',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                (3,'Casey','Specialist',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                (4,'Drew','Excluded',1,2,FALSE,FALSE,'[]',FALSE,'',FALSE),
                (5,'Ellis','Unaffiliated',1,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE);
         INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Awards Pair','',FALSE);
         INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,1),(1,2);",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

async fn event(
    pool: &AnyPool,
    season: &str,
    label: &str,
    speaking: bool,
    qualification: bool,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_tournament (name,manual_name,short_name,host_id,date,season,num_rounds,
         num_teams,num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
         qual_type,autoqual_bar,name_suffix,online_qual_points)
         VALUES ($1,$1,'',1,$2,$3,5,80,0,160,0,$4,FALSE,$5,TRUE,0,0,0,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(label)
    .bind(format!("{season}-10-01"))
    .bind(season)
    .bind(qualification)
    .bind(speaking)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn speaker(pool: &AnyPool, tournament: i64, debater: i64, place: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES ($1,$2,1,$3,FALSE,TRUE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(tournament)
    .bind(debater)
    .bind(place)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn team(pool: &AnyPool, tournament: i64, place: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
         VALUES ($1,1,1,$2,TRUE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(tournament)
    .bind(place)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn standing(boards: &Value, proposal: usize, debater: i64) -> &Value {
    boards[proposal]["standings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["debater"]["id"] == debater)
        .unwrap()
}

#[tokio::test]
async fn doty_combines_components_before_selecting_the_best_six() {
    let pool = fixture().await;
    let first = event(&pool, "2024", "First Open", true, true).await;
    speaker(&pool, first, ALEX, 1).await;
    team(&pool, first, 1).await;
    let first_result = boards(&pool, "2024").await.unwrap();
    assert_eq!(standing(&first_result, 0, PARTNER)["points"], 20.0);
    for (proposal, slots) in [(0, 6), (1, 9), (2, 12)] {
        let row = standing(&first_result, proposal, ALEX);
        assert_eq!(row["points"], 40.0);
        let markers = row["counting_markers"].as_array().unwrap();
        assert_eq!(markers.len(), slots);
        let components: Vec<_> = markers
            .iter()
            .filter(|marker| !marker.is_null())
            .map(|marker| {
                assert_eq!(marker["tournament_id"], first);
                (
                    marker["soty_points"].as_f64().unwrap(),
                    marker["qual_points"].as_f64().unwrap(),
                )
            })
            .collect();
        if proposal == 0 {
            assert_eq!(components, [(20.0, 20.0)]);
        } else {
            assert_eq!(components, [(20.0, 0.0), (0.0, 20.0)]);
        }
    }

    for number in 1..=6 {
        let tournament = event(
            &pool,
            "2025",
            &format!("Speaking Open {number}"),
            true,
            true,
        )
        .await;
        speaker(&pool, tournament, ALEX, 1).await;
    }
    let combined = event(&pool, "2025", "Combined Open", true, true).await;
    speaker(&pool, combined, ALEX, 5).await;
    team(&pool, combined, 1).await;
    let updated = boards(&pool, "2025").await.unwrap();
    let row = standing(&updated, 0, ALEX);
    assert_eq!(row["points"], 130.0);
    assert_eq!(row["counting_markers"][0]["tournament_id"], combined);
    assert_eq!(row["counting_markers"][0]["soty_points"], 10.0);
    assert_eq!(row["counting_markers"][0]["qual_points"], 20.0);
}

#[tokio::test]
async fn separate_doty_proposals_can_award_events_outside_the_best_six() {
    let pool = fixture().await;
    for number in 1..=6 {
        let tournament = event(&pool, "2024", &format!("Paired Open {number}"), true, true).await;
        speaker(&pool, tournament, ALEX, 1).await;
        team(&pool, tournament, 9).await;
    }
    let qual_only = event(&pool, "2024", "Qualification Open", false, true).await;
    team(&pool, qual_only, 1).await;
    let rows = boards(&pool, "2024").await.unwrap();
    for (proposal, total) in [(0, 129.0), (1, 143.0), (2, 147.5)] {
        let row = standing(&rows, proposal, ALEX);
        assert_eq!(row["points"], total);
        let markers = row["counting_markers"].as_array().unwrap();
        let highlighted = markers
            .iter()
            .find(|marker| marker["tournament_id"] == qual_only);
        assert_eq!(highlighted.is_some(), proposal > 0);
        if let Some(marker) = highlighted {
            assert_eq!(marker["qual_points"], 20.0);
            assert_eq!(marker["soty_points"], 0.0);
        }
    }

    for number in 1..=12 {
        let tournament = event(
            &pool,
            "2025",
            &format!("Specialist Open {number}"),
            true,
            true,
        )
        .await;
        speaker(&pool, tournament, SPECIALIST, 1).await;
    }
    for number in 1..=4 {
        let tournament = event(
            &pool,
            "2025",
            &format!("Combined Open {number}"),
            true,
            true,
        )
        .await;
        speaker(&pool, tournament, ALEX, 1).await;
        team(&pool, tournament, 1).await;
    }
    let updated = boards(&pool, "2025").await.unwrap();
    for (proposal, leader, total) in [
        (0, ALEX, 160.0),
        (1, SPECIALIST, 180.0),
        (2, SPECIALIST, 240.0),
    ] {
        let row = &updated[proposal]["standings"][0];
        assert_eq!(row["debater"]["id"], leader);
        assert_eq!(row["points"], total);
        if proposal > 0 {
            assert!(
                row["counting_markers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|marker| marker["qual_points"] == 0.0)
            );
        }
    }
}

#[tokio::test]
async fn doty_filters_awards_and_honors_speaker_ties_and_ghost_points() {
    let pool = fixture().await;
    let tied = event(&pool, "2024", "Tied and Ghost Open", true, true).await;
    let speak = speaker(&pool, tied, ALEX, 2).await;
    let ghost = team(&pool, tied, 5).await;
    sqlx::query("UPDATE core_speakerresult SET tie=TRUE WHERE id=$1")
        .bind(speak)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_teamresult SET ghost_points=TRUE WHERE id=$1")
        .bind(ghost)
        .execute(&pool)
        .await
        .unwrap();
    let speaking = event(&pool, "2024", "Speaking Only", true, false).await;
    let qualification = event(&pool, "2024", "Qualification Only", false, true).await;
    for tournament in [speaking, qualification] {
        speaker(&pool, tournament, ALEX, 1).await;
        team(&pool, tournament, 1).await;
    }
    let excluded = event(&pool, "2024", "Excluded Awards", true, true).await;
    speaker(&pool, excluded, 4, 1).await;
    speaker(&pool, excluded, 5, 2).await;
    speaker(&pool, excluded, ALEX, 100).await;
    let non_scoring_speaker = speaker(&pool, excluded, ALEX, 3).await;
    let non_scoring_team = team(&pool, excluded, 1).await;
    sqlx::query("UPDATE core_speakerresult SET counts_for_points=FALSE WHERE id=$1")
        .bind(non_scoring_speaker)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_teamresult SET counts_for_points=FALSE WHERE id=$1")
        .bind(non_scoring_team)
        .execute(&pool)
        .await
        .unwrap();
    let novice = event(&pool, "2024", "Novice Awards", true, true).await;
    speaker(&pool, novice, ALEX, 1).await;
    team(&pool, novice, 1).await;
    sqlx::query("UPDATE core_speakerresult SET type_of_place=0 WHERE tournament_id=$1")
        .bind(novice)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_teamresult SET type_of_place=0 WHERE tournament_id=$1")
        .bind(novice)
        .execute(&pool)
        .await
        .unwrap();

    let rows = boards(&pool, "2024").await.unwrap();
    for (proposal, count) in [(0, 3), (1, 4), (2, 4)] {
        assert_eq!(rows[proposal]["standings"].as_array().unwrap().len(), 2);
        let row = standing(&rows, proposal, ALEX);
        assert_eq!(row["points"], 69.0);
        let markers: Vec<_> = row["counting_markers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|marker| !marker.is_null())
            .collect();
        assert_eq!(markers.len(), count);
        assert!(
            markers
                .iter()
                .all(|marker| marker["tournament_id"] != excluded
                    && marker["tournament_id"] != novice)
        );
        if proposal == 0 {
            assert_eq!(markers[0]["tournament_id"], tied);
            assert_eq!(markers[0]["soty_points"], 20.0);
            assert_eq!(markers[0]["qual_points"], 9.0);
        }
    }
}
