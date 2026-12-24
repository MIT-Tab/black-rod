use super::*;

fn profile(id: i64) -> AnswerProfile {
    AnswerProfile {
        id,
        person: format!("d{id}"),
        current_identity: format!("d{id}"),
        name: format!("Answer {id}"),
        school: String::new(),
    }
}

fn board() -> Board {
    Board {
        id: 23,
        date: "2026-06-01".parse().unwrap(),
        rows: Vec::new(),
        columns: Vec::new(),
        aliases: HashMap::new(),
        answers: (1..=9)
            .map(|i| HashMap::from([(format!("d{i}"), 30)]))
            .collect(),
        explanations: Vec::new(),
        clue_memberships: HashMap::new(),
    }
}

fn guess(cell: usize, person: i64, score: Option<i64>) -> Guess {
    Guess {
        cell,
        debater_id: Some(person),
        person: format!("d{person}"),
        name: format!("Answer {person}"),
        score,
    }
}

#[test]
fn a_miss_can_point_to_a_different_square_or_a_later_recovery() {
    let mut board = board();
    board.answers[4].insert("d1".into(), 80);
    let miss = guess(2, 1, None);
    let valid = other_fit(&board, &BTreeMap::new(), &miss).unwrap();
    assert_eq!(valid, json!({"cell":4,"points":80,"recovered":false}));
    let guesses = [guess(0, 1, Some(30))];
    let later = other_fit(&board, &scoring::solved(&guesses), &miss).unwrap();
    assert_eq!(later, json!({"cell":0,"points":30,"recovered":true}));
    assert!(other_fit(&board, &BTreeMap::new(), &guess(1, 123, None)).is_none());
}

#[test]
fn optimum_can_require_trading_away_the_highest_pick_in_one_square() {
    let mut board = board();
    board.answers[0] = HashMap::from([("d1".into(), 100), ("d2".into(), 98)]);
    board.answers[1] = HashMap::from([("d1".into(), 95), ("d2".into(), 30)]);
    let profiles: Vec<_> = (1..=9).map(profile).collect();
    let guesses = [guess(0, 1, Some(100)), guess(1, 2, Some(30))];
    let played = scoring::solved(&guesses);
    let choices = options(&board, &profiles, &played);
    let best = best_lineup(&choices).unwrap();
    assert_eq!(best.score, 98 + 95 + 7 * 30);
    assert_eq!(best.picks[0].unwrap().profile.id, 2);
    assert_eq!(best.picks[1].unwrap().profile.id, 1);
    assert_eq!(best.picks[0].unwrap().moved_from, Some(1));
    assert_eq!(best.picks[1].unwrap().moved_from, Some(0));
    let swap = best_swap(1, &choices[1], &played, &profiles).unwrap();
    assert_eq!(
        swap.score, 30,
        "a single swap must keep the other eight picks"
    );
}

#[test]
fn the_ninth_choice_can_be_the_only_one_that_completes_the_grid() {
    let mut board = board();
    let profiles: Vec<_> = (1..=15).map(profile).collect();
    board.answers[8] = profiles
        .iter()
        .map(|p| (p.person.clone(), 100 - p.id))
        .collect();
    let best = best_lineup(&options(&board, &profiles, &BTreeMap::new())).unwrap();
    assert_eq!(best.score, 8 * 30 + 91);
    assert_eq!(best.picks[8].unwrap().profile.id, 9);
    assert!(best.picks[8].unwrap().moved_from.is_none());
}

#[test]
fn merged_and_split_aliases_and_reveals_do_not_give_extra_picks() {
    let mut board = board();
    let mut profiles: Vec<_> = (1..=12).map(profile).collect();
    profiles[9].current_identity = "d2".into();
    profiles[10].person = "d2".into();
    board.answers[0].extend([("d10".into(), 100), ("d2".into(), 90), ("d12".into(), 60)]);
    let guesses = [guess(1, 2, Some(0)), guess(4, 12, None)];
    let played = scoring::solved(&guesses);
    let choices = options(&board, &profiles, &played);
    assert_eq!(choices[0].len(), 3);
    let swap = best_swap(0, &choices[0], &played, &profiles).unwrap();
    assert_eq!(swap.profile.id, 12, "a miss on a different square is fine");
    let best = best_lineup(&choices).unwrap();
    assert_eq!(best.score, 60 + 8 * 30);
    board.answers[0].retain(|k, _| k == "d10" || k == "d2");
    assert!(best_lineup(&options(&board, &profiles, &played)).is_none());
}

#[test]
fn a_tied_maximum_keeps_the_players_picks_and_covers_dense_boards() {
    let mut board = board();
    let profiles: Vec<_> = (1..=50).map(profile).collect();
    let guesses: Vec<_> = (0..CELLS)
        .map(|i| guess(i, 50 - i as i64, Some(80)))
        .collect();
    let played = scoring::solved(&guesses);
    for scores in &mut board.answers {
        *scores = profiles.iter().map(|p| (p.person.clone(), 80)).collect();
    }
    let best = best_lineup(&options(&board, &profiles, &played)).unwrap();
    assert_eq!(best.score, 720);
    assert_eq!(best.kept, 9);
    assert!(best.picks.iter().all(|p| p.unwrap().selected));
}

#[tokio::test]
async fn comparison_excludes_the_viewer_other_boards_and_partial_games() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query(
        "CREATE TABLE core_immaculategridplay(board_id BIGINT, user_id BIGINT, guesses TEXT)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let board = board();
    let my_picks = [guess(0, 1, Some(10)), guess(1, 2, Some(0))];
    let played = scoring::solved(&my_picks);
    for (user, id, size, n) in [
        (1, 23, 9, 99),
        (2, 24, 9, 99),
        (3, 23, 8, 99),
        (4, 23, 9, 0),
        (5, 23, 9, 1),
        (6, 23, 9, 2),
        (7, 23, 9, 3),
        (8, 23, 9, 4),
        (9, 23, 9, 5),
    ] {
        let mut guesses: Vec<_> = (0..size).map(|i| guess(i, i as i64 + 1, Some(n))).collect();
        guesses.push(guess(2, 42, None));
        sqlx::query("INSERT INTO core_immaculategridplay VALUES ($1,$2,$3)")
            .bind(id as i64)
            .bind(user as i64)
            .bind(json!(guesses).to_string())
            .execute(&pool)
            .await
            .unwrap();
        let stats = comparison(&pool, &board, 1, &played).await.unwrap();
        if user < 8 {
            assert!(stats.is_none());
        } else {
            let stats = stats.unwrap();
            assert_eq!(stats["count"], user - 3);
            assert_eq!(stats["median"], if user == 8 { 13.0 } else { 17.5 });
            assert_eq!(stats["solved"][0], user - 4);
            assert_eq!(stats["same_pick"][0], user - 4);
            assert_eq!(stats["same_pick"][1], 0);
            assert!(!stats.to_string().contains("Answer"));
        }
    }
}
