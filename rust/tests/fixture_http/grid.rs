use std::collections::BTreeMap;

use axum::{
    Router,
    http::{StatusCode, header},
};
use chrono::{Days, FixedOffset, NaiveDate, Utc};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school};

const GRID: &str = "/immaculate-grid/";
const SEARCH: &str = "/immaculate-grid/search/?q=Bench+Barr";

fn grid_day() -> NaiveDate {
    Utc::now()
        .with_timezone(&FixedOffset::west_opt(5 * 3600).unwrap())
        .date_naive()
}

fn clues(axis: &str) -> Vec<Value> {
    (0..3)
        .map(
            |index| json!({"key":format!("{axis}-{index}"),"label":format!("{axis} clue {index}")}),
        )
        .collect()
}

struct Board {
    date: String,
    id: i64,
}

impl Board {
    async fn guess(
        &self,
        app: &Router,
        player: &Browser,
        cell: usize,
        attempts: usize,
        person: Option<i64>,
    ) {
        let input = [
            ("day", self.date.clone()),
            ("board", self.id.to_string()),
            ("cell", cell.to_string()),
            ("attempts", attempts.to_string()),
            person.map_or_else(
                || ("give_up", "1".to_owned()),
                |id| ("debater", id.to_string()),
            ),
        ];
        let fields: Vec<_> = input
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        let response = player.submit(app, "/immaculate-grid/guess/", &fields).await;
        assert_eq!(response.0, StatusCode::FOUND);
        assert_eq!(response.1[header::LOCATION], GRID);
    }

    async fn moves(&self, pool: &AnyPool, player: i64) -> Vec<Value> {
        let input = sqlx::query_scalar::<_, String>(
            "SELECT guesses FROM core_immaculategridplay WHERE user_id=$1 AND board_id=$2",
        )
        .bind(player)
        .bind(self.id)
        .fetch_optional(pool)
        .await
        .unwrap();
        input
            .map(|source| serde_json::from_str(&source).unwrap())
            .unwrap_or_default()
    }
}

#[tokio::test]
async fn grid_suppresses_a_hidden_linked_clue_and_preserves_saved_attempts() {
    let (_directory, pool) = support::empty_sqlite().await;
    let player = support::create_staff(&pool).await;
    let campus = school(&pool, "Grid Privacy Campus").await;
    let subject = profile(&pool, "Private Partner", campus, None).await;
    let alias = profile(&pool, "Linked Partner", campus, None).await;
    let answer = profile(&pool, "Correct Answer", campus, None).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Private Partner')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(subject)
        .bind(alias)
        .execute(&pool)
        .await
        .unwrap();
    let day = grid_day();
    let mut rows = clues("Row");
    rows[0]["label"] = json!("Partnered with Private Partner");
    rows[0]["subject"] = json!("a1");
    let identity = format!("d{answer}");
    let cells = vec![json!({(identity.clone()):60}); 9];
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
        VALUES ($1,$2,$3,$4,$5,'{}') RETURNING CAST(id AS BIGINT)",
    )
    .bind(day.to_string())
    .bind(json!(rows).to_string())
    .bind(json!(clues("Column")).to_string())
    .bind(json!(cells).to_string())
    .bind(json!({(answer.to_string()):identity}).to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    let board = Board {
        id,
        date: day.to_string(),
    };
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let original = browser.get(&app, GRID).await;
    assert_eq!(original.0, StatusCode::OK);
    assert!(original.2.contains("Partnered with Private Partner"));
    let stale = Board {
        id,
        date: (day - Days::new(1)).to_string(),
    };
    stale.guess(&app, &browser, 0, 0, Some(answer)).await;
    assert!(board.moves(&pool, player).await.is_empty());
    board.guess(&app, &browser, 0, 0, Some(answer)).await;
    let previous = board.moves(&pool, player).await;
    assert_eq!(previous[0]["score"], 60);

    sqlx::query("INSERT INTO core_immaculategridhiddendebater (debater_id) VALUES ($1)")
        .bind(alias)
        .execute(&pool)
        .await
        .unwrap();
    let hidden = browser.get(&app, GRID).await;
    assert_eq!(hidden.0, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!hidden.2.contains("Private Partner"));
    board.guess(&app, &browser, 1, 1, None).await;
    assert_eq!(board.moves(&pool, player).await, previous);
    let retained = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_immaculategridboard WHERE id=$1 AND replaced_at IS NULL",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retained, 1);
}

