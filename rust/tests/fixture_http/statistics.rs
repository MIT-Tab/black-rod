use axum::http::StatusCode;
use scraper::{ElementRef, Html, Selector};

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
