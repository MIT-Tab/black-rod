use std::collections::HashMap;

use flate2::read::GzDecoder;

use super::*;
use scoring::Clue;

#[test]
fn grid_resets_at_midnight_standard_time_even_in_summer() {
    let before = "2026-07-09T04:59:00Z".parse::<DateTime<Utc>>().unwrap();
    let after = "2026-07-09T05:00:00Z".parse::<DateTime<Utc>>().unwrap();
    assert_eq!(
        game_day_at(before),
        NaiveDate::from_ymd_opt(2026, 7, 8).unwrap()
    );
    assert_eq!(
        game_day_at(after),
        NaiveDate::from_ymd_opt(2026, 7, 9).unwrap()
    );
}

#[tokio::test]
async fn past_player_boards_require_login_and_hide_guess_history_from_other_players() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos) VALUES
            (1,'owner','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE),
            (2,'observer','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let state = AppState::new(pool.clone(), 2026).with_session_secret("grid-fixture".into());
    let today = "2026-11-18".parse().unwrap();
    let dates = ["2026-11-15", "2026-11-16", "2026-11-17", "2026-11-19"];
    let clues = |axis: &str| {
        (0..3)
            .map(|index| Clue {
                key: format!("{axis}-{index}"),
                label: format!("{axis} clue {index}"),
                subject: None,
            })
            .collect()
    };
    for date in dates {
        let mut connection = pool.acquire().await.unwrap();
        let board = save_daily_board(
            &mut connection,
            Board {
                id: 0,
                date: date.parse().unwrap(),
                rows: clues("Row"),
                columns: clues("Column"),
                answers: vec![HashMap::from([("d1".into(), 60)]); CELLS],
                aliases: HashMap::new(),
                explanations: Vec::new(),
                clue_memberships: HashMap::new(),
            },
        )
        .await
        .unwrap();
        drop(connection);
        assert!(
            write_guess(
                &pool,
                board.id,
                1,
                None,
                vec![
                    Guess {
                        cell: 0,
                        person: "d1".into(),
                        debater_id: None,
                        name: format!("Correct answer for {date}"),
                        score: Some(60),
                    },
                    Guess {
                        cell: 1,
                        person: "d2".into(),
                        debater_id: None,
                        name: "Missed guess".into(),
                        score: None,
                    },
                ],
            )
            .await
            .unwrap()
        );
    }

    let signed_in = async |id| {
        let key = session::create(
            &pool,
            &HeaderMap::new(),
            state.secret.as_deref().unwrap(),
            id,
            "fixture",
            false,
            "django.contrib.auth.backends.ModelBackend",
        )
        .await
        .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, format!("sessionid={key}").parse().unwrap());
        headers
    };
    let board_for = async |date: &str, headers: &HeaderMap| {
        let uri = format!("/immaculate-grid/leaderboard/1/?day={date}")
            .parse::<Uri>()
            .unwrap();
        player_board_on(&state, "1", &uri, headers, today).await
    };
    let anonymous = board_for(dates[2], &HeaderMap::new()).await;
    assert_eq!(anonymous.status(), StatusCode::FOUND);
    assert_eq!(
        anonymous.headers()[header::LOCATION],
        "/auth/login?next=/immaculate-grid/leaderboard/1/%3Fday%3D2026-11-17"
    );
    let observer = signed_in(2).await;
    for date in &dates[1..3] {
        let response = board_for(date, &observer).await;
        assert_eq!(response.status(), StatusCode::OK, "{date}");
        assert_eq!(response.headers()[header::VARY], "Cookie");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = std::str::from_utf8(&bytes).unwrap();
        assert!(body.contains(&format!("Correct answer for {date}")));
        assert!(body.contains("Best square 60 · Worst square 60"));
        assert!(!body.contains("Missed guess"));
        assert!(!body.contains("Guess history"));
    }
    for date in [dates[0], dates[3], "2026-02-30"] {
        assert_eq!(
            board_for(date, &observer).await.status(),
            StatusCode::NOT_FOUND,
            "{date}"
        );
    }
    let owner = signed_in(1).await;
    let own = board_for(dates[2], &owner).await;
    assert_eq!(own.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(own.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = std::str::from_utf8(&bytes).unwrap();
    assert!(body.contains("Missed guess"));
    assert!(body.contains("Guess history"));
}

pub(super) async fn archived_grid_database() -> (tempfile::NamedTempFile, AnyPool) {
    let fixture = tempfile::NamedTempFile::new().unwrap();
    std::io::copy(
        &mut GzDecoder::new(
            &include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/standings.sqlite3.gz"
            ))[..],
        ),
        &mut fixture.as_file(),
    )
    .unwrap();
    sqlx::any::install_default_drivers();
    let database = format!("sqlite://{}?mode=rw", fixture.path().display());
    let pool = crate::migrations::connect_for_migration(&database)
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    (fixture, pool)
}