#[tokio::test]
async fn daily_grid_scoring_review_and_leaderboard_follow_each_players_progress() {
    let (_directory, pool) = support::empty_sqlite().await;
    let player = support::create_staff(&pool).await;
    let observer = support::create_user(&pool, "grid-observer").await;
    let campus = school(&pool, "Grid Fixture Campus").await;
    let miss = profile(&pool, "Wrong Suggestion", campus, None).await;
    let expected = profile(&pool, "Bench Barrington", campus, Some("2026")).await;
    let alternate = profile(&pool, "Bench Barrington", campus, Some("2022")).await;
    let low = profile(&pool, "Lowest Entry", campus, Some("2026")).await;
    let alias_group = sqlx::query_scalar::<_, i64>("INSERT INTO core_debateraliasgroup(label) VALUES ('Bench Barrington') RETURNING CAST(id AS BIGINT)").fetch_one(&pool).await.unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=$1 WHERE id IN ($2,$3)")
        .bind(alias_group)
        .bind(expected)
        .bind(alternate)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_immaculategridhiddendebater (debater_id) VALUES ($1)")
        .bind(expected)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let (spectator, _) = Browser::signin_as(&app, "grid-observer", false, "/").await;
    assert_eq!(
        support::send(&app, "GET", SEARCH, &[], "").await.0,
        StatusCode::FOUND
    );
    assert_eq!(
        support::send(&app, "POST", "/immaculate-grid/guess/", &[], "")
            .await
            .0,
        StatusCode::FOUND
    );
    let results = browser.get(&app, SEARCH).await;
    assert_eq!(results.0, StatusCode::OK);
    assert!(
        results.1[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let data: Value = serde_json::from_str(&results.2).unwrap();
    let found = data["results"].as_array().unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["name"], "Bench Barrington");

    let mut aliases = BTreeMap::from([
        (expected, format!("a{alias_group}")),
        (alternate, format!("a{alias_group}")),
        (low, format!("d{low}")),
    ]);
    let mut answers = vec![json!({(format!("a{alias_group}")):70, (format!("d{low}")):10})];
    for cell in 1..9 {
        let person = profile(&pool, &format!("Backup Entry{cell}"), campus, None).await;
        aliases.insert(person, format!("d{person}"));
        answers.push(json!({(format!("d{person}")):25}));
    }
    let day = grid_day().to_string();
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
         VALUES ($1,$2,$3,$4,$5,$6) RETURNING CAST(id AS BIGINT)",
    )
    .bind(&day)
    .bind(json!(clues("Row")).to_string())
    .bind(json!(clues("Column")).to_string())
    .bind(json!(answers).to_string())
    .bind(json!(aliases).to_string())
    .bind(json!({"Row-0":[format!("d{miss}")],"Column-0":[]}).to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    let board = Board { date: day, id };
    let answers_path = format!(
        "{GRID}answers/?day={}&board={}&cell=0",
        board.date, board.id
    );
    let player_path = format!("{GRID}leaderboard/{player}/");
    assert_eq!(browser.get(&app, GRID).await.0, StatusCode::OK);
    assert_eq!(
        browser.get(&app, &answers_path).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        spectator.get(&app, &player_path).await.0,
        StatusCode::FORBIDDEN
    );
    board.guess(&app, &browser, 0, 0, Some(miss)).await;
    board.guess(&app, &browser, 0, 0, Some(expected)).await;
    let moves = board.moves(&pool, player).await;
    assert_eq!(moves.len(), 1);
    assert!(moves[0]["score"].is_null());
    board.guess(&app, &browser, 0, 1, Some(expected)).await;
    board.guess(&app, &browser, 1, 2, Some(alternate)).await;
    board.guess(&app, &browser, 0, 2, None).await;
    assert_eq!(board.moves(&pool, player).await.len(), 2);
    assert_eq!(board.moves(&pool, player).await[1]["score"], 70);
    assert!(board.moves(&pool, observer).await.is_empty());
    assert_eq!(
        browser.get(&app, &answers_path).await.0,
        StatusCode::FORBIDDEN
    );
    for cell in 1..9 {
        board.guess(&app, &browser, cell, cell + 1, None).await;
    }
    let moves = board.moves(&pool, player).await;
    assert_eq!(moves.len(), 10);
    assert!(moves[2..].iter().all(|guess| guess["score"] == 0));
    let completed = browser.get(&app, GRID).await;
    assert_eq!(completed.0, StatusCode::OK);
    let share = Html::parse_document(&completed.2)
        .select(&Selector::parse("#immaculate-share-results").unwrap())
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    assert!(share.contains('🟪'));
    assert!(!share.contains("Bench Barrington"));
    let displayed = browser.get(&app, &answers_path).await;
    assert_eq!(displayed.0, StatusCode::OK);
    let review: Value = serde_json::from_str(&displayed.2).unwrap();
    assert_eq!(review["answers"].as_array().unwrap().len(), 2);
    assert_eq!(review["answers"][0]["name"], "Bench Barrington");
    assert_eq!(review["answers"][0]["score"], 70);
    assert_eq!(
        review["misses"],
        json!([{"name":"Wrong Suggestion","matches":[true,false]}])
    );
    assert_eq!(
        spectator.get(&app, &answers_path).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(browser.get(&app, &player_path).await.0, StatusCode::OK);
    let setting = "/immaculate-grid/incognito/";
    assert_eq!(
        browser
            .submit(&app, setting, &[("incognito", "on")])
            .await
            .0,
        StatusCode::FOUND
    );
    let key =
        sqlx::query_scalar::<_, String>("SELECT grid_incognito_key FROM core_user WHERE id=$1")
            .bind(player)
            .fetch_one(&pool)
            .await
            .unwrap();
    let referenced = browser
        .get(&app, &format!("{GRID}leaderboard/{key}/"))
        .await;
    assert_eq!(referenced.0, StatusCode::OK);
    assert!(referenced.2.contains("Incognito"));
    assert!(!referenced.2.contains("Fixture Staff"));
    assert_eq!(
        browser.get(&app, &player_path).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(board.moves(&pool, player).await, moves);
}
