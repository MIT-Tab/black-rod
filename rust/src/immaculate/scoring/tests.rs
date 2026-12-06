use super::*;

fn guess(cell: usize, id: i64, score: Option<i64>) -> Guess {
    Guess {
        cell,
        person: person_key(id, None),
        debater_id: Some(id),
        name: format!("Player {id}"),
        score,
    }
}

#[test]
fn counts_only_solved_squares_and_penalizes_every_wrong_guess() {
    let mut guesses = vec![guess(0, 1, Some(52)), guess(2, 2, Some(22))];
    assert_eq!(breakdown(&guesses).penalty, 0);
    guesses.push(guess(3, 11, None));
    assert_eq!(breakdown(&guesses).penalty, 5);
    guesses.extend((3..=9).map(|id| guess(3, id, None)));
    let score = breakdown(&guesses);
    assert_eq!(
        (score.attempts, score.rarity, score.penalty, score.score),
        (10, 74, 40, 34)
    );
    assert_eq!((score.best, score.worst), (Some(52), Some(22)));
    assert_eq!(solved(&guesses).len(), 2);
    assert_eq!(missed(&guesses)[&3].len(), 8);
}

#[test]
fn duplicate_identity_is_blocked_except_after_a_miss_on_another_square() {
    let guesses = [guess(0, 1, Some(75)), guess(1, 2, None)];
    let known = HashSet::from(["a1".to_owned()]);
    assert!(
        guess_issue(&guesses, 0, 3, &known, &HashSet::from([2]))
            .unwrap()
            .contains("updated")
    );
    assert!(
        guess_issue(&guesses, 2, 0, &known, &HashSet::from([2]))
            .unwrap()
            .contains("solved")
    );
    assert!(
        guess_issue(&guesses, 2, 3, &known, &HashSet::from([1]))
            .unwrap()
            .contains("already used")
    );
    assert!(
        guess_issue(&guesses, 2, 1, &known, &HashSet::from([2]))
            .unwrap()
            .contains("already used")
    );
    assert_eq!(
        guess_issue(&guesses, 2, 2, &known, &HashSet::from([2])),
        None
    );
}

#[test]
fn square_best_receives_at_least_rare_band_without_changing_its_score() {
    assert_eq!(tier(24, Some(24)).key, "rare");
}

#[test]
fn rarity_bands_and_share_icons_change_at_the_same_boundaries() {
    for (band, emoji, scores) in [
        ("common", "🟩", [1, 24]),
        ("uncommon", "🟦", [25, 49]),
        ("rare", "🟪", [50, 74]),
        ("epic", "🟧", [75, 89]),
        ("galaxy", "🌌", [90, 100]),
    ] {
        for score in scores {
            let result = tier(score, None);
            assert_eq!((result.key, result.emoji), (band, emoji), "{score}");
        }
    }
}

#[test]
fn share_text_keeps_scores_and_rarity_without_revealing_any_guesses() {
    let clues = |axis: &str| {
        (0..WIDTH)
            .map(|index| Clue {
                key: format!("{axis}-{index}"),
                label: format!("{axis} clue {index}"),
                subject: None,
            })
            .collect()
    };
    let guess_scores = [60, 100, 89, 49, 1, 35, 52, 77, 56];
    let guesses: Vec<_> = guess_scores
        .iter()
        .enumerate()
        .map(|(cell, &score)| guess(cell, cell as i64 + 1, Some(score)))
        .collect();
    let mut board = Board {
        id: 1,
        date: NaiveDate::from_ymd_opt(2026, 11, 18).unwrap(),
        rows: clues("Row"),
        columns: clues("Column"),
        answers: guesses
            .iter()
            .zip(guess_scores)
            .map(|(chosen, score)| HashMap::from([(chosen.person.clone(), score)]))
            .collect(),
        aliases: HashMap::new(),
        explanations: Vec::new(),
        clue_memberships: HashMap::new(),
    };
    for cell in [3, 4] {
        board.answers[cell].insert("d50".into(), 60);
    }
    let partial = grid(&board, &[guesses[0].clone(), guess(1, 42, None)], false);
    assert_eq!(partial["finished"], false);
    assert_eq!(
        partial["share_results"],
        concat!(
            "APDA Immaculate Grid · 2026-11-18\n",
            "🟪 60 | ⬜ — | ⬜ —\n⬜ — | ⬜ — | ⬜ —\n⬜ — | ⬜ — | ⬜ —\n",
            "1/9 solved · 55 points\n2 guesses · 5 penalty points",
        ),
    );
    let finished = grid(&board, &guesses, false);
    assert_eq!(finished["finished"], true);
    assert_eq!(
        finished["share_results"],
        concat!(
            "APDA Immaculate Grid · 2026-11-18\n",
            "🟪 60 | 🌌 100 | 🟧 89\n🟦 49 | 🟩 1 | 🟪 35\n🟪 52 | 🟧 77 | 🟪 56\n",
            "9/9 solved · 519 points\n9 guesses · 0 penalty points",
        ),
    );
}
