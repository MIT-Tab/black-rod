use super::*;

#[test]
fn settings_validate_bounds_and_only_charge_for_whole_intervals() {
    let rules = |form: &str| Rules::parse(&login::form_values(form.as_bytes()));
    assert_eq!(rules("mode=race&time_limit_seconds=30"), Ok(Rules::Race));
    assert_eq!(
        rules("mode=points&time_limit_seconds="),
        Ok(Rules::Points(None))
    );
    assert_eq!(
        rules("mode=points&time_limit_seconds=30"),
        Ok(Rules::Points(Some(30)))
    );
    for invalid in [
        "mode=unknown",
        "mode=points&time_limit_seconds=29",
        "mode=points&time_limit_seconds=3601",
        "mode=points&time_limit_seconds=abc",
        "mode=penalty&penalty_points=-1&penalty_interval_seconds=1",
        "mode=penalty&penalty_points=1&penalty_interval_seconds=0",
        "mode=penalty&penalty_points=101&penalty_interval_seconds=1",
        "mode=penalty&penalty_points=1&penalty_interval_seconds=601",
    ] {
        assert!(rules(invalid).is_err(), "{invalid}");
    }
    let rules = rules("mode=penalty&penalty_points=3&penalty_interval_seconds=10").unwrap();
    assert_eq!(rules.penalty(-500), 0);
    assert_eq!(rules.penalty(9999), 0);
    assert_eq!(rules.penalty(10000), 3);
    assert_eq!(rules.penalty(29999), 6);
    assert_eq!(Rules::Points(Some(30)).penalty(30000), 0);
}