#[tokio::test]
async fn hiding_a_linked_partner_generates_a_new_daily_board() {
    let (_fixture, pool) = archived_grid_database().await;
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
         is_active,is_staff,is_superuser,can_view_private_videos)
         VALUES ('grid-replacement-owner','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let group: i64 = sqlx::query_scalar(
        "INSERT INTO core_debateraliasgroup (label) VALUES ('Original Grid Partner')
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let insert_partner = async |first: &str| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_debater (first_name,last_name,status,alias_group_id,
             dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
             VALUES ($1,'Grid Partner',1,$2,FALSE,FALSE,'[]',FALSE,'',FALSE)
             RETURNING CAST(id AS BIGINT)",
        )
        .bind(first)
        .bind(group)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    insert_partner("Original").await;
    let linked_partner = insert_partner("Linked").await;
    let day = NaiveDate::from_ymd_opt(2026, 4, 25).unwrap();
    let clues = |axis: &str| {
        (0..3)
            .map(|index| Clue {
                key: format!("{axis}-{index}"),
                label: format!("{axis} clue {index}"),
                subject: None,
            })
            .collect::<Vec<_>>()
    };
    let mut rows = clues("row");
    let private_label = "Partnered with Original Grid Partner";
    rows[0] = Clue {
        key: format!("partner:a{group}"),
        label: private_label.into(),
        subject: Some(format!("a{group}")),
    };
    let previous = {
        let mut tx = pool.begin().await.unwrap();
        let previous = save_daily_board(
            &mut tx,
            Board {
                id: 0,
                date: day,
                rows,
                columns: clues("column"),
                answers: vec![HashMap::new(); CELLS],
                aliases: HashMap::new(),
                explanations: Vec::new(),
                clue_memberships: HashMap::new(),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        previous
    };
    let moves: Vec<_> = (0..CELLS)
        .map(|cell| Guess {
            cell,
            person: format!("d{}", 42 + cell),
            debater_id: None,
            name: format!("Previous answer {}", cell + 1),
            score: Some(60),
        })
        .collect();
    assert!(
        write_guess(&pool, previous.id, owner, None, moves)
            .await
            .unwrap()
    );
    let state = AppState::new(pool.clone(), 2026).with_session_secret("grid-fixture".into());
    let open = daily_data(&state, day, owner).await.unwrap().unwrap();
    assert_eq!(open["board_id"], previous.id.to_string());
    assert_eq!(open["rows"][0]["label"], private_label);
    assert_eq!(open["solved"], 9);

    sqlx::query("INSERT INTO core_immaculategridhiddendebater (debater_id) VALUES ($1)")
        .bind(linked_partner)
        .execute(&pool)
        .await
        .unwrap();
    let page = daily_data(&state, day, owner)
        .await
        .unwrap()
        .expect("the archived results can generate a replacement board on this date");
    let replacement = current_board(&state, day).await.unwrap().unwrap();
    assert_ne!(previous.id, replacement.id);
    assert_eq!(page["board_id"], replacement.id.to_string());
    assert_eq!(page["moves"], 0);
    assert!(!page.to_string().contains("Original Grid Partner"));
    assert!(replacement.answers.iter().all(|cell| !cell.is_empty()));
    assert_eq!(daily_data(&state, day, owner).await.unwrap().unwrap(), page);
    let (published, retired): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE replaced_at IS NULL),
                COUNT(*) FILTER (WHERE replaced_at IS NOT NULL)
         FROM core_immaculategridboard WHERE CAST(date AS TEXT)=$1",
    )
    .bind(day.to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((published, retired), (1, 1));
    let retained = guesses(&pool, previous.id, owner).await.unwrap();
    assert_eq!(
        scoring::grid(&previous, &retained, false)["rows"],
        open["rows"]
    );

    let key = session::create(
        &pool,
        &HeaderMap::new(),
        state.secret.as_deref().unwrap(),
        owner,
        "fixture",
        false,
        "django.contrib.auth.backends.ModelBackend",
    )
    .await
    .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, format!("sessionid={key}").parse().unwrap());
    for (id, status) in [
        (previous.id, StatusCode::NOT_FOUND),
        (replacement.id, StatusCode::FORBIDDEN),
    ] {
        let path = format!("/immaculate-grid/answers/?day={day}&board={id}&cell=0");
        let uri = path.parse().unwrap();
        let response = answers(State(state.clone()), OriginalUri(uri), headers.clone()).await;
        assert_eq!(response.status(), status, "{path}");
    }

    let chosen = answer_profiles(&pool, &replacement, 0)
        .await
        .unwrap()
        .into_iter()
        .min_by_key(|profile| profile.score)
        .unwrap();
    let selected = Guess {
        cell: 0,
        person: chosen.person,
        debater_id: Some(chosen.id),
        name: chosen.name,
        score: Some(chosen.score),
    };
    let completed: Vec<_> = std::iter::once(selected.clone())
        .chain((1..CELLS).map(|cell| Guess {
            cell,
            person: String::new(),
            debater_id: None,
            name: String::new(),
            score: Some(0),
        }))
        .collect();
    assert!(
        write_guess(&pool, replacement.id, owner, None, completed)
            .await
            .unwrap()
    );
    let review = async || {
        let uri = format!(
            "/immaculate-grid/answers/?day={day}&board={}&cell=0",
            replacement.id
        )
        .parse()
        .unwrap();
        let response = answers(State(state.clone()), OriginalUri(uri), headers.clone()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice::<Value>(&body).unwrap()
    };
    let published = review().await;
    let answer = &published["answers"][0];
    assert_eq!(answer["name"], selected.name);
    assert_eq!(answer["selected"], true);
    assert_eq!(answer["score"], chosen.score);
    assert_eq!(published["answers"][1]["selected"], false);
    assert!(published["answers"][1]["score"].as_i64().unwrap() > chosen.score);
    let details: generate::ScoreExplanation =
        serde_json::from_value(answer["explanation"].clone()).unwrap();
    assert_eq!(answer["score"], details.score());
    assert!(answer["recalculated_score"].is_null());

    sqlx::query("UPDATE core_immaculategridboard SET score_explanations='[]' WHERE id=$1")
        .bind(replacement.id as i64)
        .execute(&pool)
        .await
        .unwrap();
    let legacy = review().await;
    let estimate = &legacy["answers"][0];
    assert_eq!(estimate["score"], answer["score"]);
    assert!(estimate["recalculated_score"].is_i64());
    assert!(estimate["explanation"]["career"]["attendance"]["tournaments"].is_u64());
    assert!(estimate["explanation"]["career"]["attendance"]["weighted"].is_null());
    assert!(estimate["explanation"]["career"]["legacy_award_discount"].is_null());
    assert!(!estimate["explanation"].is_null());
}

#[tokio::test]
async fn replacement_daily_board_preserves_prior_guesses_and_rejects_stale_writes() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos) VALUES
            (1,'player','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE),
            (2,'second-player','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let day = "2026-10-09".parse().unwrap();
    let draft = |prefix: &str| Board {
        id: 0,
        date: day,
        rows: (0..3)
            .map(|index| Clue {
                key: format!("row-{index}"),
                label: format!("{prefix} row {index}"),
                subject: None,
            })
            .collect(),
        columns: (0..3)
            .map(|index| Clue {
                key: format!("column-{index}"),
                label: format!("{prefix} column {index}"),
                subject: None,
            })
            .collect(),
        answers: vec![HashMap::from([("d42".into(), 60)]); CELLS],
        aliases: HashMap::from([(42, "d42".into())]),
        explanations: Vec::new(),
        clue_memberships: HashMap::new(),
    };
    let mut tx = pool.begin().await.unwrap();
    let previous = save_daily_board(&mut tx, draft("Original")).await.unwrap();
    tx.commit().await.unwrap();
    let guess = |cell| Guess {
        cell,
        person: "d42".into(),
        debater_id: Some(42),
        name: "Fixture Answer".into(),
        score: Some(60),
    };
    assert!(
        write_guess(&pool, previous.id, 1, None, vec![guess(0)])
            .await
            .unwrap()
    );
    let original = sqlx::query_scalar::<_, String>(PLAY)
        .bind(previous.id as i64)
        .bind(1_i64)
        .fetch_one(&pool)
        .await
        .unwrap();

    let mut tx = pool.begin().await.unwrap();
    let replacement = save_daily_board(&mut tx, draft("Replacement"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_ne!(previous.id, replacement.id);
    let state = AppState::new(pool.clone(), 2026);
    let active = current_board(&state, day).await.unwrap().unwrap();
    assert_eq!(active.id, replacement.id);
    assert_eq!(active.rows[0].label, "Replacement row 0");
    assert!(guesses(&pool, replacement.id, 1).await.unwrap().is_empty());
    assert!(
        !write_guess(
            &pool,
            previous.id,
            1,
            Some(original.clone()),
            vec![guess(0), guess(1)]
        )
        .await
        .unwrap()
    );
    assert!(
        !write_guess(&pool, previous.id, 2, None, vec![guess(0)])
            .await
            .unwrap()
    );
    assert!(
        write_guess(&pool, replacement.id, 2, None, vec![guess(0)])
            .await
            .unwrap()
    );
    let saved = sqlx::query_scalar::<_, String>(PLAY)
        .bind(previous.id as i64)
        .bind(1_i64)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(saved, original);
}

#[tokio::test]
async fn giving_up_uses_a_frozen_lowest_score_without_adding_a_guess_or_penalty() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    for sql in [
        "CREATE TABLE core_school (id BIGINT, name TEXT)",
        "CREATE TABLE core_debater (id BIGINT, alias_group_id BIGINT, school_id BIGINT, first_name TEXT, last_name TEXT, temporary BOOLEAN, synthetic BOOLEAN, recovered BOOLEAN)",
        "INSERT INTO core_debater VALUES (1, NULL, NULL, 'Rare', 'Answer', FALSE, FALSE, FALSE), (2, NULL, NULL, 'Common', 'Answer', FALSE, FALSE, FALSE), (3, NULL, NULL, 'Unavailable', 'Answer', TRUE, FALSE, FALSE)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let board = Board {
        id: 1,
        date: game_day(),
        rows: Vec::new(),
        columns: Vec::new(),
        answers: vec![
            [("d1".into(), 60), ("d2".into(), 20), ("d3".into(), 1)]
                .into_iter()
                .collect(),
        ],
        aliases: [(1, "d1".into()), (2, "d2".into()), (3, "d3".into())]
            .into_iter()
            .collect(),
        explanations: Vec::new(),
        clue_memberships: Default::default(),
    };
    let item = pick_guess(&pool, &board, &[], None, 0, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(item.name, "Common Answer");
    assert_eq!(item.score, Some(0));
    let guesses = [item];
    assert_eq!(breakdown(&guesses).attempts, 0);
    assert_eq!(breakdown(&guesses).score, 0);
    assert!(solved(&guesses).contains_key(&0));
    assert!(
        pick_guess(&pool, &board, &guesses, None, 0, 1)
            .await
            .unwrap()
            .is_err()
    );

    // Giving up on the whole board repeats a person only when nobody else is left.
    let board = Board {
        answers: vec![board.answers[0].clone(); CELLS],
        ..board
    };
    let [mut used] = guesses;
    (used.cell, used.score) = (1, Some(20));
    let mut guesses = vec![used];
    let stale = add_guesses(&pool, &board, &mut guesses, None, None, 0).await;
    assert!(stale.unwrap().is_some());
    assert_eq!(guesses.len(), 1);
    let issue = add_guesses(&pool, &board, &mut guesses, None, None, 1).await;
    assert_eq!(issue.unwrap(), None);
    let names: Vec<_> = solved(&guesses)
        .into_values()
        .map(|guess| guess.name.as_str())
        .collect();
    assert_eq!(names[..2], ["Rare Answer", "Common Answer"]);
    assert_eq!(names[2..], ["Common Answer"; CELLS - 2]);
    assert_eq!(breakdown(&guesses).score, 20);
}

#[tokio::test]
async fn saved_daily_preview_defers_answer_maps_until_a_square_has_a_score() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos)
            VALUES (1,'Viewer','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let day: NaiveDate = "2026-11-18".parse().unwrap();
    let clues = |axis: &str| {
        (0..3).map(|index| json!({"key":format!("{axis}-{index}"),"label":format!("{axis} clue {index}")})).collect::<Vec<_>>()
    };
    let answers = json!(vec![json!({"d1":24,"d2":10}); CELLS]).to_string();
    let aliases = json!({"1":"d1","2":"d2"}).to_string();
    let memberships = json!({"Row-0":["d1","d2"],"Column-0":["d1"]}).to_string();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
            VALUES ($1,$2,$3,$4,$5,$6) RETURNING CAST(id AS BIGINT)",
    )
    .bind(day.to_string())
    .bind(json!(clues("Row")).to_string())
    .bind(json!(clues("Column")).to_string())
    .bind(&answers)
    .bind(&aliases)
    .bind(&memberships)
    .fetch_one(&pool)
    .await
    .unwrap();

    let state = AppState::new(pool.clone(), 2026);
    for _ in 0..2 {
        let (preview, guesses, _) = stored_daily_view(&pool, day, 1).await.unwrap().unwrap();
        assert_eq!(preview.id, id as u128);
        assert_eq!(preview.rows[0].label, "Row clue 0");
        assert!(preview.answers.iter().all(HashMap::is_empty));
        assert!(preview.aliases.is_empty());
        assert!(preview.clue_memberships.is_empty());
        assert!(guesses.is_empty());
        let page = daily_data(&state, day, 1).await.unwrap().unwrap();
        assert_eq!(page["board_id"], id.to_string());
        assert_eq!(page["solved"], 0);
    }
    let misses = json!([{"cell":0,"person":"d3","name":"Wrong answer","score":null}]);
    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,1,$2)")
        .bind(id)
        .bind(misses.to_string())
        .execute(&pool)
        .await
        .unwrap();
    let (preview, guesses, _) = stored_daily_view(&pool, day, 1).await.unwrap().unwrap();
    assert!(preview.answers.iter().all(HashMap::is_empty));
    assert_eq!(guesses.len(), 1);
    let correct = json!([misses[0],{"cell":0,"person":"d1","name":"Correct answer","score":24}]);
    sqlx::query("UPDATE core_immaculategridplay SET guesses=$1 WHERE board_id=$2 AND user_id=1")
        .bind(correct.to_string())
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let page = daily_data(&state, day, 1).await.unwrap().unwrap();
    assert_eq!(page["solved"], 1);
    assert_eq!(page["rows"][0]["cells"][0]["answer"]["tier"]["key"], "rare");
    let stored: (String, String, String) = sqlx::query_as(
        "SELECT answers,aliases,clue_memberships FROM core_immaculategridboard WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, (answers, aliases, memberships));
    let generation_writes: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM core_sitesetting WHERE key='immaculate_grid_generation'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(generation_writes, 0);
}

#[tokio::test]
async fn daily_preview_and_leaderboards_rank_only_the_eligible_games() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    for (id, name) in [
        (1_i64, "Viewer"),
        (2, "Leader A"),
        (3, "Leader B"),
        (4, "Leader C"),
        (5, "Leader D"),
    ] {
        sqlx::query(
            "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
                is_active,is_staff,is_superuser,can_view_private_videos)
                VALUES ($1,$2,'','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
        )
        .bind(id)
        .bind(name)
        .execute(&pool)
        .await
        .unwrap();
    }
    let day: NaiveDate = "2026-11-18".parse().unwrap();
    let daily_board = async |offset: i64, replaced: bool| {
        let date = day - chrono::Duration::days(offset);
        let clues: Vec<_> = (0..3)
            .map(|index| json!({"key":format!("clue-{index}"),"label":"Fixture Clue"}))
            .collect();
        sqlx::query_scalar::<_, i64>("INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships,replaced_at)
                VALUES ($1,$2,$2,$3,'{}','{}',$4) RETURNING CAST(id AS BIGINT)")
                .bind(date.to_string()).bind(json!(clues).to_string()).bind(json!(vec![json!({});9]).to_string())
                .bind(replaced.then_some("2026-11-18 12:00:00")).fetch_one(&pool).await.unwrap()
    };
    let play = async |board: i64, user: i64, scores: Vec<Option<i64>>| {
        let guesses: Vec<_> = scores.into_iter().enumerate().map(|(index,score)| json!({
                "cell":index % 9,"person":format!("d{index}"),"name":"Fixture Answer","score":score
            })).collect();
        sqlx::query(
            "INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)",
        )
        .bind(board)
        .bind(user)
        .bind(json!(guesses).to_string())
        .execute(&pool)
        .await
        .unwrap();
    };
    let today = daily_board(0, false).await;
    let monday = daily_board(2, false).await;
    let tuesday = daily_board(1, false).await;
    let prior_week = daily_board(3, false).await;
    let archived_today = daily_board(0, true).await;
    let tomorrow = daily_board(-1, false).await;
    for user in 2_i64..=5 {
        play(today, user, vec![Some(48 + user)]).await;
    }
    play(tuesday, 5, vec![None]).await;
    play(monday, 1, vec![Some(70)]).await;
    play(prior_week, 1, vec![Some(500)]).await;
    play(archived_today, 1, vec![Some(500); 9]).await;
    play(tomorrow, 1, vec![Some(500); 9]).await;
    // Two equal personal bests outside the top ten. Today's unfinished 50 is higher.
    play(prior_week, 2, vec![Some(5); 9]).await;
    play(daily_board(35, false).await, 2, vec![Some(5); 9]).await;
    sqlx::query("UPDATE core_user SET grid_incognito_key='hidden' WHERE id=2")
        .execute(&pool)
        .await
        .unwrap();
    let mut viewer_scores = vec![Some(13), Some(7)];
    viewer_scores.resize(10, None);
    play(today, 1, viewer_scores).await;
    for index in 0..11 {
        let board = daily_board(index + 14, false).await;
        let mut scores = vec![Some(100 - index); 9];
        if index == 0 {
            scores.push(None);
        }
        play(board, 1, scores).await;
    }

    let state = AppState::new(pool.clone(), 2026);
    let daily = daily_data(&state, day, 1).await.unwrap().unwrap();
    let scores = |rows: &[Value]| {
        rows.iter()
            .map(|row| row["score"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        scores(daily["today_leaders"].as_array().unwrap()),
        [53, 52, 51]
    );
    assert_eq!(daily["week_leaders"][0]["score"], 52);
    assert_eq!(
        daily["personal_best"],
        json!({"score":895,"day":"2026-11-04"})
    );
    assert!(daily["previous_best"].is_null());
    let ranks = rankings(&pool, day, 1, RankingView::Current).await.unwrap();
    assert_eq!(ranks.days, ["2026-11-16", "2026-11-17", "2026-11-18"]);
    assert_eq!(scores(&ranks.today), [53, 52, 51, 50, -20]);
    let viewer = ranks.today.last().unwrap();
    assert_eq!(viewer["rank"], 5);
    assert_eq!(viewer["is_viewer"], true);
    assert_eq!(viewer["attempts"], 10);
    assert_eq!(viewer["penalty"], 40);
    assert_eq!(viewer["best"], 13);
    assert_eq!(viewer["worst"], 7);
    assert_eq!(scores(&ranks.week[..2]), [52, 51]);
    let leader = &ranks.week[0]["daily_scores"];
    assert_eq!(leader[0], json!(["2026-11-16", null]));
    assert_eq!(leader[1], json!(["2026-11-17", null]));
    assert_eq!(leader[2][0], "2026-11-18");
    assert_eq!(leader[2][1]["score"], 52);
    let player = ranks.week.iter().find(|row| row["id"] == 5).unwrap();
    assert_eq!(player["score"], 48);
    assert_eq!(player["daily_scores"][1][1]["score"], -5);
    let expected: Vec<_> = std::iter::once(895)
        .chain((1..10).map(|day| 900 - 9 * day))
        .collect();
    assert_eq!(scores(&ranks.all_time), expected);
    assert_eq!(scores(&ranks.personal), expected);
    assert_eq!(
        ranks.personal[0]["squares"],
        json!([100, 100, 100, 100, 100, 100, 100, 100, 100])
    );
    assert_eq!(ranks.personal[0]["penalty"], 5);
    assert_eq!(ranks.personal[9]["rank"], 10);
    assert!(ranks.all_time.iter().all(|row| row["is_viewer"] == true));
    let outside = daily_data(&state, day, 2).await.unwrap().unwrap();
    assert_eq!(
        outside["personal_best"],
        json!({"score":45,"day":"2026-10-14"})
    );
    let full = rankings(&pool, day, 2, RankingView::Current).await.unwrap();
    assert_eq!(scores(&full.personal), [45, 45]);
    assert_eq!(full.personal[0]["day"], outside["personal_best"]["day"]);
    assert_eq!(full.personal[1]["day"], "2026-11-15");
    assert!(full.personal.iter().all(|row| row["rank"] == 1));
    assert!(full.all_time.iter().all(|row| row["is_viewer"] == false));
    assert!(daily_data(&state, day, 3).await.unwrap().unwrap()["personal_best"].is_null());

    // Move the previous best, Monday’s points and Tuesday's miss. Include a
    // future and a replaced board to verify neither scoreboard revives them.
    sqlx::query(
        "UPDATE core_immaculategridboard SET archive_reason='Multiple time clues'
                 WHERE date='2026-11-04' OR id IN ($1,$2,$3,$4)",
    )
    .bind(monday)
    .bind(tuesday)
    .bind(archived_today)
    .bind(tomorrow)
    .execute(&pool)
    .await
    .unwrap();
    let main = rankings(&pool, day, 1, RankingView::Current).await.unwrap();
    let old = rankings(&pool, day, 1, RankingView::Archived)
        .await
        .unwrap();
    let remaining: Vec<_> = (1..=10).map(|i| 900 - 9 * i).collect();
    assert_eq!(scores(&main.all_time), remaining);
    assert_eq!(scores(&main.personal), remaining);
    assert_eq!(scores(&old.personal), [895]);
    assert_eq!(scores(&old.all_time), [895]);
    assert_eq!(old.personal[0]["archive_reason"], "Multiple time clues");
    assert!(old.today.is_empty());
    assert_eq!(scores(&old.week), [70, -5]);
    assert_eq!(scores(&main.week), [53, 52, 51, 50, -20]);
    assert_eq!(old.career_total[0]["games"], 2);
    assert_eq!(old.career_total[0]["score"], 965);
    assert_eq!(old.career_average[0]["score"], 482.5);
    assert_eq!(main.career_total[0]["games"], 12);
    assert_eq!(
        main.career_total[0]["score"],
        remaining.iter().sum::<i64>() + 500 - 20
    );
    let preview = daily_data(&state, day, 1).await.unwrap().unwrap();
    assert_eq!(preview["personal_best"]["score"], 891);
    assert_eq!(preview["week_leaders"][0]["score"], 53);
}

#[tokio::test]
async fn career_scores_span_daily_history_and_exclude_incognito_and_replacements() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    for sql in [
        "CREATE TABLE core_user (id BIGINT, username TEXT, first_name TEXT, last_name TEXT, grid_incognito_key TEXT)",
        "INSERT INTO core_user VALUES (1, 'One', '', '', NULL), (2, 'Two', '', '', NULL), (3, 'Hidden', '', '', 'secret')",
        "CREATE TABLE core_immaculategridboard (id BIGINT, date TEXT, replaced_at TEXT, archive_reason TEXT)",
        "INSERT INTO core_immaculategridboard (id,date,replaced_at) VALUES (1, '2026-10-01', NULL), (2, '2026-11-18', NULL), (3, '2026-11-19', NULL), (4, '2026-11-17', 'replaced')",
        "CREATE TABLE core_immaculategridplay (board_id BIGINT, user_id BIGINT, guesses TEXT, score BIGINT, finished BOOLEAN)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    for (board, user, score) in [
        (1, 1, 70),
        (2, 1, 81),
        (2, 2, 80),
        (2, 3, 900),
        (3, 2, 900),
        (4, 2, 900),
    ] {
        let guesses = json!([{"cell":0,"person":"d1","name":"Answer","score":score}]).to_string();
        sqlx::query("INSERT INTO core_immaculategridplay VALUES ($1,$2,$3,$4,FALSE)")
            .bind(board)
            .bind(user)
            .bind(guesses)
            .bind(score)
            .execute(&pool)
            .await
            .unwrap();
    }
    let scores = rankings(
        &pool,
        "2026-11-18".parse().unwrap(),
        1,
        RankingView::Current,
    )
    .await
    .unwrap();
    assert_eq!(scores.career_total.len(), 2);
    assert_eq!(scores.career_total[0]["score"], 151);
    assert_eq!(scores.career_total[0]["games"], 2);
    assert_eq!(scores.career_average[0]["id"], 2);
    assert_eq!(scores.career_average[1]["score"], 75.5);
    let response = render(
        &AppState::new(pool, 2026),
        &session::User::default(),
        &"/immaculate-grid/leaderboard/".parse().unwrap(),
        "immaculate_grid/leaderboard.html",
        json!({"career_total_leaders":scores.career_total, "career_average_leaders":scores.career_average,
                "today_leaders": [], "week_leaders": [], "week_days": [], "infinite_leaders": [], "all_time_leaders": []}),
        StatusCode::OK,
    );
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let html = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(html.contains("75.50"));
}

#[test]
fn leaderboard_ties_follow_unicode_case_folding() {
    let mut rows = [
        json!({"name":"Gross","id":2,"score":50}),
        json!({"name":"Groß","id":1,"score":50}),
    ];
    rank(&mut rows, 2);
    assert_eq!(rows[0]["id"], 1);
    assert_eq!(rows[1]["id"], 2);
    assert_eq!(rows[0]["rank"], rows[1]["rank"]);
}

#[tokio::test]
async fn upgrading_saved_layouts_keeps_scores_and_rechecks_the_same_grid_as_results_change() {
    let (_fixture, pool) = archived_grid_database().await;
    let state = AppState::new(pool.clone(), 2026);
    let day = "2026-04-25".parse().unwrap();
    let mut daily = generate_daily(&state, day).await.unwrap().unwrap();
    assert!(daily.archive_entry().unwrap().reason.is_none());
    let keys = daily.archive_entry().unwrap().clues.unwrap();
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
          is_active,is_staff,is_superuser,can_view_private_videos)
         VALUES ('archive-owner','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let guesses: Vec<_> = (0..9)
        .map(|i| json!({"cell":i,"name":"Pick","person":format!("d{i}"),"score":33}))
        .collect();
    let guesses = json!(guesses).to_string();
    let board = serde_json::to_string(&daily).unwrap();
    sqlx::query("INSERT INTO core_immaculategridplay(board_id,user_id,guesses) VALUES($1,$2,$3)")
        .bind(daily.id as i64)
        .bind(user)
        .bind(&guesses)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_immaculategridinfiniteplay(share_key,user_id,board,guesses,completed_at) VALUES('saved',$1,$2,$3,CURRENT_TIMESTAMP)")
        .bind(user).bind(&board).bind(&guesses).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_immaculategridduelseries(invite_code,host_id,mode,created_ms) VALUES('pair',$1,'race',0)")
        .bind(user).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_immaculategridduelgame(invite_code,round_number,board,starts_ms) VALUES('pair',1,$1,0)")
        .bind(&board).execute(&pool).await.unwrap();
    daily.rows[0].key = "won_final".into();
    sqlx::query("INSERT INTO core_immaculategridduelgame(invite_code,round_number,board,starts_ms) VALUES('pair',2,$1,0)")
        .bind(serde_json::to_string(&daily).unwrap()).execute(&pool).await.unwrap();

    // Simulate the upgrade from the previous release with games in all modes.
    sqlx::raw_sql(
        "DROP INDEX grid_archived_best;
        DROP INDEX grid_archived_personal;
        ALTER TABLE core_immaculategridinfiniteplay DROP COLUMN archive_reason;
        ALTER TABLE core_immaculategridinfiniteplay DROP COLUMN archive_clues;
        ALTER TABLE core_immaculategridboard DROP COLUMN archive_reason;
        ALTER TABLE core_immaculategridboard DROP COLUMN archive_clues;
        ALTER TABLE core_immaculategridduelgame DROP COLUMN archive_reason;
        ALTER TABLE core_immaculategridduelgame DROP COLUMN archive_clues;
        DELETE FROM black_rod_schema_migrations WHERE version=11;",
    )
    .execute(&pool)
    .await
    .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    let active = async || {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM (
         SELECT archive_clues,archive_reason FROM core_immaculategridboard UNION ALL
         SELECT archive_clues,archive_reason FROM core_immaculategridinfiniteplay UNION ALL
         SELECT archive_clues,archive_reason FROM core_immaculategridduelgame
         ) b WHERE archive_clues=$1 AND archive_reason IS NULL",
        )
        .bind(&keys)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    archive::refresh(&state, day).await.unwrap();
    assert_eq!(active().await, 3);
    // Without any more results, the original six clues age out. The published
    // board, its owner and the original answer scores all remain unchanged.
    archive::refresh(&state, "2032-09-01".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(active().await, 0);
    let old = rankings(&pool, day, user, RankingView::Archived)
        .await
        .unwrap();
    assert_eq!(old.personal[0]["score"], 297);
    assert_eq!(old.career_total[0]["score"], 297);
    assert_eq!(
        practice::rankings(&pool, user, true).await.unwrap().leaders[0]["score"],
        297
    );
    archive::refresh(&state, day).await.unwrap();
    assert_eq!(active().await, 3);
    assert_eq!(
        practice::rankings(&pool, user, false)
            .await
            .unwrap()
            .personal[0]["score"],
        297
    );
    let saved = sqlx::query_as::<_, (String, String)>(
        "SELECT board,guesses FROM core_immaculategridinfiniteplay WHERE share_key='saved'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved, (board, guesses));
    let retired = sqlx::query_scalar::<_, String>("SELECT archive_reason FROM core_immaculategridduelgame WHERE invite_code='pair' AND round_number=2")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(retired, "Retired final tournament clue");
}
