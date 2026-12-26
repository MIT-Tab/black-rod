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

const CLUES: [&str; 6] = [
    "host:1:8",
    "event:Nationals:9",
    "SOTY:10",
    "school:9",
    "partner:d1",
    "attendance_career:10",
];

fn catalog(keys: [&str; 6], overlap: usize, recent: usize, scores: [f64; 2]) -> Catalog {
    let mut catalog = Catalog::default();
    for index in 0..overlap {
        let id = format!("d{}", index + 10);
        catalog.rarity.insert(
            id.clone(),
            CareerRarity::with_base(scores.get(index).copied().unwrap_or(1.0)),
        );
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
        catalog
            .rarity
            .insert(id.clone(), CareerRarity::with_base(10.0));
        catalog.plain(key.into(), key.into(), None, &id, []);
    }
    catalog
}

#[test]
fn the_all_time_finals_clue_can_exceed_the_category_cap_but_not_the_square_cap() {
    let date = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let mut keys = CLUES;
    keys[0] = TOP_SPEAKER_TEAM_FINALS;
    let mut broad = catalog(keys, 15, 10, [20., 15.]);
    for index in 0..500 {
        let person = format!("extra-{index}");
        broad
            .rarity
            .insert(person.clone(), CareerRarity::with_base(10.0));
        broad.plain(
            TOP_SPEAKER_TEAM_FINALS.into(),
            TOP_SPEAKER_TEAM_FINALS.into(),
            Some("top_speaker_team_round"),
            &person,
            [],
        );
    }
    let board = build(date, broad, &[], Some(1)).unwrap();
    assert!(
        board
            .rows
            .iter()
            .chain(&board.columns)
            .any(|clue| clue.key == TOP_SPEAKER_TEAM_FINALS)
    );
    assert!(build(date, catalog(keys, 101, 101, [20., 15.]), &[], Some(1)).is_none());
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
            build(date, catalog(CLUES, overlap, recent, scores), &[], None).is_none(),
            "overlap {overlap}, recent {recent}, scores {scores:?}"
        );
    }
    let mut tied = catalog(CLUES, 15, 10, [50., 50.]);
    tied.rarity
        .values_mut()
        .for_each(|score| *score = CareerRarity::with_base(50.0));
    assert!(build(date, tied, &[], None).is_none());
    let mut broad = catalog(CLUES, 15, 10, [20., 15.]);
    broad
        .clues
        .get_mut(CLUES[0])
        .unwrap()
        .people
        .extend((0..500).map(|index| format!("extra-{index}")));
    assert!(build(date, broad, &[], None).is_none());

    let board = build(date, catalog(CLUES, 15, 10, [20., 15.]), &[], None).unwrap();
    let mut reversed = CLUES;
    reversed.reverse();
    let repeat = build(date, catalog(reversed, 15, 10, [20., 15.]), &[], None).unwrap();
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
    let recent_people: HashSet<_> = (10..20).map(|number| format!("d{number}")).collect();
    for cell in &board.answers {
        assert_eq!(cell.len(), 15);
        assert_eq!((cell["d10"], cell["d11"], cell["d12"]), (35, 25, 1));
        assert!(cell.values().all(|&score| (1..100).contains(&score)));
        assert_eq!(
            cell.keys()
                .filter(|key| recent_people.contains(*key))
                .count(),
            10
        );
    }
    let history = [HistoryBoard {
        date,
        rows: board.rows,
        columns: board.columns,
    }];
    assert!(
        build(
            date + chrono::Days::new(100),
            catalog(CLUES, 15, 10, [20., 15.]),
            &history,
            None
        )
        .is_none()
    );
    assert!(
        build(
            date + chrono::Days::new(101),
            catalog(CLUES, 15, 10, [20., 15.]),
            &history,
            None
        )
        .is_some()
    );
}

#[test]
fn board_allows_two_partnerships_and_a_repeated_type() {
    let date = "2026-12-02".parse().unwrap();
    for second_partner in ["partner:d2", "partner_school:2"] {
        let keys = [
            "host:1:8",
            "event:Nationals:8",
            "SOTY:10",
            "school:9",
            "partner:d1",
            second_partner,
        ];
        let board = build(date, catalog(keys, 15, 15, [35., 30.]), &[], Some(0)).unwrap();
        assert!([&board.rows, &board.columns].iter().any(|axis| {
            axis.iter()
                .filter(|clue| clue.key == "host:1:8" || clue.key == "event:Nationals:8")
                .count()
                == 2
        }));
        for axis in [&board.rows, &board.columns] {
            assert_eq!(
                axis.iter()
                    .filter(|clue| clue.key == "partner:d1" || clue.key == second_partner)
                    .count(),
                1
            );
        }
        assert!(board.answers.iter().all(|square| square.len() == 15));
    }
    let too_few_types = [
        "host:1:8",
        "event:Nationals:8",
        "host:3:8",
        "host:4:8",
        "SOTY:10",
        "partner:d1",
    ];
    assert!(build(date, catalog(too_few_types, 15, 15, [35., 30.]), &[], None).is_none());
}

