use axum::{
    Router,
    http::{StatusCode, header},
};
use chrono::Utc;
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser};

const LOBBY: &str = "/immaculate-grid/infinite/1v1/";

fn assert_duel_boards(page: &str, can_review: bool) {
    let html = Html::parse_document(page);
    let selector = |css| Selector::parse(css).unwrap();
    let boards: Vec<_> = html.select(&selector("table.immaculate-board")).collect();
    assert_eq!(boards.len(), 2);
    let (mine, theirs) = (boards[0], boards[1]);
    let clues = |board: scraper::ElementRef<'_>| {
        board
            .select(&selector("th[scope]"))
            .map(|th| th.text().collect::<String>())
            .collect::<Vec<_>>()
    };
    assert_eq!(clues(mine).len(), 6);
    assert_eq!(clues(mine), clues(theirs));
    for board in boards {
        assert_eq!(board.select(&selector("tbody > tr")).count(), 3);
        assert_eq!(board.select(&selector("td .immaculate-square")).count(), 9);
    }
    assert!(
        mine.select(&selector("[data-duel-square]"))
            .next()
            .is_none()
    );
    let squares: Vec<_> = theirs
        .select(&selector("td[data-duel-square]"))
        .map(|td| td.attr("data-duel-square").unwrap())
        .collect();
    assert_eq!(squares, ["0", "1", "2", "3", "4", "5", "6", "7", "8"]);
    assert_eq!(theirs.select(&selector("[data-duel-points]")).count(), 9);
    assert_eq!(theirs.select(&selector("[data-duel-penalty]")).count(), 9);
    let review_count = if can_review { 9 } else { 0 };
    assert_eq!(theirs.select(&selector("button")).count(), review_count);
    assert_eq!(
        theirs
            .select(&selector("[data-review-cell] [data-duel-pick]"))
            .count(),
        review_count
    );
}

