use std::collections::BTreeMap;

use axum::{Router, http::StatusCode};
use rust_decimal::Decimal;
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::json;
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

const PAGE: &str = "/core/admin/speaks-stats/";

async fn ballot(pool: &AnyPool, event: i64, number: i64, gov: i64, opp: i64, winner: i64) -> i64 {
    sqlx::query_scalar("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES ($1,$2,$3,$4,$5,'','manual','{}','','prelim') RETURNING CAST(id AS BIGINT)")
        .bind(number).bind(winner).bind(gov).bind(opp).bind(event).fetch_one(pool).await.unwrap()
}

async fn score(pool: &AnyPool, round: i64, person: i64, speaks: f64, rank: i64, panel: i64) {
    sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_id,round_id,metadata,score_index,source_status,stage)
        VALUES ($1,$2,$3,$4,'{}',$5,'','prelim')").bind(speaks).bind(rank).bind(person).bind(round).bind(panel).execute(pool).await.unwrap();
}

async fn read_statistics(browser: &Browser, app: &Router) -> String {
    let report = browser.get(app, PAGE).await;
    assert_eq!(report.0, StatusCode::OK);
    report.2
}

fn metrics(markup: &str) -> BTreeMap<String, Vec<String>> {
    let doc = Html::parse_document(markup);
    let rows = Selector::parse(".speaks-statistics-table tbody tr").unwrap();
    let heading = Selector::parse("th").unwrap();
    let cells = Selector::parse("td").unwrap();
    doc.select(&rows)
        .map(|row| {
            let label = row
                .select(&heading)
                .next()
                .unwrap()
                .text()
                .next()
                .unwrap()
                .trim()
                .to_owned();
            let values = row
                .select(&cells)
                .map(|cell| cell.text().collect::<String>().trim().to_owned())
                .collect();
            (label, values)
        })
        .collect()
}

#[derive(Deserialize)]
struct Percentile {
    score: Decimal,
    sample_size: u64,
    cumulative_count: u64,
    percentile: Decimal,
}

fn correspondence(markup: &str) -> Vec<Percentile> {
    let doc = Html::parse_document(markup);
    let script = Selector::parse("script#speaks-cdf-0[type='application/json']").unwrap();
    let json = doc
        .select(&script)
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    serde_json::from_str(&json).unwrap()
}

#[tokio::test]
async fn speaks_statistics_reconcile_imported_rosters_winners_and_linked_speakers() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = school(&pool, "Canonical Ballot University").await;
    let event = tournament(&pool, "Canonical Ballot Open", host).await;
    sqlx::query("UPDATE core_tournament SET num_rounds=2 WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    let a = profile(&pool, "First Speaker", host, Some("2024")).await;
    let linked = profile(&pool, "Linked Speaker", host, Some("2025")).await;
    let b = profile(&pool, "First Partner", host, Some("2025")).await;
    let c = profile(&pool, "Second Speaker", host, Some("2025")).await;
    let d = profile(&pool, "Second Partner", host, Some("2025")).await;
    sqlx::raw_sql("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Linked name');
         INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'First Team','',FALSE),(2,'Second Team','',FALSE),(3,'Imported Placeholder','',FALSE);")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(a)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3),(2,$4)",
    )
    .bind(a)
    .bind(b)
    .bind(c)
    .bind(d)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES (1,$1,1,1,FALSE,TRUE),(2,$1,1,2,FALSE,TRUE)").bind(event).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)").bind(event).bind(a).execute(&pool).await.unwrap();

    for (number, first_profile) in [(1, a), (2, linked)] {
        let round = ballot(&pool, event, number, 3, 3, 2).await;
        let metadata = json!({"team_a_ids":[first_profile,b],"team_b_ids":[c,d],"winner":"a","stage":"prelim"});
        sqlx::query("UPDATE core_round SET metadata=$1 WHERE id=$2")
            .bind(metadata.to_string())
            .bind(round)
            .execute(&pool)
            .await
            .unwrap();
        for (person, speaks, rank) in [
            (first_profile, 31., 1),
            (b, 29., 3),
            (c, 30., 2),
            (d, 28., 4),
        ] {
            score(&pool, round, person, speaks, rank, 1).await;
        }
    }
    let elimination = ballot(&pool, event, 1, 1, 2, 1).await;
    sqlx::query(r#"UPDATE core_round SET metadata='{"stage":"outround"}' WHERE id=$1"#)
        .bind(elimination)
        .execute(&pool)
        .await
        .unwrap();
    score(&pool, elimination, a, 99., 1, 1).await;

    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let report = read_statistics(&admin, &app).await;
    let totals = metrics(&report);
    assert!(report.contains("8 individual speak samples"));
    assert_eq!(
        totals["Top breaking seed combined speaks"],
        ["1", "120.00", "120.00", "120.00"]
    );
    assert_eq!(
        totals["Bottom breaking seed combined speaks"],
        ["1", "116.00", "116.00", "116.00"]
    );
    assert_eq!(
        totals["1st varsity speaker speaks"],
        ["1", "62.00", "62.00", "62.00"]
    );
    assert!(
        !correspondence(&report)
            .iter()
            .any(|row| row.score == Decimal::from(99))
    );
}