async fn player(pool: &AnyPool, name: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
        is_active,is_staff,is_superuser,can_view_private_videos)
        VALUES ($1,'fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)
        RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn mutual_consent_starts_a_new_board_without_overwriting_completed_or_unfinished_plays() {
    let (_fixture, pool) = super::super::tests::archived_grid_database().await;
    let state = AppState::new(pool.clone(), 2026);
    let host = player(&pool, "grid-host").await;
    let guest = player(&pool, "grid-guest").await;
    let day = "2026-04-25".parse().unwrap();
    let code = "rematch";
    store::create(&pool, code, host, Rules::Points(None))
        .await
        .unwrap();
    assert!(!store::join(&pool, code, host).await.unwrap());
    assert!(store::join(&pool, code, guest).await.unwrap());
    let load = async |id| store::load(&pool, code, id).await.unwrap().unwrap();
    let send = async |id, form: &str| {
        action(
            &state,
            &load(id).await,
            id,
            &login::form_values(form.as_bytes()),
            day,
        )
        .await
        .unwrap()
    };
    assert_eq!(send(host, "action=ready&round=0").await, None);
    let first = load(host).await;
    let start = first.starts.unwrap();
    assert_eq!(first.phase(start - 1), "countdown");
    assert_eq!(first.phase(start), "playing");
    assert!(first.ends.is_none());
    let (board, guesses) = store::play(&pool, code, 1, host).await.unwrap().unwrap();
    assert!(guesses.is_empty());
    let lock = format!("round=1&action=lock&attempts=0&board={}", board.id);
    assert_eq!(send(host, &lock).await, Some(CHANGED));
    sqlx::query("UPDATE core_immaculategridduelgame SET starts_ms=$1")
        .bind(now_ms() - 5000)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(send(host, &lock).await, None);
    assert_eq!(send(host, &lock).await, Some(CHANGED));
    assert_eq!(load(guest).await.phase(now_ms()), "playing");
    assert_eq!(send(guest, &lock).await, None);
    let finished = load(host).await;
    assert_eq!(finished.phase(now_ms()), "finished");
    assert_eq!(
        store::history(&pool, &finished, host, now_ms())
            .await
            .unwrap()["draws"],
        1
    );
    assert_eq!(send(host, "round=1&action=ready").await, None);
    assert_eq!(send(host, "round=1&action=ready").await, None);
    assert_eq!(load(guest).await.ready, Some(host));
    assert_eq!(send(host, "round=1&action=cancel").await, None);
    assert_eq!(send(guest, "round=1&action=ready").await, None);
    assert_eq!(load(host).await.round, 1);
    assert_eq!(send(host, "round=1&action=ready").await, None);
    assert_eq!(send(host, "round=1&action=ready").await, Some(CHANGED));
    let second = load(host).await;
    assert_eq!(second.round, 2);
    assert_eq!(second.ready, None);
    let next = store::play(&pool, code, 2, guest).await.unwrap().unwrap().0;
    assert_ne!(board.id, next.id);
    assert_eq!(
        store::play(&pool, code, 1, host)
            .await
            .unwrap()
            .unwrap()
            .0
            .id,
        board.id
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_immaculategridduelplay")
            .fetch_one(&pool)
            .await
            .unwrap(),
        4
    );
    assert_eq!(send(guest, &lock).await, Some(CHANGED));
}

#[tokio::test]
async fn concurrent_players_cannot_both_win_a_race() {
    let (file, original) = super::super::tests::archived_grid_database().await;
    original.close().await;
    let pool = AnyPool::connect(&format!("sqlite://{}?mode=rw", file.path().display()))
        .await
        .unwrap();
    let a = player(&pool, "race-a").await;
    let b = player(&pool, "race-b").await;
    let c = player(&pool, "race-c").await;
    let code = "race";
    store::create(&pool, code, a, Rules::Race).await.unwrap();
    let (second, third) = tokio::join!(store::join(&pool, code, b), store::join(&pool, code, c));
    let guest = match (second.unwrap(), third.unwrap()) {
        (true, false) => b,
        (false, true) => c,
        _ => panic!("The invitation must admit exactly one guest"),
    };
    let load = async |id| store::load(&pool, code, id).await.unwrap().unwrap();
    let initial = load(a).await;
    let board = practice::generate(
        &AppState::new(pool.clone(), 2026),
        "2026-04-25".parse().unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    let (one, two) = tokio::join!(
        store::start(&pool, &initial, guest, &board),
        store::start(&pool, &initial, guest, &board)
    );
    assert_ne!(one.unwrap(), two.unwrap());
    sqlx::query("UPDATE core_immaculategridduelgame SET starts_ms=$1")
        .bind(now_ms() - 100)
        .execute(&pool)
        .await
        .unwrap();
    let guesses: Vec<_> = (0..CELLS)
        .map(|cell| Guess {
            cell,
            name: format!("Answer {cell}"),
            person: format!("d{cell}"),
            debater_id: None,
            score: Some(1),
        })
        .collect();
    let host = load(a).await;
    let visitor = load(guest).await;
    let (one, two) = tokio::join!(
        store::apply(&pool, &host, a, &guesses, false),
        store::apply(&pool, &visitor, guest, &guesses, false)
    );
    assert_ne!(one.unwrap(), two.unwrap());
    let result = load(a).await;
    assert_eq!(result.phase(now_ms()), "finished");
    assert_eq!(result.me.solved + result.opponent.solved, 9);
    assert_eq!(
        rankings(&pool, a, false).await.unwrap()[0]["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let winner = if result.me.solved == 9 { a } else { guest };
    sqlx::query("UPDATE core_immaculategridduelgame SET archive_reason='Multiple time clues'")
        .execute(&pool)
        .await
        .unwrap();
    let main = rankings(&pool, winner, false).await.unwrap();
    let old = rankings(&pool, winner, true).await.unwrap();
    for section in ["entries", "personal"] {
        assert_eq!(main[0][section], json!([]));
        assert_eq!(old[0][section][0]["rank"], 1);
        assert_eq!(old[0][section][0]["archive_reason"], "Multiple time clues");
    }
}