async fn snapshot(app: &Router, url: &str, browser: &Browser) -> Value {
    let (status, headers, body) = browser.get(app, &format!("{url}?state=1")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert!(!body.contains("guesses") && !body.contains("answers"));
    serde_json::from_str(&body).unwrap()
}

async fn submit(app: &Router, url: &str, player: &Browser, moves: &str, cell: usize, answer: &str) {
    let (_, headers, body) = player
        .submit(
            app,
            url,
            &[
                ("board", "123"),
                ("round", "1"),
                ("attempts", moves),
                ("cell", &cell.to_string()),
                ("debater", answer),
            ],
        )
        .await;
    assert_eq!(headers.get(header::LOCATION).unwrap(), url, "{body}");
}

// Freeze a small playable board so HTTP coverage is independent of which
// tournaments fall in the generator's moving four-year window.
async fn seed_round(pool: &AnyPool, code: &str, board: &Value, seconds: i64, limit: Option<i64>) {
    let mut tx = pool.begin().await.unwrap();
    let start = Utc::now().timestamp_millis() - seconds * 1000;
    let sql = if tx.backend_name() == "SQLite" {
        "INSERT INTO core_immaculategridduelgame (invite_code,round_number,board,starts_ms,ends_ms)
         VALUES ($1,1,$2,$3,$4)"
    } else {
        "INSERT INTO core_immaculategridduelgame (invite_code,round_number,board,starts_ms,ends_ms)
         VALUES ($1,1,CAST($2 AS JSONB),$3,$4)"
    };
    sqlx::query(sql)
        .bind(code)
        .bind(board.to_string())
        .bind(start)
        .bind(limit.map(|s| start + s * 1000))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE core_immaculategridduelseries SET round_number=1,ready_id=NULL WHERE invite_code=$1")
        .bind(code).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO core_immaculategridduelplay (invite_code, round_number, user_id)
        SELECT invite_code,1,host_id FROM core_immaculategridduelseries WHERE invite_code=$1
        UNION ALL SELECT invite_code,1,guest_id FROM core_immaculategridduelseries WHERE invite_code=$1")
        .bind(code).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn separate_duel_results_and_private_live_boards() {
    let (_dir, pool) = support::empty_sqlite().await;
    exercise(&pool).await;
}

pub(super) async fn exercise(pool: &AnyPool) {
    let app = support::router(pool.clone());
    let host = support::create_user(pool, "DuelHost").await;
    support::create_user(pool, "DuelGuest").await;
    support::create_user(pool, "DuelObserver").await;
    let (a, _) = Browser::signin_as(&app, "DuelHost", false, LOBBY).await;
    let (b, _) = Browser::signin_as(&app, "DuelGuest", false, LOBBY).await;
    let (observer, _) = Browser::signin_as(&app, "DuelObserver", false, LOBBY).await;
    assert!(a.get(&app, LOBBY).await.2.contains("Create invite link"));
    let school = support::school(pool, "Duel College").await;
    let mut ids = Vec::new();
    let mut board = json!({"id":123,"date":"2026-04-25","aliases":{},"answers":[],
        "rows":[],"columns":[],"clue_memberships":{}});
    for axis in ["rows", "columns"] {
        for i in 0..3 {
            let clue = format!("{axis} {i}");
            board[axis]
                .as_array_mut()
                .unwrap()
                .push(json!({"key":clue,"label":clue}));
        }
    }
    for index in 0..9 {
        let id = support::profile(pool, &format!("DuelAnswer Number{index}"), school, None).await;
        ids.push(id.to_string());
        board["aliases"][id.to_string()] = json!(format!("d{id}"));
        board["answers"]
            .as_array_mut()
            .unwrap()
            .push(json!({(format!("d{id}")): 40}));
    }
    for mode in ["race", "points", "penalty"] {
        let (status, headers, _) = a
            .submit(
                &app,
                LOBBY,
                &[
                    ("mode", mode),
                    ("time_limit_seconds", "60"),
                    ("penalty_points", "3"),
                    ("penalty_interval_seconds", "60"),
                ],
            )
            .await;
        assert_eq!(status, StatusCode::FOUND);
        let url = headers[header::LOCATION].to_str().unwrap();
        let code = url.strip_prefix(LOBBY).unwrap().trim_end_matches('/');
        assert_eq!(code.len(), 32);
        assert_eq!(
            support::send(&app, "GET", url, &[], "").await.0,
            StatusCode::FOUND
        );
        assert!(a.get(&app, url).await.2.contains("Copy link"));
        assert!(b.get(&app, url).await.2.contains("Join and get ready"));
        let mut invalid = b.clone();
        invalid.csrf.clear();
        assert_eq!(
            invalid.submit(&app, url, &[("action", "join")]).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            b.submit(&app, url, &[("action", "join")]).await.0,
            StatusCode::FOUND
        );
        assert!(a.get(&app, url).await.2.contains("Start countdown"));
        assert_eq!(observer.get(&app, url).await.0, StatusCode::FORBIDDEN);
        assert_eq!(
            observer.submit(&app, url, &[("action", "join")]).await.0,
            StatusCode::FORBIDDEN
        );
        seed_round(
            pool,
            code,
            &board,
            if mode == "penalty" { 130 } else { 5 },
            (mode == "points").then_some(60),
        )
        .await;
        let review = format!(
            "/immaculate-grid/answers/?mode=duel&day=2026-04-25&board=123&room={code}&cell=0"
        );
        let saved = format!("/immaculate-grid/leaderboard/me/?room={code}&round=1");
        let saved_answers = review.replace("mode=duel", "mode=saved&round=1");
        assert_eq!(a.get(&app, &saved).await.0, StatusCode::NOT_FOUND);
        assert_eq!(a.get(&app, &saved_answers).await.0, StatusCode::NOT_FOUND);
        assert_eq!(a.get(&app, &review).await.0, StatusCode::NOT_FOUND);
        let markup = a.get(&app, url).await.2;
        assert!(markup.contains("data-cell=\"0\""));
        assert_eq!(markup.contains("Lock my score"), mode != "race");
        assert!(!markup.contains("immaculate-give-up"));
        submit(&app, url, &a, "0", 0, &ids[0]).await;
        submit(&app, url, &a, "0", 1, &ids[1]).await;
        let live = snapshot(&app, url, &b).await;
        assert_eq!(live["opponent"]["solved"], 1);
        assert_eq!(live["me"]["solved"], 0);
        let squares = live["opponent"]["squares"].as_array().unwrap();
        assert_eq!(squares.len(), 9);
        assert_eq!(squares[0], json!({"points":40,"penalty":0}));
        assert!(
            squares[1..]
                .iter()
                .all(|s| s == &json!({"points":null,"penalty":0}))
        );
        let their_page = b.get(&app, url).await.2;
        assert_duel_boards(&their_page, false);
        assert!(!their_page.contains("DuelAnswer") && !their_page.contains("data-answer-key"));
        let unchanged = b.get(&app, &format!("{url}?state=1&seen=1")).await.2;
        assert!(!unchanged.contains("squares"));
        assert_eq!(
            observer.get(&app, &format!("{url}?state=1&seen=0")).await.0,
            StatusCode::FORBIDDEN
        );
        let lock = [
            ("action", "lock"),
            ("board", "123"),
            ("round", "1"),
            ("attempts", "1"),
        ];
        match mode {
            "race" => {
                a.submit(&app, url, &lock).await;
                a.submit(
                    &app,
                    url,
                    &[
                        ("round", "1"),
                        ("board", "123"),
                        ("attempts", "1"),
                        ("cell", "1"),
                        ("give_up", "1"),
                    ],
                )
                .await;
                assert_eq!(snapshot(&app, url, &a).await["me"]["locked"], false);
                for (cell, id) in ids.iter().enumerate().skip(1) {
                    submit(&app, url, &a, &cell.to_string(), cell, id).await;
                }
                submit(&app, url, &b, "0", 0, &ids[0]).await;
                assert_eq!(snapshot(&app, url, &b).await["me"]["solved"], 0);
            }
            "points" => {
                assert_eq!(
                    live["ends"].as_i64().unwrap() - live["starts"].as_i64().unwrap(),
                    60000
                );
                sqlx::query(
                    "UPDATE core_immaculategridduelgame SET ends_ms=$1 WHERE invite_code=$2",
                )
                .bind(Utc::now().timestamp_millis() - 1)
                .bind(code)
                .execute(pool)
                .await
                .unwrap();
                submit(&app, url, &a, "1", 1, &ids[1]).await;
                assert_eq!(snapshot(&app, url, &a).await["me"]["score"], 40);
            }
            _ => {
                assert_eq!(live["opponent"]["score"], 34);
                a.submit(&app, url, &lock).await;
                // Only the player who can no longer guess gets the key and picks.
                assert_eq!(a.get(&app, &review).await.0, StatusCode::OK);
                assert_eq!(b.get(&app, &review).await.0, StatusCode::NOT_FOUND);
                let locked = a.get(&app, url).await.2;
                assert_duel_boards(&locked, true);
                assert!(locked.contains("data-answer-key") && locked.contains("data-duel-key"));
                assert!(!locked.contains("data-cell="));
                let active = b.get(&app, url).await.2;
                assert_duel_boards(&active, false);
                assert!(!active.contains("DuelAnswer") && !active.contains("data-answer-key"));
                let forged = b
                    .get(&app, &format!("{url}?state=1&reveal=1&locked=1"))
                    .await
                    .2;
                assert!(!forged.contains("DuelAnswer") && !forged.contains("debater_id"));
                submit(&app, url, &a, "1", 1, &ids[1]).await;
                assert_eq!(snapshot(&app, url, &a).await["me"]["solved"], 1);
                submit(&app, url, &b, "0", 1, &ids[2]).await;
                let first = snapshot(&app, url, &a).await;
                assert_eq!(first["opponent"]["score"], -11);
                assert_eq!(
                    first["opponent"]["squares"][1],
                    json!({"points":null,"penalty":5})
                );
                submit(&app, url, &b, "1", 1, &ids[3]).await;
                submit(&app, url, &b, "2", 1, &ids[1]).await;
                let update = snapshot(&app, url, &a).await;
                assert_eq!(update["phase"], "playing");
                assert_eq!(
                    update["opponent"]["squares"][1],
                    json!({"points":40, "penalty":10, "name":"DuelAnswer Number1", "tier":"rare"})
                );
                let view = a.get(&app, url).await.2;
                assert_duel_boards(&view, true);
                assert!(view.contains("DuelAnswer Number1") && view.contains("−10"));
                assert!(
                    !view.contains("DuelAnswer Number2") && !view.contains("DuelAnswer Number3")
                );
                assert_eq!(b.get(&app, &review).await.0, StatusCode::NOT_FOUND);
                let mut last = lock;
                last[3].1 = "3";
                b.submit(&app, url, &last).await;
                let final_state = snapshot(&app, url, &b).await;
                assert_eq!(final_state["opponent"]["score"], 34);
                assert_eq!(final_state["me"]["score"], 24);
            }
        }
        assert_eq!(snapshot(&app, url, &a).await["phase"], "finished");
        let winner = a.get(&app, url).await.2;
        assert!(winner.contains("You won"));
        assert!(winner.contains(&format!("#duel-{mode}-personal")));
        let other = b.get(&app, url).await.2;
        assert!(other.contains("You lost") && other.contains("DuelAnswer Number0"));
        assert!(other.contains("data-duel-key") && other.contains("data-answer-key"));
        assert_duel_boards(&other, true);
        assert_eq!(a.get(&app, &review).await.0, StatusCode::OK);
        assert_eq!(observer.get(&app, &review).await.0, StatusCode::NOT_FOUND);
        let (status, _, archived) = a.get(&app, &saved).await;
        assert_eq!(status, StatusCode::OK);
        assert!(archived.contains("DuelAnswer Number0"));
        assert!(archived.contains(&format!("#duel-{mode}-personal")));
        assert_eq!(archived.matches("data-duel-own=").count(), 9);
        assert_duel_boards(&archived, true);
        assert!(archived.contains("DuelGuest") && archived.contains("data-duel-key"));
        if mode == "penalty" {
            assert!(archived.contains("DuelAnswer Number1"));
            assert!(!archived.contains("DuelAnswer Number2"));
            assert!(archived.contains("34 total points"));
            assert!(archived.contains("6 time penalty"));
        }
        assert_eq!(a.get(&app, &saved_answers).await.0, StatusCode::OK);
        assert_eq!(observer.get(&app, &saved).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            observer.get(&app, &saved_answers).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            a.get(&app, &saved.replace("round=1", "round=2")).await.0,
            StatusCode::NOT_FOUND
        );
        if mode == "race" {
            assert_eq!(b.get(&app, &saved).await.0, StatusCode::NOT_FOUND);
        }
    }
    let (_, _, body) = a.get(&app, "/immaculate-grid/leaderboard/").await;
    let doc = Html::parse_document(&body);
    for (mode, score) in [("race", "360"), ("points", "40"), ("penalty", "34")] {
        let selector = Selector::parse(&format!("#duel-{mode} ~ tbody tr.table-primary")).unwrap();
        let row = doc
            .select(&selector)
            .next()
            .unwrap()
            .text()
            .collect::<String>();
        assert!(row.contains("DuelHost") && row.contains(score), "{row}");
        let selector = Selector::parse(&format!("#duel-{mode}-personal ~ tbody tr")).unwrap();
        let personal = doc.select(&selector).next().unwrap();
        assert!(personal.text().collect::<String>().contains(score));
        assert!(
            personal
                .select(&Selector::parse("a").unwrap())
                .next()
                .unwrap()
                .attr("href")
                .unwrap()
                .contains("&round=1")
        );
        assert_eq!(
            personal
                .select(&Selector::parse(".personal-grid-preview span").unwrap())
                .count(),
            9
        );
    }
    sqlx::query("UPDATE core_immaculategridduelgame SET archive_reason='Multiple time clues'
        WHERE invite_code IN (SELECT invite_code FROM core_immaculategridduelseries WHERE host_id=$1)")
        .bind(host).execute(pool).await.unwrap();
    let leaders = "/immaculate-grid/leaderboard/";
    let current = a.get(&app, leaders).await.2;
    let archived = a.get(&app, &format!("{leaders}?archived=1")).await.2;
    let old = Html::parse_document(&archived);
    for mode in ["race", "points", "penalty"] {
        let selector = Selector::parse(&format!("#duel-{mode}-personal ~ tbody th a")).unwrap();
        assert!(
            Html::parse_document(&current)
                .select(&selector)
                .next()
                .is_none()
        );
        let link = old.select(&selector).next().unwrap().attr("href").unwrap();
        let (status, _, saved) = a.get(&app, link).await;
        assert_eq!(status, StatusCode::OK);
        assert!(saved.contains(&format!("?archived=1#duel-{mode}-personal")));
        assert!(saved.contains("Archived · Multiple time clues"));
        assert_eq!(observer.get(&app, link).await.0, StatusCode::NOT_FOUND);
    }
    let solo: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM core_immaculategridinfiniteplay WHERE user_id=$1")
            .bind(host)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(solo, 0);

    // Completing nine squares in points mode locks only the finisher. They
    // can review immediately even if the other player has not locked.
    let (_, headers, _) = a.submit(&app, LOBBY, &[("mode", "points")]).await;
    let url = headers[header::LOCATION].to_str().unwrap();
    let code = url.strip_prefix(LOBBY).unwrap().trim_end_matches('/');
    b.submit(&app, url, &[("action", "join")]).await;
    seed_round(pool, code, &board, 5, None).await;
    submit(&app, url, &b, "0", 5, &ids[5]).await;
    for (cell, id) in ids.iter().enumerate() {
        submit(&app, url, &a, &cell.to_string(), cell, id).await;
    }
    let mine = snapshot(&app, url, &a).await;
    let theirs = snapshot(&app, url, &b).await;
    assert_eq!(mine["phase"], "playing");
    assert_eq!(mine["me"]["locked"], true);
    assert_eq!(mine["opponent"]["squares"][5]["name"], "DuelAnswer Number5");
    assert_eq!(theirs["me"]["locked"], false);
    assert_duel_boards(&a.get(&app, url).await.2, true);
    assert_duel_boards(&b.get(&app, url).await.2, false);
    assert!(
        theirs["opponent"]["squares"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s == &json!({"points":40,"penalty":0}))
    );
    let key =
        format!("/immaculate-grid/answers/?mode=duel&day=2026-04-25&board=123&room={code}&cell=1");
    assert_eq!(a.get(&app, &key).await.0, StatusCode::OK);
    assert_eq!(b.get(&app, &key).await.0, StatusCode::NOT_FOUND);
    assert_eq!(observer.get(&app, &key).await.0, StatusCode::NOT_FOUND);
}