#[test]
fn shared_topics_block_a_whole_board_even_if_the_clues_would_be_on_the_same_axis() {
    let date = "2026-12-25".parse().unwrap();
    let mut keys = CLUES;
    keys[0] = "qualified:3";
    keys[1] = "qualified_consecutive:3";
    // All six are individually viable, so failing to find a board requires the shared topic.
    for seed in [None, Some(1)] {
        let make = || catalog(keys, 15, 15, [35., 30.]);
        assert!(build(date, make(), &[], seed).is_some());
        let mut gated = make();
        for key in &keys[..2] {
            gated.clues.get_mut(*key).unwrap().topic = "qualified".into();
        }
        assert!(build(date, gated, &[], seed).is_none());
    }
}

#[test]
fn partner_intersections_need_five_answers_and_three_recent_debaters() {
    let day = "2026-11-18".parse().unwrap();
    let fixture = |size: usize, recent: bool| {
        let mut catalog = catalog(CLUES, 15, 11, [30., 25.]);
        let partner_people = ["d10", "d11", "d12", "d23", "d24"];
        catalog.clues.get_mut("partner:d1").unwrap().people = partner_people[..size]
            .iter()
            .map(|person| (*person).to_owned())
            .collect();
        catalog
            .rarity
            .insert("d23".into(), CareerRarity::with_base(20.0));
        catalog
            .rarity
            .insert("d24".into(), CareerRarity::with_base(21.0));
        if !recent {
            catalog.recent.remove("d12");
        }
        catalog
    };
    let board = build(day, fixture(5, true), &[], None).unwrap();
    let mut sizes: Vec<_> = board.answers.iter().map(HashMap::len).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [5, 5, 5, 15, 15, 15, 15, 15, 15]);
    assert!(build(day, fixture(4, true), &[], None).is_none());
    assert!(build(day, fixture(5, false), &[], None).is_none());
}

#[test]
fn score_curve_preserves_the_archived_range_and_discounts_frequent_answers() {
    let mut catalog = Catalog::default();
    let values = [0.0, 25.0, 35.0, 50.0, 65.0, 75.0, 99.9, 100.0];
    for (index, raw) in values.iter().copied().enumerate() {
        let name = index.to_string();
        catalog
            .rarity
            .insert(name.clone(), CareerRarity::with_base(raw));
        for key in ["row", "column"] {
            catalog.plain(key.into(), key.into(), None, &name, []);
        }
    }
    let scores = answer_explanations(&catalog, &catalog.clues["row"], &catalog.clues["column"]);
    assert_eq!(
        (0..values.len())
            .map(|index| scores[&index.to_string()].score())
            .collect::<Vec<_>>(),
        [1, 30, 45, 65, 85, 95, 99, 100]
    );

    for (name, count) in [("frequent", 20), ("once", 1)] {
        catalog
            .rarity
            .insert(name.into(), CareerRarity::with_base(50.0));
        catalog.plain("partner:d1".into(), "Partner".into(), None, name, 0..count);
        catalog.plain("column".into(), "Column".into(), None, name, []);
    }
    let scores = answer_explanations(
        &catalog,
        &catalog.clues["partner:d1"],
        &catalog.clues["column"],
    );
    assert_eq!(scores["once"].score(), 65);
    assert_eq!(scores["frequent"].frequencies[0].matches, 20);
    assert_eq!(
        scores["frequent"].frequencies[0].discount,
        8.0 * 20.0_f64.log2()
    );
    assert_eq!(scores["frequent"].frequencies[1].discount, 0.0);
    assert!(scores["frequent"].score() < scores["once"].score());

    let returning_career = super::super::catalog::rarity(4, 150.0, 4, 36).total() - 2.0;
    let score = curve(returning_career).round_ties_even() as i64;
    assert!((25..=35).contains(&score));
}

#[test]
fn qualifying_tournament_weights_change_the_discount_without_changing_match_count() {
    let mut catalog = Catalog::default();
    for (person, weight) in [("nationals", 2.5), ("small_field", 0.75)] {
        catalog.plain("event".into(), "Event".into(), None, person, [1]);
        catalog
            .clues
            .get_mut("event")
            .unwrap()
            .weighted_matches
            .insert(person.into(), weight);
    }
    let clue = &catalog.clues["event"];
    let nationals = clue_frequency(clue, "nationals");
    let small_field = clue_frequency(clue, "small_field");
    assert_eq!(nationals.matches, 1);
    assert_eq!(small_field.matches, 1);
    assert_eq!(nationals.discount, 2.0 * 2.5_f64.log2());
    assert_eq!(small_field.discount, 0.0);

    let date = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let mut weighted_board = self::catalog(CLUES, 15, 10, [20.5, 16.0]);
    weighted_board
        .clues
        .get_mut("host:1:8")
        .unwrap()
        .weighted_matches
        .insert("d10".into(), 2.0);
    // The weighted accomplishment discount drops d10 below the 20.0 compatibility threshold.
    assert!(build(date, weighted_board, &[], None).is_none());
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

#[test]
fn board_rejects_a_named_partner_and_their_school() {
    let date = "2026-12-02".parse().unwrap();
    for school in [1, 2] {
        let school_partner = format!("partner_school:{school}");
        let mut catalog = catalog(
            [
                "partner:d1",
                school_partner.as_str(),
                "host:1:8",
                "event:Nationals:8",
                "SOTY:10",
                "school:9",
            ],
            15,
            15,
            [35., 30.],
        );
        catalog.plain(
            "school:1".into(),
            "Debated for Columbia".into(),
            None,
            "d1",
            [],
        );
        assert_eq!(build(date, catalog, &[], Some(0)).is_some(), school == 2);
    }
}
