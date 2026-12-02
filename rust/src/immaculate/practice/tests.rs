use super::*;
use axum::{body::Body, http::header};
use sqlx::any::{AnyPoolOptions, install_default_drivers};

fn fixture_board(id: u128) -> Board {
    let clues = |axis: &str| {
        (0..3)
            .map(|i| super::super::scoring::Clue {
                key: format!("{axis}-{i}"),
                label: format!("{axis} clue {i}"),
                subject: None,
            })
            .collect()
    };
    Board {
        id,
        date: "2026-11-18".parse().unwrap(),
        rows: clues("row"),
        columns: clues("column"),
        answers: vec![Default::default(); 9],
        aliases: Default::default(),
        clue_memberships: Default::default(),
    }
}

#[tokio::test]
async fn completing_practice_by_giving_up_keeps_daily_progress_and_saves_one_result() {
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
        board.answers[cell].insert(identity, 50);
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
    let session_key = session::create(
        &pool,
        &HeaderMap::new(),
        secret.as_bytes(),
        1,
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
    for cell in 0..CELLS {
        let mut request = Request::post("/immaculate-grid/infinite/guess/")
                .body(Body::from(format!("csrfmiddlewaretoken={csrf}&day={date}&board={id}&cell={cell}&attempts={cell}&give_up=1")))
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
    assert_eq!(totals["finished"], true);
    assert_eq!(totals["given_up"], 9);
    for field in ["score", "attempts", "solved"] {
        assert_eq!(totals[field], 0, "{field}");
    }
    assert_eq!(saved.guesses[0].name, "Practice 0");
    let mut request = Request::get(URL).body(Body::empty()).unwrap();
    *request.headers_mut() = headers;
    let response = page(State(state), request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert!(
        String::from_utf8(body.to_vec())
            .unwrap()
            .contains("Copy results and link")
    );
    let results: Vec<String> =
        sqlx::query_scalar("SELECT share_key FROM core_immaculategridinfiniteplay WHERE user_id=1")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(results, [format!("{id:032x}")]);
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
    let rows = rankings(&pool, 1).await.unwrap();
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
async fn completed_games_survive_sessions_and_share_only_public_results() {
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    for sql in [
        "CREATE TABLE core_user (id BIGINT, username TEXT, first_name TEXT, last_name TEXT, grid_incognito_key TEXT)",
        "INSERT INTO core_user VALUES (1, 'Private player', '', '', 'hidden')",
        "CREATE TABLE core_immaculategridinfiniteplay (id INTEGER PRIMARY KEY, share_key TEXT UNIQUE, user_id BIGINT, board TEXT, guesses TEXT, completed_at TEXT)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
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
    let leaders = rankings(&pool, 1).await.unwrap();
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
