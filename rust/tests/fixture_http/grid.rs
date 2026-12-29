use std::collections::BTreeMap;

use axum::{
    Router,
    http::{StatusCode, header},
};
use chrono::{Days, FixedOffset, NaiveDate, Utc};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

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
        cell: impl ToString,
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
            "SELECT CAST(guesses AS TEXT) FROM core_immaculategridplay WHERE user_id=$1 AND board_id=$2",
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

pub(super) async fn exercise_postgres_saved_daily_preview(pool: &AnyPool) {
    let owner = support::create_user(pool, "postgres-grid-preview").await;
    let campus = school(pool, "PostgreSQL Grid Campus").await;
    let candidate = profile(pool, "PostgreSQL Answer", campus, None).await;
    let identity = format!("d{candidate}");
    let day = grid_day().to_string();
    sqlx::query(
        "UPDATE core_immaculategridboard SET replaced_at=CURRENT_TIMESTAMP
        WHERE CAST(date AS TEXT)=$1 AND replaced_at IS NULL",
    )
    .bind(&day)
    .execute(pool)
    .await
    .unwrap();
    let id: i64 = sqlx::query_scalar("INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
        VALUES (CAST(CAST($1 AS TEXT) AS DATE), CAST(CAST($2 AS TEXT) AS JSONB), CAST(CAST($3 AS TEXT) AS JSONB),
            CAST(CAST($4 AS TEXT) AS JSONB), CAST(CAST($5 AS TEXT) AS JSONB), '{}') RETURNING CAST(id AS BIGINT)")
        .bind(&day).bind(json!(clues("Row")).to_string()).bind(json!(clues("Column")).to_string())
        .bind(json!(vec![json!({(&identity):24});9]).to_string()).bind(json!({(candidate.to_string()):identity}).to_string())
        .fetch_one(pool).await.unwrap();
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin_as(&app, "postgres-grid-preview", false, "/").await;
    let share = async || {
        let (status, _, body) = browser.get(&app, GRID).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        Html::parse_document(&body)
            .select(&Selector::parse("#immaculate-share-results").unwrap())
            .next()
            .unwrap()
            .text()
            .collect::<String>()
    };
    assert!(share().await.contains("0/9 solved · 0 points"));
    let board = Board { date: day, id };
    board.guess(&app, &browser, 0, 0, Some(candidate)).await;
    assert_eq!(board.moves(pool, owner).await[0]["score"], 24);
    let solved = share().await;
    assert!(solved.contains("🟪 24"));
    assert!(solved.contains("1/9 solved · 24 points"));
    let personal = "/immaculate-grid/leaderboard/me/";
    assert_eq!(browser.get(&app, personal).await.0, StatusCode::NOT_FOUND);
    board.guess(&app, &browser, "all", 1, None).await;
    let (status, _, own) = browser.get(&app, personal).await;
    assert_eq!(status, StatusCode::OK);
    assert!(own.contains("8 given up"));
    assert!(own.contains("24 total points"));
    exercise_infinite_history(pool).await;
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
async fn grid_search_ranks_full_name_prefixes_and_counts_linked_profiles_once() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Search Fixture Campus").await;
    let main = profile(&pool, "Ben Koch", campus, None).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Ben Koch')")
        .execute(&pool)
        .await
        .unwrap();
    let mut aliases = vec![main];
    for index in 0..15 {
        aliases.push(profile(&pool, &format!("Ben Linked {index:02}"), campus, None).await);
        profile(&pool, &format!("Abel Ben {index:02} Koch"), campus, None).await;
    }
    for id in aliases {
        sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
    let app = support::router(pool);
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let search = async |name: &str| {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", name)
            .finish();
        let (status, _, body) = browser.get(&app, &format!("{GRID}search/?{query}")).await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_str::<Value>(&body).unwrap()["results"]
            .as_array()
            .unwrap()
            .clone()
    };
    for name in ["Ben Koc", "Ben Koch", "  Ben\u{00a0}Koch  "] {
        let rows = search(name).await;
        assert_eq!(rows[0]["id"], main, "{name}");
        assert_eq!(rows[0]["person"], "a1");
    }
    let all = search("Ben").await;
    assert_eq!(all.len(), 12);
    let identities: std::collections::BTreeSet<_> = all
        .iter()
        .map(|row| row["person"].as_str().unwrap())
        .collect();
    assert_eq!(identities.len(), 12);
    assert!(identities.contains("a1"));
    assert_eq!(search("Ben Linked 00").await[0]["person"], "a1");
}

#[tokio::test]
async fn saved_grid_accepts_guesses_after_nine_misses_and_blocks_newly_linked_duplicates() {
    let (_directory, pool) = support::empty_sqlite().await;
    let user = support::create_staff(&pool).await;
    let campus = school(&pool, "Unfinished Grid Campus").await;
    let first = profile(&pool, "Avery Original", campus, None).await;
    let other = profile(&pool, "Avery Alias", campus, None).await;
    let miss = profile(&pool, "Casey Missed", campus, None).await;
    let date = grid_day().to_string();
    let first_key = format!("d{first}");
    let other_key = format!("d{other}");
    let saved_answers = json!(vec![json!({(&first_key):60,(&other_key):60}); 9]).to_string();
    let saved_aliases =
        json!({(first.to_string()):first_key,(other.to_string()):other_key}).to_string();
    let board: i64 = sqlx::query_scalar(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
        VALUES ($1,$2,$3,$4,$5,'{}') RETURNING CAST(id AS BIGINT)",
    )
    .bind(&date)
    .bind(json!(clues("Row")).to_string())
    .bind(json!(clues("Column")).to_string())
    .bind(&saved_answers)
    .bind(&saved_aliases)
    .fetch_one(&pool)
    .await
    .unwrap();
    let earlier: Vec<_> = (1000..1009)
        .map(|id| json!({"cell":0,"person":format!("d{id}"),"name":"Previous guess","score":null}))
        .collect();
    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)")
        .bind(board)
        .bind(user)
        .bind(json!(earlier).to_string())
        .execute(&pool)
        .await
        .unwrap();
    let board = Board { date, id: board };
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    board.guess(&app, &browser, 1, 9, Some(miss)).await;
    board.guess(&app, &browser, 0, 10, Some(first)).await;
    let moves = board.moves(&pool, user).await;
    assert_eq!(moves.len(), 11);
    assert_eq!(moves[9]["score"], Value::Null);
    assert_eq!(moves[10]["score"], 60);
    let page = browser.get(&app, GRID).await;
    assert_eq!(page.0, StatusCode::OK);
    let share = Html::parse_document(&page.2)
        .select(&Selector::parse("#immaculate-share-results").unwrap())
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    assert!(share.contains("11 guesses · 50 penalty points"));
    assert!(share.contains("1/9 solved · 10 points"));

    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Merged Avery')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(first)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    board.guess(&app, &browser, 1, 11, Some(other)).await;
    assert_eq!(board.moves(&pool, user).await, moves);
    let unchanged: (String, String) =
        sqlx::query_as("SELECT answers,aliases FROM core_immaculategridboard WHERE id=$1")
            .bind(board.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(unchanged, (saved_answers, saved_aliases));
}

#[tokio::test]
async fn completed_grid_review_uses_published_clues_and_explains_dated_near_misses() {
    let (_directory, pool) = support::empty_sqlite().await;
    let player = support::create_staff(&pool).await;
    support::create_user(&pool, "grid-review-observer").await;
    let campus = school(&pool, "Near Miss Host").await;
    let former_school = school(&pool, "Short Stay College").await;
    let first = profile(&pool, "Avery Original", former_school, Some("2024")).await;
    let linked = profile(&pool, "Avery Linked", campus, Some("2025")).await;
    let other = profile(&pool, "Casey NoResults", campus, None).await;
    let group: i64 = sqlx::query_scalar(
        "INSERT INTO core_debateraliasgroup (label) VALUES ('Avery') RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=$1 WHERE id IN ($2,$3)")
        .bind(group)
        .bind(first)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Near Miss Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1)")
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    for (date, season, debater, place, speaks, hidden) in [
        ("2023-10-01", "2023", linked, 1_i64, 1_i64, true),
        ("2024-10-01", "2024", first, 8, 8, false),
        ("2025-10-01", "2025", linked, 5, 9, false),
        ("2026-09-01", "2026", first, 1, 1, false),
    ] {
        let event = tournament(&pool, &format!("Near Miss {season}"), campus).await;
        sqlx::query("UPDATE core_tournament SET date=$1,season=$2 WHERE id=$3")
            .bind(date)
            .bind(season)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        let result: i64 = sqlx::query_scalar(
            "INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,counts_for_points,ghost_points)
             VALUES (1,$1,1,$2,TRUE,FALSE) RETURNING CAST(id AS BIGINT)",
        ).bind(event).bind(place).fetch_one(&pool).await.unwrap();
        if hidden {
            sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES ($1,$2)")
                .bind(result).bind(linked).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
                     VALUES ($1,$2,1,$3,FALSE,TRUE,$4)")
            .bind(event).bind(debater).bind(speaks).bind(hidden).execute(&pool).await.unwrap();
    }

    let date = "2026-02-03";
    let identity = format!("a{group}");
    let other_identity = format!("d{other}");
    let placement = format!("host:{campus}:4");
    let seasons = "speaks_seasons:4";
    let mut rows = clues("Row");
    let mut columns = clues("Column");
    rows[0] = json!({"key":placement,"label":"Semis or better at Near Miss Host"});
    columns[0] = json!({"key":seasons,"label":"Varsity speaker awards in 4+ seasons"});
    let mut answers = vec![json!({}); 9];
    answers[0] = json!({(&identity):35});
    let board: i64 = sqlx::query_scalar(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
         VALUES ($1,$2,$3,$4,$5,$6) RETURNING CAST(id AS BIGINT)",
    )
    .bind(date)
    .bind(json!(rows).to_string())
    .bind(json!(columns).to_string())
    .bind(json!(answers).to_string())
    .bind(json!({(first.to_string()):identity,(linked.to_string()):identity}).to_string())
    .bind(json!({(&placement):[],(seasons):[]}).to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut guesses = vec![
        json!({"cell":0,"person":identity,"name":"Avery Linked","debater_id":linked,"score":null}),
        json!({"cell":0,"person":other_identity,"name":"Casey NoResults","debater_id":other,"score":null}),
        json!({"cell":1,"person":other_identity,"name":"Other square","debater_id":other,"score":null}),
    ];
    guesses.extend((0..9).map(|cell| json!({"cell":cell,"person":"","name":"","score":0})));
    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)")
        .bind(board)
        .bind(player)
        .bind(json!(guesses).to_string())
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let (observer, _) = Browser::signin_as(&app, "grid-review-observer", false, "/").await;
    let path = format!("{GRID}answers/?day={date}&board={board}&cell=0");
    let review = async || {
        let (status, headers, body) = browser.get(&app, &path).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        serde_json::from_str::<Value>(&body).unwrap()
    };
    let original = review().await;
    assert_eq!(original["approximate"], false);
    assert_eq!(
        original["clues"],
        json!([
            "Semis or better at Near Miss Host",
            "Varsity speaker awards in 4+ seasons"
        ])
    );
    assert_eq!(original["answers"].as_array().unwrap().len(), 1);
    assert_eq!(original["answers"][0]["school"], "Near Miss Host");
    assert_eq!(original["answers"][0]["score"], 35);
    assert_eq!(original["answers"][0]["tier"]["key"], "rare");
    assert_eq!(
        original["misses"],
        json!([
            {"name":"Avery Linked", "matches":[false,false], "details":[null,"Varsity speaker awards in 3 seasons"]},
            {"name":"Casey NoResults", "matches":[false,false]},
        ])
    );

    let update_memberships = async |memberships: Value| {
        sqlx::query("UPDATE core_immaculategridboard SET clue_memberships=$1 WHERE id=$2")
            .bind(memberships.to_string())
            .bind(board)
            .execute(&pool)
            .await
            .unwrap();
    };
    update_memberships(json!({(&placement):[identity],(seasons):[]})).await;
    let published = review().await;
    assert_eq!(published["misses"][0]["matches"], json!([true, false]));
    assert_eq!(
        published["misses"][0]["details"],
        original["misses"][0]["details"]
    );

    update_memberships(json!({})).await;
    let legacy = review().await;
    assert_eq!(legacy["approximate"], true);
    assert_eq!(legacy["misses"][0]["matches"], json!([true, null]));
    assert_eq!(legacy["misses"][1]["matches"], json!([false, null]));
    assert_eq!(observer.get(&app, &path).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn completed_daily_grid_keeps_its_share_text_and_uses_the_same_rarity_in_review() {
    let (_directory, pool) = support::empty_sqlite().await;
    let player = support::create_user(&pool, "completed-grid-player").await;
    let campus = school(&pool, "Completed Grid School").await;
    let mut answers = Vec::new();
    let mut aliases = BTreeMap::new();
    let mut guesses = Vec::new();
    for cell in 0..9 {
        let name = format!("Completed Answer{}", cell + 1);
        let person = profile(&pool, &name, campus, None).await;
        let key = format!("d{person}");
        let score = if cell == 0 { 35 } else { 60 };
        answers.push(json!({(key.clone()):score}));
        guesses
            .push(json!({"cell":cell,"person":key,"debater_id":person,"name":name,"score":score}));
        aliases.insert(person, key);
    }
    let day = grid_day().to_string();
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
         VALUES ($1,$2,$3,$4,$5,'{}') RETURNING CAST(id AS BIGINT)",
    )
    .bind(&day)
    .bind(json!(clues("Row")).to_string())
    .bind(json!(clues("Column")).to_string())
    .bind(json!(answers).to_string())
    .bind(json!(aliases).to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    let board = Board { date: day, id };
    let review = format!("{GRID}answers/?day={}&board={id}&cell=0", board.date);
    let app = support::router(pool.clone());
    for path in [GRID, &review] {
        let (status, headers, _) = support::send(&app, "GET", path, &[], "").await;
        assert_eq!(status, StatusCode::FOUND, "{path}");
        assert!(
            headers[header::LOCATION]
                .to_str()
                .unwrap()
                .starts_with("/auth/login?next="),
            "{path}"
        );
    }
    assert!(board.moves(&pool, player).await.is_empty());

    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)")
        .bind(id)
        .bind(player)
        .bind(json!(guesses).to_string())
        .execute(&pool)
        .await
        .unwrap();
    let (browser, _) = Browser::signin_as(&app, "completed-grid-player", false, "/").await;
    let (status, _, html) = browser.get(&app, GRID).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("You solved every square!"));
    let document = Html::parse_document(&html);
    let puzzle_inputs = Selector::parse("#immaculate-guess, #immaculate-give-up").unwrap();
    assert!(document.select(&puzzle_inputs).next().is_none());
    let share = Selector::parse("#immaculate-share-results").unwrap();
    let share = document
        .select(&share)
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    assert!(share.contains("🟪 35"));
    assert!(share.contains("9/9 solved · 515 points"));
    assert!(!share.contains("Completed Answer"));
    let copy = Selector::parse("button[data-copy-results]").unwrap();
    assert!(
        document
            .select(&copy)
            .any(|button| button.text().collect::<String>().contains("Copy results"))
    );
    assert!(html.contains("Rare · 35 pts"));
    let (status, _, payload) = browser.get(&app, &review).await;
    assert_eq!(status, StatusCode::OK);
    let payload: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(payload["answers"][0]["score"], 35);
    assert_eq!(payload["answers"][0]["name"], "Completed Answer1");
    assert_eq!(payload["answers"][0]["tier"]["key"], "rare");

    let first_answer = guesses[0]["debater_id"].as_i64().unwrap();
    board.guess(&app, &browser, 0, 9, Some(first_answer)).await;
    assert_eq!(board.moves(&pool, player).await, guesses);
}

#[tokio::test]
async fn daily_personal_best_distinguishes_first_finish_ties_and_improvements() {
    let (_directory, pool) = support::empty_sqlite().await;
    let player = support::create_staff(&pool).await;
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let today = grid_day();
    let previous = today - Days::new(14);
    for date in [today, previous] {
        sqlx::query(
            "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
             VALUES ($1,$2,$3,$4,'{}','{}')",
        )
        .bind(date.to_string())
        .bind(json!(clues("Row")).to_string())
        .bind(json!(clues("Column")).to_string())
        .bind(json!(vec![json!({}); 9]).to_string())
        .execute(&pool)
        .await
        .unwrap();
    }
    let save = async |date: NaiveDate, points: i64, last: i64| {
        let mut guesses = vec![json!({"cell":0,"person":"d99","name":"Miss","score":null})];
        for cell in 0..9 {
            let value = if cell == 8 { last } else { points };
            guesses
                .push(json!({"cell":cell,"person":format!("d{cell}"),"name":"Pick","score":value}));
        }
        sqlx::query(
            "INSERT INTO core_immaculategridplay (board_id,user_id,guesses)
             SELECT id,$1,$2 FROM core_immaculategridboard WHERE date=$3
             ON CONFLICT(board_id,user_id) DO UPDATE SET guesses=excluded.guesses",
        )
        .bind(player)
        .bind(json!(guesses).to_string())
        .bind(date.to_string())
        .execute(&pool)
        .await
        .unwrap();
    };
    let best = Selector::parse(".immaculate-summary a[href$='#leaders-personal'] strong").unwrap();
    let score = |html: &str| {
        Html::parse_document(html)
            .select(&best)
            .next()
            .map(|node| node.text().collect::<String>())
    };
    assert!(score(&browser.get(&app, GRID).await.2).is_none());
    save(today, 0, 0).await;
    let first = browser.get(&app, GRID).await.2;
    assert_eq!(score(&first).as_deref(), Some("-5"));
    assert!(!first.contains("personal best"));
    // Matching an earlier board without solving a square is not a personal best.
    save(previous, 0, 0).await;
    let unsolved = browser.get(&app, GRID).await.2;
    assert!(unsolved.contains("Grid complete."));
    assert!(!unsolved.contains("personal best"));

    save(previous, 40, 40).await;
    let lower = browser.get(&app, GRID).await.2;
    assert_eq!(score(&lower).as_deref(), Some("355"));
    assert!(!lower.contains("personal best"));
    save(today, 40, 40).await;
    assert!(
        browser
            .get(&app, GRID)
            .await
            .2
            .contains("You tied your personal best!")
    );
    let leaderboard = browser.get(&app, "/immaculate-grid/leaderboard/").await.2;
    let caption = Selector::parse("#leaders-all-time time").unwrap();
    let document = Html::parse_document(&leaderboard);
    let original = document.select(&caption).next().unwrap();
    assert_eq!(
        original.value().attr("datetime"),
        Some(previous.to_string().as_str())
    );
    let boards = Selector::parse(".personal-rankings tbody th a").unwrap();
    let links: Vec<_> = document
        .select(&boards)
        .map(|a| a.attr("href").unwrap())
        .collect();
    assert_eq!(
        links,
        [
            format!("{GRID}leaderboard/me/?day={previous}"),
            format!("{GRID}leaderboard/me/?day={today}"),
        ]
    );

    save(today, 40, 41).await;
    let narrow = browser.get(&app, GRID).await.2;
    assert!(narrow.contains("You beat 355 by 1 point."));
    save(today, 41, 41).await;
    for _ in 0..2 {
        let improved = browser.get(&app, GRID).await.2;
        assert_eq!(score(&improved).as_deref(), Some("364"));
        assert!(improved.contains("New personal best!"));
        assert!(improved.contains("You beat 355 by 9 points."));
        let share = Selector::parse("#immaculate-share-results").unwrap();
        let doc = Html::parse_document(&improved);
        let text = doc
            .select(&share)
            .next()
            .unwrap()
            .text()
            .collect::<String>();
        assert!(text.contains("364 points"));
        assert!(!text.contains("355"));
    }
}

#[tokio::test]
async fn infinite_best_boards_are_scoped_to_the_player_and_survive_a_new_game() {
    let (_dir, pool) = support::empty_sqlite().await;
    exercise_infinite_history(&pool).await;
}

async fn exercise_infinite_history(pool: &AnyPool) {
    let owner = support::create_user(pool, "infinite-history").await;
    let other = support::create_user(pool, "infinite-rival").await;
    let app = support::router(pool.clone());
    let (player, _) = Browser::signin_as(&app, "infinite-history", false, "/").await;
    let (rival, _) = Browser::signin_as(&app, "infinite-rival", false, "/").await;
    let leaders = "/immaculate-grid/leaderboard/";
    let infinite = "/immaculate-grid/infinite/";
    assert!(player.get(&app, leaders).await.2.contains("Finish an"));
    let sqlite = pool.acquire().await.unwrap().backend_name() == "SQLite";
    let sql = if sqlite {
        "INSERT INTO core_immaculategridinfiniteplay (user_id,share_key,board,guesses,completed_at)
        VALUES ($1,$2,$3,$4,'2026-11-19 02:31:59') RETURNING CAST(id AS BIGINT)"
    } else {
        "INSERT INTO core_immaculategridinfiniteplay (user_id,share_key,board,guesses,completed_at)
        VALUES ($1,$2,CAST($3 AS JSONB),CAST($4 AS JSONB),'2026-11-19 02:31:59+00') RETURNING CAST(id AS BIGINT)"
    };
    let save = async |user: i64, n: i64, value: i64, count: i64| {
        let board = json!({"id":n, "date":"2026-11-17", "rows":clues("Saved"), "columns":clues("Column"),
            "aliases":{},"clue_memberships":{}, "answers":vec![json!({});9]});
        let mut guesses = vec![json!({"cell":2,"person":"d100","name":"Owner miss","score":null})];
        for cell in (0..count).rev() {
            guesses.push(json!({"cell":cell,"person":format!("d{cell}"),"name":format!("Person {n}-{cell}"),"score":value+cell}));
        }
        sqlx::query_scalar::<_, i64>(sql)
            .bind(user)
            .bind(format!("{n:032x}"))
            .bind(board.to_string())
            .bind(json!(guesses).to_string())
            .fetch_one(pool)
            .await
            .unwrap()
    };
    for n in 100..110 {
        save(other, n, 90, 9).await;
    }
    let unfinished = save(owner, 120, 92, 8).await;
    let first = save(owner, 121, 50, 9).await;
    let second = save(owner, 122, 50, 9).await;
    for n in 123..134 {
        save(owner, n, 170 - n, 9).await;
    }
    let stored = async |id: i64| {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT score, CAST(CASE WHEN finished THEN 1 ELSE 0 END AS BIGINT)
             FROM core_immaculategridinfiniteplay WHERE id=$1",
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
    };
    assert_eq!(stored(first).await, (481, 1));
    // Correcting a saved game corrects its score.
    let correct = async |guesses: &str| {
        let sql = if sqlite {
            "UPDATE core_immaculategridinfiniteplay SET guesses=$1 WHERE id=$2"
        } else {
            "UPDATE core_immaculategridinfiniteplay SET guesses=CAST($1 AS JSONB) WHERE id=$2"
        };
        sqlx::query(sql)
            .bind(guesses)
            .bind(unfinished)
            .execute(pool)
            .await
            .unwrap();
    };
    let original: String = sqlx::query_scalar(
        "SELECT CAST(guesses AS TEXT) FROM core_immaculategridinfiniteplay WHERE id=$1",
    )
    .bind(unfinished)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(stored(unfinished).await, (759, 0));
    correct(r#"[{"cell":0,"score":7},{"cell":0,"score":9},{"cell":1,"score":0},{"cell":0,"score":null}]"#).await;
    assert_eq!(stored(unfinished).await, (4, 0));
    correct(&original).await;
    assert_eq!(stored(unfinished).await, (759, 0));
    let summary = player.get(&app, infinite).await.2;
    assert!(summary.contains("Your top 10 · Best 481"), "{summary}");
    let (status, _, page) = player.get(&app, leaders).await;
    assert_eq!(status, StatusCode::OK);
    let doc = Html::parse_document(&page);
    let selector = Selector::parse("#leaders-infinite-personal ~ tbody tr").unwrap();
    let rows = doc.select(&selector).collect::<Vec<_>>();
    assert_eq!(rows.len(), 10);
    let link = Selector::parse("th a").unwrap();
    let url = |id| format!("{leaders}me/?infinite={id}");
    for (i, id) in [first, second].iter().enumerate() {
        let row = rows[i];
        assert_eq!(
            row.select(&link).next().unwrap().attr("href"),
            Some(url(*id).as_str())
        );
        assert_eq!(
            row.select(&Selector::parse("td").unwrap())
                .next()
                .unwrap()
                .inner_html(),
            "1"
        );
        let text = row.text().collect::<String>();
        assert!(
            text.contains("481") && text.contains("Nov 18, 2026") && text.contains("9:31 PM EST"),
            "{text}"
        );
    }
    let preview = rows[0]
        .select(&Selector::parse(".personal-grid-preview span").unwrap())
        .map(|sq| sq.inner_html())
        .collect::<Vec<_>>();
    assert_eq!(
        preview,
        ["50", "51", "52", "53", "54", "55", "56", "57", "58"]
    );
    assert!(!page.contains("Owner miss"));
    assert!(!page.contains(&url(unfinished)));
    assert_eq!(
        player.get(&app, &url(unfinished)).await.0,
        StatusCode::NOT_FOUND
    );
    let review =
        format!("{GRID}answers/?mode=saved&infinite={first}&day=2026-11-17&board=121&cell=2");
    assert_eq!(rival.get(&app, &url(first)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(rival.get(&app, &review).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        support::send(&app, "GET", &url(first), &[], "").await.0,
        StatusCode::FOUND
    );
    assert_eq!(
        player
            .get(&app, &review.replace("board=121", "board=122"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        player.get(&app, &review.replace("11-17", "11-18")).await.0,
        StatusCode::NOT_FOUND
    );
    for mode in ["on", "off"] {
        let switch = player
            .submit(&app, "/immaculate-grid/incognito/", &[("incognito", mode)])
            .await;
        assert_eq!(switch.0, StatusCode::FOUND);
        let (status, headers, body) = player.get(&app, &url(first)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("private")
        );
        assert!(body.contains("481 total points") && body.contains("Person 121-0"));
        assert!(body.contains("Owner miss") && body.contains("#leaders-infinite-personal"));
        assert_eq!(body.matches("data-review-cell=").count(), 9);
        assert_eq!(player.get(&app, &review).await.0, StatusCode::OK);
    }
    let shared = format!("{infinite}results/{:032x}/", 121);
    let (status, _, page) = support::send(&app, "GET", &shared, &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!page.contains("Owner miss") && !page.contains("data-review-cell"));
    assert!(page.contains("#leaders-infinite"));

    // An entire top ten can move to Archived. Both score cutoffs must be
    // selected after filtering, even when all ten scores are tied.
    sqlx::query("UPDATE core_immaculategridinfiniteplay SET archive_reason='Multiple time clues' WHERE user_id=$1 OR id=$2")
        .bind(other).bind(first).execute(pool).await.unwrap();
    let archive = format!("{leaders}?archived=1");
    let main = player.get(&app, leaders).await.2;
    let (status, _, old) = player.get(&app, &archive).await;
    assert_eq!(status, StatusCode::OK);
    assert!(main.contains("Archived scores") && old.contains("Current scores"));
    for section in [
        "leaders-today",
        "leaders-week",
        "leaders-all-time",
        "leaders-personal",
        "leaders-career-total",
        "leaders-career-average",
    ] {
        let marker = format!("id=\"{section}\"");
        assert!(main.contains(&marker), "missing {section}");
        assert!(!old.contains(&marker), "archived Daily section {section}");
    }
    assert!(old.contains("id=\"leaders-infinite\"") && old.contains("id=\"leaders-duel\""));
    assert!(!main.contains(&url(first)) && main.contains(&url(second)));
    assert!(old.contains(&url(first)) && !old.contains(&url(second)));
    assert!(!old.contains(&url(unfinished)));
    assert!(old.contains("Multiple time clues") && !main.contains("Multiple time clues"));
    let public = Selector::parse("#leaders-infinite ~ tbody th a").unwrap();
    for (html, expected) in [(&main, 122), (&old, 100)] {
        let document = Html::parse_document(html);
        let mut links = document.select(&public);
        let first_link = links.next().unwrap().attr("href").unwrap();
        assert_eq!(first_link, format!("{infinite}results/{expected:032x}/"));
        assert_eq!(links.count(), 9);
    }
    let (_, _, detail) = player.get(&app, &url(first)).await;
    assert!(detail.contains("?archived=1#leaders-infinite-personal"));
    assert!(detail.contains("Owner miss") && detail.contains("481 total points"));
    assert_eq!(rival.get(&app, &url(first)).await.0, StatusCode::NOT_FOUND);
    let (_, _, public_board) = support::send(&app, "GET", &shared, &[], "").await;
    assert!(public_board.contains("?archived=1#leaders-infinite"));
    assert!(!public_board.contains("Owner miss") && !public_board.contains("data-review-cell"));
}

pub(super) async fn finished_daily_board(pool: &AnyPool, owner: i64, day: NaiveDate) -> i64 {
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
         VALUES ($1,$2,$3,$4,'{}','{}') RETURNING CAST(id AS BIGINT)",
    )
    .bind(day.to_string())
    .bind(json!(clues("Historical row")).to_string())
    .bind(json!(clues("Historical column")).to_string())
    .bind(json!(vec![json!({}); 9]).to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    let mut guesses = vec![json!({"cell":3,"person":"d22","name":"Private miss","score":null})];
    for cell in (0..9).rev() {
        guesses.push(json!({"cell":cell,"person":format!("d{cell}"),"name":format!("Pick {cell}"),"score":cell}));
    }
    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)")
        .bind(id)
        .bind(owner)
        .bind(json!(guesses).to_string())
        .execute(pool)
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn personal_boards_are_private_finished_history_even_after_switching_incognito() {
    let (_directory, pool) = support::empty_sqlite().await;
    let owner = support::create_staff(&pool).await;
    support::create_user(&pool, "other-grid-player").await;
    let day = grid_day() - Days::new(21);
    let id = finished_daily_board(&pool, owner, day).await;
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let (other, _) = Browser::signin_as(&app, "other-grid-player", false, "/").await;
    let url = format!("{GRID}leaderboard/me/?day={day}");
    let leaders = format!("{GRID}leaderboard/");
    let page = browser.get(&app, &leaders).await.2;
    let squares = Selector::parse(".personal-grid-preview span").unwrap();
    let preview: Vec<_> = Html::parse_document(&page)
        .select(&squares)
        .map(|cell| cell.inner_html())
        .collect();
    assert_eq!(preview, ["0", "1", "2", "3", "4", "5", "6", "7", "8"]);
    assert!(page.contains(&url));
    assert!(!page.contains("Private miss"));
    assert_eq!(
        support::send(&app, "GET", &url, &[], "").await.0,
        StatusCode::FOUND
    );
    let (status, _, missing) = other.get(&app, &url).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(missing.contains("Back to your top 10"));
    assert!(!missing.contains("Pick 8"));
    let empty = other.get(&app, &leaders).await.2;
    assert!(empty.contains("to see it here"));
    assert!(!empty.contains(&url));
    let public = format!("{GRID}leaderboard/{owner}/?day={day}");
    assert_eq!(other.get(&app, &public).await.0, StatusCode::NOT_FOUND);
    for mode in ["on", "off"] {
        let switch = browser
            .submit(&app, "/immaculate-grid/incognito/", &[("incognito", mode)])
            .await;
        assert_eq!(switch.0, StatusCode::FOUND);
        let (status, headers, board) = browser.get(&app, &url).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::VARY], "Cookie");
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("private")
        );
        assert!(board.contains("Your grid"));
        assert!(board.contains("Historical row clue 0"));
        assert!(board.contains("Historical column clue 2"));
        assert!(board.contains("Pick 8"));
        assert!(board.contains("Private miss"));
        assert!(board.contains("31 total points"));
        assert!(board.contains("/immaculate-grid/leaderboard/#leaders-personal"));
        assert_eq!(board.matches("data-review-cell=").count(), 9);
        assert!(!board.contains("data-guess-url"));
    }
    let mut hidden = clues("Historical row");
    hidden[0]["subject"] = json!("d99999999");
    sqlx::query("UPDATE core_immaculategridboard SET rows=$1 WHERE id=$2")
        .bind(json!(hidden).to_string())
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let (status, _, missing) = browser.get(&app, &url).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!missing.contains("Historical row"));
    assert!(!missing.contains("Private miss"));
    sqlx::query("UPDATE core_immaculategridboard SET replaced_at=CURRENT_TIMESTAMP WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(browser.get(&app, &url).await.0, StatusCode::NOT_FOUND);
    assert!(!browser.get(&app, &leaders).await.2.contains(&url));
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
    let (status, _, initial) = browser.get(&app, GRID).await;
    assert_eq!(status, StatusCode::OK);
    let give_up = Selector::parse(r#"[form="immaculate-give-up"]:not([value="all"])"#).unwrap();
    // The page script enables this button once its confirmation is ready.
    let give_up_board =
        Selector::parse(r#"[form="immaculate-give-up"][name="cell"][value="all"][disabled]"#)
            .unwrap();
    let initial = Html::parse_document(&initial);
    assert_eq!(initial.select(&give_up).count(), 9);
    assert_eq!(initial.select(&give_up_board).count(), 1);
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
    let partial = browser.get(&app, GRID).await;
    assert_eq!(partial.0, StatusCode::OK);
    let share_text = Selector::parse("#immaculate-share-results").unwrap();
    let play_page = Html::parse_document(&partial.2);
    let play_url = Selector::parse("main[data-play-url]").unwrap();
    assert_eq!(
        play_page
            .select(&play_url)
            .next()
            .unwrap()
            .attr("data-play-url"),
        Some(GRID)
    );
    let share = play_page
        .select(&share_text)
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    assert_eq!(
        share,
        format!(
            concat!(
                "APDA Immaculate Grid · {}\n",
                "🟪 70 | ⬜ — | ⬜ —\n⬜ — | ⬜ — | ⬜ —\n⬜ — | ⬜ — | ⬜ —\n",
                "1/9 solved · 65 points\n2 guesses · 5 penalty points",
            ),
            board.date
        )
    );
    assert_eq!(
        browser.get(&app, &answers_path).await.0,
        StatusCode::FORBIDDEN
    );
    board.guess(&app, &browser, 1, 2, None).await;
    let after_give_up = board.moves(&pool, player).await;
    assert_eq!(after_give_up[2]["name"], "Backup Entry1");
    assert_eq!(after_give_up[2]["score"], 0);
    board.guess(&app, &browser, 1, 3, None).await;
    assert_eq!(board.moves(&pool, player).await, after_give_up);
    let (status, _, page) = browser.get(&app, GRID).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Given up · 0 pts"));
    let page = Html::parse_document(&page);
    assert_eq!(page.select(&give_up).count(), 7);
    assert_eq!(page.select(&give_up_board).count(), 1);
    // An outdated page and a form that names a debater leave the open squares alone.
    board.guess(&app, &browser, "all", 2, None).await;
    board.guess(&app, &browser, "all", 3, Some(low)).await;
    assert_eq!(board.moves(&pool, player).await, after_give_up);
    board.guess(&app, &browser, "all", 3, None).await;
    let moves = board.moves(&pool, player).await;
    assert_eq!(moves[..3], after_give_up);
    assert_eq!(moves.len(), 10);
    for (cell, revealed) in (2..9).zip(&moves[3..]) {
        assert_eq!(revealed["cell"], cell);
        assert_eq!(revealed["name"], format!("Backup Entry{cell}"));
        assert_eq!(revealed["score"], 0);
    }
    board.guess(&app, &browser, "all", 10, None).await;
    assert_eq!(board.moves(&pool, player).await, moves);
    let completed = browser.get(&app, GRID).await;
    assert_eq!(completed.0, StatusCode::OK);
    let completed_page = Html::parse_document(&completed.2);
    assert_eq!(completed_page.select(&give_up).count(), 0);
    assert_eq!(completed_page.select(&give_up_board).count(), 0);
    let share = completed_page
        .select(&share_text)
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    assert!(share.contains('🟪'));
    assert!(!share.contains("Bench Barrington"));
    assert!(!share.contains("Wrong Suggestion"));
    let copy = Selector::parse("button[data-copy-results]").unwrap();
    assert!(
        completed_page
            .select(&copy)
            .next()
            .unwrap()
            .text()
            .collect::<String>()
            .contains("Copy results")
    );
    let guess_form = Selector::parse("#immaculate-guess").unwrap();
    assert!(completed_page.select(&guess_form).next().is_none());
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
    let observed = json!([
        {"cell":0,"person":"d100","name":"Public correct answer","score":60},
        {"cell":1,"person":"d101","name":"Private missed guess","score":null},
    ]);
    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)")
        .bind(board.id)
        .bind(observer)
        .bind(observed.to_string())
        .execute(&pool)
        .await
        .unwrap();
    let observed_path = format!("{GRID}leaderboard/{observer}/");
    assert_eq!(
        support::send(&app, "GET", &observed_path, &[], "").await.0,
        StatusCode::FOUND
    );
    let observed_board = browser
        .get(&app, &format!("{observed_path}?day={}", board.date))
        .await;
    assert_eq!(observed_board.0, StatusCode::OK);
    let doc = Html::parse_document(&observed_board.2);
    let text = doc.root_element().text().collect::<String>();
    assert!(text.contains("Public correct answer"));
    assert!(text.contains("1 incorrect"));
    assert!(!text.contains("Private missed guess"));
    assert!(
        doc.select(&Selector::parse("#immaculate-miss-names,[data-review-cell]").unwrap())
            .next()
            .is_none()
    );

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
    assert_eq!(
        browser
            .submit(&app, setting, &[("incognito", "on")])
            .await
            .0,
        StatusCode::FOUND
    );
    let same_key: String =
        sqlx::query_scalar("SELECT grid_incognito_key FROM core_user WHERE id=$1")
            .bind(player)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(same_key, key);
    let referenced = browser
        .get(&app, &format!("{GRID}leaderboard/{key}/"))
        .await;
    assert_eq!(referenced.0, StatusCode::OK);
    let referenced_main = referenced
        .2
        .split("<div class=\"container-fluid\">")
        .nth(1)
        .unwrap_or(&referenced.2);
    assert!(referenced_main.contains("Incognito"));
    assert!(!referenced_main.contains("Fixture Staff"));
    assert_eq!(
        browser.get(&app, &player_path).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        browser
            .submit(&app, setting, &[("incognito", "off")])
            .await
            .0,
        StatusCode::FOUND
    );
    assert_eq!(
        browser
            .get(&app, &format!("{GRID}leaderboard/{key}/"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(browser.get(&app, &player_path).await.0, StatusCode::OK);
    assert_eq!(board.moves(&pool, player).await, moves);
}
