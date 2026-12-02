use super::*;

#[test]
fn cooldown_boundaries_include_the_last_day_and_ignore_pair_order() {
    let date = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let clue = |key: &str| Clue {
        key: key.to_owned(),
        label: key.to_owned(),
        subject: None,
    };
    let history = [
        (21, "school", "partner"),
        (100, "season", "host"),
        (101, "soty", "toty"),
    ]
    .map(|(days, row, column)| HistoryBoard {
        date: date - chrono::Days::new(days),
        rows: vec![clue(row)],
        columns: vec![clue(column)],
    });
    let (clues, pairs) = cooldowns(date, &history);
    assert_eq!(clues, HashSet::from(["school", "partner"]));
    assert_eq!(
        pairs,
        HashSet::from([("partner", "school"), ("host", "season")])
    );
    assert_eq!(pair("school", "partner"), pair("partner", "school"));
}

fn catalog(overlap: usize, recent: usize, scores: [f64; 2]) -> Catalog {
    let mut catalog = Catalog::default();
    let keys = [
        "host:1:8",
        "event:Nationals:9",
        "SOTY:10",
        "school:9",
        "partner:d1",
        "attendance_career:10",
    ];
    for index in 0..overlap {
        let id = format!("d{}", index + 10);
        catalog
            .rarity
            .insert(id.clone(), scores.get(index).copied().unwrap_or(1.0));
        if index < recent {
            catalog.recent.insert(id.clone());
        }
        for key in keys {
            catalog.plain(key.into(), key.into(), None, &id, []);
        }
    }
    for (index, key) in keys.into_iter().enumerate() {
        let id = format!("d{}", index + 1000);
        catalog.recent.insert(id.clone());
        catalog.rarity.insert(id.clone(), 10.0);
        catalog.plain(key.into(), key.into(), None, &id, []);
    }
    catalog
}

#[test]
fn generation_rejects_incomplete_intersections_and_sets_floors_for_top_answers() {
    let date = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    for (overlap, recent, scores) in [
        (14, 10, [20., 15.]),
        (15, 9, [20., 15.]),
        (101, 101, [20., 15.]),
        (15, 10, [19.9, 19.]),
        (15, 10, [30., 14.9]),
    ] {
        assert!(
            build(date, catalog(overlap, recent, scores), &[], None).is_none(),
            "overlap {overlap}, recent {recent}, scores {scores:?}"
        );
    }
    let board = build(date, catalog(15, 10, [20., 15.]), &[], None).unwrap();
    let repeat = build(date, catalog(15, 10, [20., 15.]), &[], None).unwrap();
    assert_eq!(board.answers, repeat.answers);
    assert_eq!(
        board
            .rows
            .iter()
            .chain(&board.columns)
            .map(|clue| &clue.key)
            .collect::<Vec<_>>(),
        repeat
            .rows
            .iter()
            .chain(&repeat.columns)
            .map(|clue| &clue.key)
            .collect::<Vec<_>>(),
    );
    for cell in &board.answers {
        assert_eq!(cell.len(), 15);
        assert_eq!((cell["d10"], cell["d11"], cell["d12"]), (35, 25, 1));
    }
    let history = [HistoryBoard {
        date,
        rows: board.rows,
        columns: board.columns,
    }];
    assert!(
        build(
            date + chrono::Days::new(100),
            catalog(15, 10, [20., 15.]),
            &history,
            None
        )
        .is_none()
    );
    assert!(
        build(
            date + chrono::Days::new(101),
            catalog(15, 10, [20., 15.]),
            &history,
            None
        )
        .is_some()
    );
}

#[test]
fn board_allows_two_partnerships_and_a_repeated_type() {
    let keys = [
        "partner:d1",
        "partner:d2",
        "host:1:8",
        "event:Nationals:8",
        "SOTY:10",
        "school:9",
    ];
    let mut catalog = Catalog::default();
    for index in 0..15 {
        let person = format!("d{}", index + 10);
        catalog.recent.insert(person.clone());
        catalog
            .rarity
            .insert(person.clone(), 30.0 + f64::from(index));
        for key in keys {
            catalog.plain(key.into(), key.into(), None, &person, []);
        }
    }
    for (index, key) in keys.into_iter().enumerate() {
        let person = format!("d{}", index + 50);
        catalog.rarity.insert(person.clone(), 20.0);
        catalog.plain(key.into(), key.into(), None, &person, []);
    }
    let date = "2026-12-02".parse().unwrap();
    let board = build(date, catalog, &[], Some(0)).unwrap();
    assert!([&board.rows, &board.columns].iter().any(|axis| {
        axis.iter()
            .filter(|clue| clue.key == "host:1:8" || clue.key == "event:Nationals:8")
            .count()
            == 2
    }));
    for axis in [&board.rows, &board.columns] {
        assert_eq!(
            axis.iter()
                .filter(|clue| clue.key.starts_with("partner:"))
                .count(),
            1
        );
    }
    assert!(board.answers.iter().all(|square| square.len() == 15));
}

#[test]
fn matches_the_reference_calendar_shuffle_and_practice_random_stream() {
    let mut rng = PythonRandom::string("black-rod-immaculate-grid:2025-11-06");
    let mut values: Vec<_> = (0..12).collect();
    rng.shuffle(&mut values);
    assert_eq!(values, [1, 11, 0, 4, 3, 10, 6, 2, 5, 7, 9, 8]);
    assert_eq!(rng.next() >> 31, 1);
    let mut rng = PythonRandom::integer(426485185465458164545986733);
    assert_eq!(
        (0..5).map(|_| rng.next()).collect::<Vec<_>>(),
        [428166794, 1532370037, 4026953653, 344029587, 2687824893]
    );
}
