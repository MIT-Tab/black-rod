use super::*;
use crate::immaculate::CELLS;
use axum::{body::Body, http::header};
use sqlx::any::{AnyPoolOptions, install_default_drivers};

async fn signed_in(pool: &AnyPool, user: i64, secret: &str) -> (HeaderMap, String) {
    let session_key = session::create(
        pool,
        &HeaderMap::new(),
        secret.as_bytes(),
        user,
        "fixture",
        false,
        "django.contrib.auth.backends.ModelBackend",
    )
    .await
    .unwrap();
    let (csrf_cookie, csrf) = login::csrf_tokens(&HeaderMap::new()).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        format!("sessionid={session_key}; csrftoken={csrf_cookie}")
            .parse()
            .unwrap(),
    );
    headers.insert(header::HOST, "127.0.0.1".parse().unwrap());
    headers.insert(header::ORIGIN, "http://127.0.0.1".parse().unwrap());
    headers.insert(
        header::CONTENT_TYPE,
        "application/x-www-form-urlencoded".parse().unwrap(),
    );
    (headers, csrf)
}

fn fixture_board(id: u128) -> Board {
    let clues = |keys: [&str; 3]| {
        keys.into_iter()
            .map(|key| super::super::scoring::Clue {
                key: key.to_owned(),
                label: key.to_owned(),
                subject: None,
            })
            .collect()
    };
    Board {
        id,
        date: "2026-11-18".parse().unwrap(),
        rows: clues(["partner:d10", "first:2020", "school:2"]),
        columns: clues(["host:1:8", "SOTY:10", "hybrid"]),
        answers: vec![(30..45).map(|id| (format!("d{id}"), 10)).collect(); 9],
        aliases: Default::default(),
        explanations: Vec::new(),
        clue_memberships: Default::default(),
    }
}

#[tokio::test]
async fn starting_another_practice_board_expires_the_previous_review() {
    let (_fixture, pool) = super::super::tests::archived_grid_database().await;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
         is_active,is_staff,is_superuser,can_view_private_videos)
         VALUES ('practice-restart-owner','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let secret = "practice-restart-fixture";
    let (headers, csrf) = signed_in(&pool, user, secret).await;
    let state = AppState::new(pool.clone(), 2026).with_session_secret(secret.into());
    let day = NaiveDate::from_ymd_opt(2026, 4, 25).unwrap();
    let send = async |method, body: Body| {
        let mut request = Request::builder()
            .method(method)
            .uri(URL)
            .body(body)
            .unwrap();
        *request.headers_mut() = headers.clone();
        page_on(&state, request, day).await
    };
    let start = send(Method::GET, Body::empty()).await;
    assert_eq!(start.status(), StatusCode::OK);
    let body = axum::body::to_bytes(start.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert!(
        std::str::from_utf8(&body)
            .unwrap()
            .contains("Play random board")
    );

    let new_board = async || {
        let response = send(
            Method::POST,
            Body::from(format!("csrfmiddlewaretoken={csrf}")),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(response.headers()[header::LOCATION], URL);
        let stored = StoredSession::read(&pool, &headers, secret.as_bytes())
            .await
            .unwrap()
            .unwrap();
        let practice = play(&stored).unwrap();
        assert_eq!(practice.board.date, day);
        assert!(practice.guesses.is_empty());
        assert!(
            practice
                .board
                .answers
                .iter()
                .all(|square| !square.is_empty())
        );
        practice.board.id
    };
    let first = new_board().await;
    let review = async |board| {
        let uri = format!("/immaculate-grid/answers/?day={day}&board={board}&cell=0&mode=infinite")
            .parse()
            .unwrap();
        super::super::answers(State(state.clone()), OriginalUri(uri), headers.clone())
            .await
            .status()
    };
    assert_eq!(review(first).await, StatusCode::FORBIDDEN);
    let second = new_board().await;
    assert_ne!(first, second);
    assert_eq!(review(first).await, StatusCode::NOT_FOUND);
    assert_eq!(review(second).await, StatusCode::FORBIDDEN);
    let saved: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_immaculategridinfiniteplay),
                (SELECT COUNT(*) FROM core_immaculategridboard)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved, (0, 0));
}