#[tokio::test]
async fn speaks_statistics_separate_complete_tournament_cards_and_individual_scores() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let staff = support::create_user(&pool, "stats-staff").await;
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(staff)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    assert_eq!(
        support::send(&app, "GET", PAGE, &[], "").await.0,
        StatusCode::FOUND
    );
    let (non_admin, _) = Browser::signin_as(&app, "stats-staff", false, "/").await;
    assert_eq!(non_admin.get(&app, PAGE).await.0, StatusCode::FORBIDDEN);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    assert!(
        read_statistics(&admin, &app)
            .await
            .contains("No usable preliminary speaks data")
    );
    let host = school(&pool, "Speaks Statistics University").await;
    let event = tournament(&pool, "Speaks Invitational", host).await;
    sqlx::query("UPDATE core_tournament SET num_rounds=2,season='2024' WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    let mut teams = [0; 4];
    let mut debaters = [[0; 2]; 4];
    for index in 0..4 {
        let team = sqlx::query_scalar::<_, i64>("INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)")
            .bind(format!("Partnership {index}")).fetch_one(&pool).await.unwrap();
        teams[index] = team;
        for (slot, entry) in debaters[index].iter_mut().enumerate() {
            let participant = profile(&pool, &format!("Speaker {index}-{slot}"), host, None).await;
            *entry = participant;
            sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
                .bind(team)
                .bind(participant)
                .execute(&pool)
                .await
                .unwrap();
        }
    }
    let preliminary = [[31., 30.], [35., 34.], [30., 29.], [28., 27.]];
    let mut first = 0;
    for number in [1, 2] {
        for (gov, opp, victor) in [(0, 1, 1), (2, 3, number)] {
            let round = ballot(&pool, event, number, teams[gov], teams[opp], victor).await;
            if number == 1 && gov == 0 {
                first = round;
            }
            for index in [gov, opp] {
                for slot in 0..2 {
                    score(
                        &pool,
                        round,
                        debaters[index][slot],
                        preliminary[index][slot],
                        slot as i64 + 1,
                        1,
                    )
                    .await;
                }
            }
        }
    }
    for (team, division, place) in [(0, 1_i64, 1_i64), (2, 1, 2), (3, 0, 1)] {
        sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES ($1,$2,$3,$4,FALSE,TRUE)").bind(teams[team]).bind(event).bind(division).bind(place).execute(&pool).await.unwrap();
    }
    for (person, division, place) in [
        (debaters[1][0], 1_i64, 1_i64),
        (debaters[2][1], 1, 10),
        (debaters[3][0], 0, 1),
    ] {
        sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES ($1,$2,$3,$4,FALSE,TRUE,FALSE)").bind(person).bind(event).bind(division).bind(place).execute(&pool).await.unwrap();
    }
    let initial = read_statistics(&admin, &app).await;
    assert!(initial.contains("2024-25"));
    assert!(initial.contains("16 individual speak samples"));
    let totals = metrics(&initial);
    assert_eq!(totals.len(), 9);
    assert_eq!(
        totals["Breaking teams combined speaks"],
        ["2", "119.00", "120.00", "121.00"]
    );
    for (label, median) in [
        ("Novice breaking teams combined speaks", "110.00"),
        ("Top breaking seed combined speaks", "122.00"),
        ("Bottom breaking seed combined speaks", "118.00"),
        ("Top full-field seed combined speaks", "122.00"),
        ("Bottom full-field seed combined speaks", "138.00"),
        ("1st varsity speaker speaks", "70.00"),
        ("10th varsity speaker speaks", "58.00"),
        ("1st novice speaker speaks", "56.00"),
    ] {
        assert_eq!(totals[label], ["1", median, median, median], "{label}");
    }
    let percentiles = correspondence(&initial);
    let at = |score| {
        percentiles
            .iter()
            .find(|row| row.score == Decimal::from(score))
            .unwrap()
    };
    assert_eq!(at(30).sample_size, 4);
    assert_eq!(at(30).cumulative_count, 10);
    assert_eq!(at(30).percentile, Decimal::new(625, 1));
    assert_eq!(at(33).sample_size, 0);
    assert_eq!(at(33).percentile, Decimal::from(75));
    assert_eq!(at(35).percentile, Decimal::from(100));

    sqlx::query("UPDATE core_roundstats SET speaks=34.5 WHERE round_id=$1 AND debater_id=$2")
        .bind(first)
        .bind(debaters[1][0])
        .execute(&pool)
        .await
        .unwrap();
    score(&pool, first, debaters[1][0], 36., 1, 2).await;
    let panel = read_statistics(&admin, &app).await;
    assert!(panel.contains("16 individual speak samples"));
    let panel_distribution = correspondence(&panel);
    let averaged = panel_distribution
        .iter()
        .find(|row| row.score == Decimal::new(3525, 2))
        .unwrap();
    assert_eq!(averaged.sample_size, 1);
    assert_eq!(averaged.percentile, Decimal::from(100));

    let elimination = ballot(&pool, event, 3, teams[0], teams[2], 1).await;
    sqlx::query("UPDATE core_round SET stage='outround',elim_size=4 WHERE id=$1")
        .bind(elimination)
        .execute(&pool)
        .await
        .unwrap();
    score(&pool, elimination, debaters[0][0], 99., 1, 1).await;
    sqlx::query("UPDATE core_roundstats SET speaks=NULL WHERE round_id=$1 AND debater_id=$2")
        .bind(first)
        .bind(debaters[0][0])
        .execute(&pool)
        .await
        .unwrap();
    let incomplete = read_statistics(&admin, &app).await;
    assert!(incomplete.contains("15 individual speak samples"));
    assert_eq!(
        metrics(&incomplete)["Breaking teams combined speaks"],
        ["1", "118.00", "118.00", "118.00"]
    );
    assert!(
        !correspondence(&incomplete)
            .iter()
            .any(|row| row.score == Decimal::from(99))
    );

    sqlx::query("UPDATE core_round SET victor=0 WHERE id=$1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    let unknown = read_statistics(&admin, &app).await;
    assert!(unknown.contains("15 individual speak samples"));
    assert!(unknown.contains("Unknown record"));
    let duplicate = ballot(&pool, event, 1, teams[0], teams[1], 1).await;
    score(&pool, duplicate, debaters[1][1], 34., 2, 1).await;
    let duplicate_excluded = read_statistics(&admin, &app).await;
    assert!(duplicate_excluded.contains("14 individual speak samples"));
}
