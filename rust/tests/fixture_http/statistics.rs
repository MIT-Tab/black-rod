use axum::http::StatusCode;
use scraper::{ElementRef, Html, Selector};
use serde_json::{Value, json};

use crate::support::{self, profile, school, tournament};

#[tokio::test]
async fn attendance_counts_distinct_tournaments_from_rounds_and_awards() {
    let (_directory, pool) = support::empty_sqlite().await;
    let home = school(&pool, "Attendance School").await;
    let debater = profile(&pool, "Alex Attendee", home, Some("2025")).await;
    let partner = profile(&pool, "Jamie Partner", home, Some("2025")).await;
    let placeholder = profile(&pool, "Synthetic Placeholder", home, None).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(placeholder)
        .execute(&pool)
        .await
        .unwrap();
    let rounds = tournament(&pool, "With Only Rounds", home).await;
    let speaker = tournament(&pool, "With Speaker Awards", home).await;
    let team = tournament(&pool, "With Team Awards", home).await;
    sqlx::raw_sql(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Attendance Partnership','',FALSE),(2,'Opponent','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3)")
        .bind(debater)
        .bind(partner)
        .bind(placeholder)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,1,2,$1,'','manual','{}','P1','prelim'), (2,2,1,2,$1,'','manual','{}','P2','prelim')")
        .bind(rounds).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$3,1,1,FALSE,TRUE,FALSE), ($2,$3,1,2,FALSE,TRUE,FALSE), ($1,$4,1,1,FALSE,TRUE,FALSE)")
        .bind(debater).bind(placeholder).bind(speaker).bind(team).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES (1,$1,1,1,TRUE,FALSE),(2,$1,1,2,TRUE,FALSE)")
        .bind(team).execute(&pool).await.unwrap();
    let app = support::router(pool);
    let report = support::send(&app, "GET", "/stats/", &[], "").await;
    assert_eq!(report.0, StatusCode::OK);
    let html = Html::parse_document(&report.2);
    let headings = Selector::parse("section > h3").unwrap();
    let heading = html
        .select(&headings)
        .find(|label| label.text().collect::<String>().trim() == "Most tournaments by a debater")
        .unwrap();
    let table = ElementRef::wrap(heading.parent().unwrap()).unwrap();
    let rows = Selector::parse("tbody tr").unwrap();
    let cells = Selector::parse("td").unwrap();
    let attendance: Vec<Vec<String>> = table
        .select(&rows)
        .map(|row| {
            row.select(&cells)
                .map(|cell| cell.text().collect::<String>().trim().to_owned())
                .collect()
        })
        .collect();
    assert_eq!(
        attendance,
        [
            ["1", "Alex Attendee", "Attendance School", "3"],
            ["2", "Jamie Partner", "Attendance School", "2"],
        ]
    );
}

#[tokio::test]
async fn tab_cards_count_wins_on_both_sides_and_preserve_missing_ballot_scores() {
    let (_directory, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Tab Card School").await;
    let first = profile(&pool, "Ballot Prime", host, Some("2025")).await;
    let second = profile(&pool, "Ballot Member", host, Some("2025")).await;
    let opponent = profile(&pool, "Ballot Opponent", host, Some("2025")).await;
    sqlx::raw_sql(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Fixture Card Partnership','',FALSE),(2,'Solo Opponent','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3)")
        .bind(first)
        .bind(second)
        .bind(opponent)
        .execute(&pool)
        .await
        .unwrap();
    let played = tournament(&pool, "Played Tournament", host).await;
    let unrecorded = tournament(&pool, "Tournament Without Ballots", host).await;
    sqlx::query("UPDATE core_tournament SET num_rounds=4 WHERE id=$1")
        .bind(played)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES ($1,1,1,1,TRUE,FALSE)").bind(unrecorded).execute(&pool).await.unwrap();

    for (number, gov, opp, victor) in [
        (1_i64, 1_i64, 2_i64, 1_i64),
        (2, 2, 1, 2),
        (3, 1, 2, 3),
        (4, 2, 1, 1),
    ] {
        let round = sqlx::query_scalar::<_, i64>("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
            VALUES ($1,$2,$3,$4,$5,'','manual','{}',$6,'prelim') RETURNING CAST(id AS BIGINT)")
            .bind(number).bind(victor).bind(gov).bind(opp).bind(played).bind(format!("P{number}")).fetch_one(&pool).await.unwrap();
        if number == 1 {
            sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_role,debater_id,round_id,metadata,score_index,source_status,stage)
                VALUES (27.5,1,'PM',$1,$3,'{}',1,'','prelim'),(NULL,2,'MG',$2,$3,'{}',1,'','prelim')")
                .bind(first).bind(second).bind(round).execute(&pool).await.unwrap();
        }
    }
    let app = support::router(pool);
    let response = support::send(
        &app,
        "GET",
        "/api/teams/1/detail/",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(response.0, StatusCode::OK);
    let body: Value = serde_json::from_str(&response.2).unwrap();
    let tournaments = body["tournaments"].as_array().unwrap();
    let performance = |id| {
        tournaments
            .iter()
            .find(|entry| entry["tournament"]["id"] == id)
            .unwrap()
    };
    assert_eq!(performance(played)["record"], "3 - 1");
    let card = performance(played)["tab_card"].as_array().unwrap();
    assert_eq!(card.len(), 4);
    let results: Vec<_> = card
        .iter()
        .map(|round| round["result"].as_str().unwrap())
        .collect();
    assert_eq!(results, ["W", "W", "WF", "L"]);
    let names: Vec<_> = card[0]["stats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|score| score["debater"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Ballot Prime", "Ballot Member"]);
    assert_eq!(card[0]["stats"][0]["speaks"], 27.5);
    assert!(card[0]["stats"][1]["speaks"].is_null());
    assert_eq!(performance(unrecorded)["record"], "");
    assert_eq!(performance(unrecorded)["tab_card"], json!([]));
}