#[tokio::test]
async fn completing_practice_by_giving_up_keeps_daily_progress_and_saves_one_result() {
    exercise_practice_completion(true).await;
}

#[tokio::test]
async fn solving_practice_squares_preserves_daily_rankings_and_unlocks_review() {
    exercise_practice_completion(false).await;
}

async fn exercise_practice_completion(give_up: bool) {
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos)
            VALUES (1,'Practice user','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut board = fixture_board(1234);
    for cell in 0..CELLS {
        let id = (cell + 1) as i64;
        sqlx::query(
            "INSERT INTO core_debater (id,first_name,last_name,status,dino_judge_contact_opt_in,
                dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
                VALUES ($1,'Practice',$2,1,FALSE,FALSE,'[]',FALSE,'',FALSE)",
        )
        .bind(id)
        .bind(cell.to_string())
        .execute(&pool)
        .await
        .unwrap();
        let identity = format!("d{id}");
        board.aliases.insert(id, identity.clone());
        board.answers[cell].insert(identity, 100);
    }
    let daily: i64 = sqlx::query_scalar(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
            VALUES ($1,$2,$3,$4,'{}','{}') RETURNING CAST(id AS BIGINT)",
    )
    .bind(board.date.to_string())
    .bind(json!(board.rows).to_string())
    .bind(json!(board.columns).to_string())
    .bind(json!(board.answers).to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    let daily_guesses =
        json!([{"cell":0,"person":"d1","name":"Daily answer","score":50}]).to_string();
    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,1,$2)")
        .bind(daily)
        .bind(&daily_guesses)
        .execute(&pool)
        .await
        .unwrap();

    let secret = "practice-fixture-key";
    let (headers, csrf) = signed_in(&pool, 1, secret).await;
    let mut stored = StoredSession::read(&pool, &headers, secret.as_bytes())
        .await
        .unwrap()
        .unwrap();
    let (date, id) = (board.date, board.id);
    let practice_board = Play {
        board,
        guesses: Vec::new(),
    };
    stored.values.insert(
        SESSION_KEY.to_owned(),
        serde_json::value::to_raw_value(&practice_board).unwrap(),
    );
    stored
        .refresh(&pool, secret.as_bytes())
        .await
        .unwrap()
        .unwrap();

    let state = AppState::new(pool.clone(), 2026).with_session_secret(secret.to_owned());
    // Open the leaderboard while this old game is still in progress.
    super::super::archive::refresh(&state, game_day())
        .await
        .unwrap();
    let review = async || {
        let path = format!("/immaculate-grid/answers/?day={date}&board={id}&cell=0&mode=infinite");
        super::super::answers(
            State(state.clone()),
            OriginalUri(path.parse().unwrap()),
            headers.clone(),
        )
        .await
    };
    assert_eq!(review().await.status(), StatusCode::FORBIDDEN);
    for cell in 0..CELLS {
        let action = if give_up {
            "give_up=1".to_owned()
        } else {
            format!("debater={}", cell + 1)
        };
        // Give up on one square and then on the whole board. Later repeats change nothing.
        let square = if give_up && cell > 0 {
            "all".to_owned()
        } else {
            cell.to_string()
        };
        let mut request = Request::post("/immaculate-grid/infinite/guess/")
            .body(Body::from(format!(
                "csrfmiddlewaretoken={csrf}&day={date}&board={id}&cell={square}&attempts={cell}&{action}"
            )))
            .unwrap();
        *request.headers_mut() = headers.clone();
        let response = guess(State(state.clone()), request).await;
        assert_eq!(response.status(), StatusCode::FOUND, "square {cell}");
        assert_eq!(response.headers()[header::LOCATION], URL);
    }
    let stored = StoredSession::read(&pool, &headers, secret.as_bytes())
        .await
        .unwrap()
        .unwrap();
    let saved = play(&stored).unwrap();
    let totals = scoring::grid(&saved.board, &saved.guesses, true);
    let expected_solved = if give_up { 0 } else { 9 };
    let expected_score = 100 * expected_solved;
    assert_eq!(totals["finished"], true);
    assert_eq!(totals["given_up"], 9 - expected_solved);
    assert_eq!(totals["score"], expected_score);
    for field in ["attempts", "solved"] {
        assert_eq!(totals[field], expected_solved, "{field}");
    }
    assert_eq!(saved.guesses[0].name, "Practice 0");
    assert_eq!(review().await.status(), StatusCode::OK);
    let daily_summary = super::super::rankings(&pool, date, 1, super::super::RankingView::Current)
        .await
        .unwrap();
    assert!(daily_summary.all_time.is_empty());
    for scores in [
        daily_summary.today,
        daily_summary.week,
        daily_summary.career_total,
        daily_summary.career_average,
    ] {
        assert_eq!(scores[0]["score"].as_f64(), Some(50.0));
    }
    assert_eq!(
        rankings(&pool, 1, false).await.unwrap().leaders[0]["score"],
        expected_score
    );
    let mut request = Request::get(URL).body(Body::empty()).unwrap();
    *request.headers_mut() = headers;
    let response = page(State(state), request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let html = std::str::from_utf8(&body).unwrap();
    assert!(html.contains("Copy results and link"));
    // This fixture has no tournament results, so its saved partner clue no
    // longer exists. The finished game still has its score and review link.
    assert!(html.contains("/immaculate-grid/leaderboard/?archived=1#leaders-infinite-personal"));
    assert!(html.contains("Clue no longer available"));
    assert!(rankings(&pool, 1, false).await.unwrap().personal.is_empty());
    let archived = rankings(&pool, 1, true).await.unwrap();
    assert_eq!(archived.personal[0]["score"], expected_score);
    assert_eq!(archived.leaders[0]["score"], expected_score);
    assert!(!html.contains("New personal best!") && !html.contains("You tied"));
    let results: Vec<(String, String)> = sqlx::query_as(
        "SELECT share_key,guesses FROM core_immaculategridinfiniteplay WHERE user_id=1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, format!("{id:032x}"));
    assert_eq!(
        serde_json::from_str::<Value>(&results[0].1).unwrap(),
        json!(saved.guesses)
    );
    let daily_after: String = sqlx::query_scalar(
        "SELECT guesses FROM core_immaculategridplay WHERE board_id=$1 AND user_id=1",
    )
    .bind(daily)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(daily_after, daily_guesses);
}

#[tokio::test]
async fn practice_rankings_limit_completed_games_and_apply_miss_penalties() {
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos) VALUES
            (1,'Viewer','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE),
            (2,'Competitor','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let store = async |id: u128, user_id: i64, guesses: Vec<Value>| {
        sqlx::query("INSERT INTO core_immaculategridinfiniteplay (share_key,user_id,board,guesses,completed_at)
                VALUES ($1,$2,$3,$4,CURRENT_TIMESTAMP)")
                .bind(format!("{id:032x}")).bind(user_id).bind(json!(fixture_board(id)).to_string())
                .bind(json!(guesses).to_string()).execute(&pool).await.unwrap();
    };
    for index in 0..12_i64 {
        let mut guesses: Vec<_> = (0..CELLS).map(|cell| json!({
                "cell":cell,"person":format!("d{cell}"),"name":"Practice answer","score":100-index,
            })).collect();
        if index == 0 {
            guesses.extend((0..3).map(
                |miss| json!({"cell":0,"person":format!("miss{miss}"),"name":"Miss","score":null}),
            ));
        }
        store(index as u128 + 1, 2, guesses).await;
    }
    let incomplete = u128::MAX;
    store(
        incomplete,
        1,
        vec![json!({"cell":0,"person":"d30","name":"Incomplete","score":999})],
    )
    .await;
    let results = rankings(&pool, 1, false).await.unwrap();
    assert!(results.personal.is_empty());
    let rows = results.leaders;
    assert_eq!(rows.len(), 10);
    let scores: Vec<_> = rows
        .iter()
        .map(|row| row["score"].as_i64().unwrap())
        .collect();
    assert_eq!(scores, [891, 885, 882, 873, 864, 855, 846, 837, 828, 819]);
    assert!(
        rows.iter()
            .all(|row| row["id"] == 2 && row["is_viewer"] == false)
    );
    // The same user can improve and tie a record within one game day.
    let finished = |points| {
        (0..CELLS)
            .map(|cell| json!({"cell":cell,"person":format!("d{cell}"),"name":"Answer","score":points}))
            .collect()
    };
    store(101, 1, finished(50)).await;
    store(102, 1, finished(60)).await;
    let mut new_best = json!({"board_id":"102","finished":true,"score":540});
    personal_summary(&pool, 1, &mut new_best).await.unwrap();
    assert_eq!(new_best["personal_best"]["score"], 540);
    assert_eq!(new_best["previous_best"]["score"], 450);
    assert!(new_best["tied_best"].is_null());
    store(103, 1, finished(60)).await;
    let mut tie = json!({"board_id":"103","finished":true,"score":540});
    personal_summary(&pool, 1, &mut tie).await.unwrap();
    assert_eq!(tie["tied_best"], true);
    assert!(tie["previous_best"].is_null());
    let mut reopened = json!({"board_id":"102","finished":true,"score":540});
    personal_summary(&pool, 1, &mut reopened).await.unwrap();
    assert_eq!(reopened["tied_best"], true);
    assert!(reopened["previous_best"].is_null());
    let mut in_progress = json!({"board_id":"104","finished":false,"score":540});
    personal_summary(&pool, 1, &mut in_progress).await.unwrap();
    assert_eq!(in_progress["personal_best"]["score"], 540);
    assert!(in_progress["tied_best"].is_null() && in_progress["previous_best"].is_null());
    sqlx::query("UPDATE core_immaculategridinfiniteplay SET archive_reason='Multiple time clues' WHERE user_id=1 AND score=540")
        .execute(&pool).await.unwrap();
    let mut old = json!({"board_id":"103","finished":true,"score":540});
    personal_summary(&pool, 1, &mut old).await.unwrap();
    assert_eq!(old["personal_best"]["score"], 450);
    assert_eq!(old["archive_reason"], "Multiple time clues");
    assert!(old["tied_best"].is_null() && old["previous_best"].is_null());
    let key = format!("{incomplete:032x}");
    let response = result(
        State(AppState::new(pool, 2026)),
        Path(key.clone()),
        OriginalUri(
            format!("/immaculate-grid/infinite/results/{key}/")
                .parse()
                .unwrap(),
        ),
        HeaderMap::new(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_prepared_board_is_dealt_once_and_only_while_it_is_current() {
    let next = NextBoard::new(true);
    let day: NaiveDate = "2026-11-18".parse().unwrap();
    let results = uuid::Uuid::from_u128(1);
    let put = |since| {
        *next.slot() = Some(Prepared {
            day,
            results,
            since,
            board: fixture_board(7),
        });
    };
    let now = Instant::now();
    put(now);
    assert_eq!(next.take(day, results).unwrap().id, 7);
    assert!(next.take(day, results).is_none());
    put(now);
    assert!(next.take(day.succ_opt().unwrap(), results).is_none());
    put(now);
    assert!(next.take(day, uuid::Uuid::from_u128(2)).is_none());
    if let Some(stale) = now.checked_sub(PREPARED_LIFETIME) {
        put(stale);
        assert!(next.take(day, results).is_none());
    }
}

#[tokio::test]
async fn a_new_board_leaves_the_next_one_ready() {
    let (_fixture, pool) = super::super::tests::archived_grid_database().await;
    let state = AppState::new(pool, 2026);
    let day = NaiveDate::from_ymd_opt(2026, 4, 25).unwrap();
    let first = generate(&state, day).await.unwrap().unwrap();

    // A second player arrives before the next board is ready and waits for it.
    assert!(state.next_board.preparing.try_lock().is_err());
    let second = generate(&state, day).await.unwrap().unwrap();
    assert_ne!(second.id, first.id);

    let done = state.next_board.preparing.lock().await;
    let ready = state.next_board.slot().as_ref().unwrap().board.id;
    drop(done);
    assert_ne!(ready, second.id);
    assert_eq!(generate(&state, day).await.unwrap().unwrap().id, ready);

    // Nothing extra is built while a player is still building their own.
    drop(state.next_board.preparing.lock().await);
    state.next_board.slot().take();
    let building = Building::start(&state.next_board.building);
    generate(&state, day).await.unwrap().unwrap();
    assert!(state.next_board.preparing.try_lock().is_ok());
    assert!(state.next_board.slot().is_none());
    drop(building);
}

#[tokio::test]
async fn completed_games_survive_sessions_and_share_only_public_results() {
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos,grid_incognito_key) VALUES
            (1,'Private player','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE,'hidden')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut play = Play {
        board: fixture_board(u128::MAX),
        guesses: Vec::new(),
    };
    let mut conn = pool.acquire().await.unwrap();
    save(&mut conn, &play, 1).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM core_immaculategridinfiniteplay")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    assert_eq!(count, 0);
    play.guesses = (0..9)
        .map(|cell| Guess {
            cell,
            person: format!("d{cell}"),
            debater_id: None,
            name: format!("Answer {cell}"),
            score: Some(70),
        })
        .collect();
    play.guesses.push(Guess {
        cell: 0,
        person: "miss".into(),
        debater_id: None,
        name: "Private incorrect guess".into(),
        score: None,
    });
    save(&mut conn, &play, 1).await.unwrap();
    save(&mut conn, &play, 1).await.unwrap();
    drop(conn);
    let leaders = rankings(&pool, 1, false).await.unwrap().leaders;
    assert_eq!(leaders.len(), 1);
    assert_eq!(leaders[0]["score"], 625);
    assert_eq!(leaders[0]["name"], "Incognito");
    let response = result(
        State(AppState::new(pool, 2026)),
        Path(format!("{:032x}", u128::MAX)),
        OriginalUri("/immaculate-grid/infinite/results/test/".parse().unwrap()),
        HeaderMap::new(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let html = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(html.contains("625 total points"));
    assert!(html.contains("Incognito"));
    assert!(!html.contains("Private player"));
    assert!(!html.contains("Private incorrect guess"));
    assert!(!html.contains("data-review-cell"));
}

#[tokio::test]
async fn stored_scores_match_the_rules_and_every_tie_for_tenth_is_ranked_by_name() {
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    // The last player saved has the first name.
    for id in 1..=14_i64 {
        sqlx::query(
            "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
                is_active,is_staff,is_superuser,can_view_private_videos) VALUES
                ($1,$2,'','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
        )
        .bind(id)
        .bind(format!("player {}", (b'z' - id as u8) as char))
        .execute(&pool)
        .await
        .unwrap();
    }
    let store = async |id: u128, user: i64, guesses: &[Guess]| {
        sqlx::query("INSERT INTO core_immaculategridinfiniteplay (share_key,user_id,board,guesses,completed_at)
                VALUES ($1,$2,'{}',$3,CURRENT_TIMESTAMP)")
            .bind(format!("{id:032x}")).bind(user).bind(serde_json::to_string(guesses).unwrap())
            .execute(&pool).await.unwrap();
    };
    let guess = |cell, score| Guess {
        cell,
        person: String::new(),
        debater_id: None,
        name: String::new(),
        score,
    };
    let game = |points| {
        (0..CELLS)
            .map(|cell| guess(cell, Some(points)))
            .collect::<Vec<_>>()
    };
    for user in 1..=14 {
        store(user as u128, user, &game(if user < 9 { 60 } else { 50 })).await;
    }
    let leaders = rankings(&pool, 1, false).await.unwrap().leaders;
    let ids: Vec<_> = leaders
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [8, 7, 6, 5, 4, 3, 2, 1, 14, 13]);

    // Misses, revealed squares, repeated squares, extra squares and games with no guesses.
    let mut random = 7_u64;
    let mut next = |limit: u64| {
        random = random.wrapping_mul(6_364_136_223_846_793_005) + 1;
        (random >> 33) % limit
    };
    for id in 100..400_u128 {
        let mut guesses = if next(2) == 0 { game(9) } else { Vec::new() };
        for _ in 0..next(12) {
            let score = match next(4) {
                0 => None,
                1 => Some(0),
                _ => Some(next(100) as i64),
            };
            guesses.push(guess(next(10) as usize, score));
        }
        store(id, 1, &guesses).await;
        let row = sqlx::query(
            "SELECT score, CAST(finished AS BIGINT) AS finished
             FROM core_immaculategridinfiniteplay WHERE share_key=$1",
        )
        .bind(format!("{id:032x}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        let expected = scoring::breakdown(&guesses);
        assert_eq!(
            row.get::<Option<i64>, _>("score"),
            (!guesses.is_empty()).then_some(expected.score),
            "{guesses:?}"
        );
        assert_eq!(row.get::<i64, _>("finished") == 1, expected.finished);
    }
}
