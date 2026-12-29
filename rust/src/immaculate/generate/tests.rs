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
            catalog.plain(key.into(), key.into(), &id, []);
        }
    }
    // Enough people fit only one clue that no two clues are near duplicates.
    for (index, key) in keys.into_iter().enumerate() {
        for extra in 0..=overlap / 4 {
            let id = format!("d{}", (index + 10) * 100 + extra);
            catalog.recent.insert(id.clone());
            catalog
                .rarity
                .insert(id.clone(), CareerRarity::with_base(10.0));
            catalog.plain(key.into(), key.into(), &id, []);
        }
    }
    catalog
}

/// Whether six clues that all fit each other can make a board. It would use every one of them.
fn fits(keys: [&str; 6], change: impl FnOnce(&mut Catalog)) -> bool {
    let mut catalog = catalog(keys, 16, 16, [35., 30.]);
    change(&mut catalog);
    build("2026-12-28".parse().unwrap(), catalog, &[], Some(1)).is_some()
}

#[test]
fn a_board_has_one_clue_from_each_group() {
    let with = |first, second| {
        let keys = [
            first,
            second,
            "event:Nationals:8",
            "host:1:8",
            "partner:d1",
            "school:9",
        ];
        fits(keys, |_| ())
    };
    // Each neighbor shares a group: years, then top speaker, novice results and so on.
    for (first, second) in [
        ("first:2020", "latest:2023"),
        ("latest:2023", "affiliated:2022"),
        ("affiliated:2022", TOURNAMENT_WIN),
        (TOURNAMENT_WIN, "top_speaker_team_round:8"),
        ("top_speaker_team_round:16", RECENT_TOP_SPEAKER),
        (RECENT_TOP_SPEAKER, "top_speaks:3"),
        ("top_speaks:3", "both_divisions"),
        ("first:2020", TOP_FIVE_NOVICE_SPEAKER),
        (TOP_FIVE_NOVICE_SPEAKER, "novice_breaks:5"),
        ("novice_breaks:5", "novice_awards:6"),
        ("novice_awards:6", "event:Novice"),
        ("SOTY:10", "oty_awards:SOTY or TOTY:10:3"),
        ("partner_count:10", "partnered_schools:4"),
        ("partnered_schools:4", PARTNERS_TOGETHER),
        ("attendance_year:10", "attendance_career:30"),
        ("winning_seasons:3", "speaks_seasons:4"),
        ("qualified:3", "qual_points:60"),
        ("first_initial:A", "last_initial:B"),
    ] {
        assert!(!with(first, second), "{first} and {second}");
        assert!(with(first, "hybrid"), "{first}");
        assert!(with("hybrid", second), "{second}");
    }
    // This one covers every year, unlike the clues about the other rounds.
    assert!(with("first:2020", TOP_SPEAKER_TEAM_FINALS));
    assert!(with("first:2020", WON_LAST_PLACEMENT));
    assert!(with("wins:3", "lost_finals:3"));
}

/// The limits name clues by hand. A renamed clue would quietly lose its limit.
#[tokio::test]
async fn board_limits_name_clues_that_exist() {
    let (_fixture, pool) = super::super::tests::archived_grid_database().await;
    let mut conn = pool.acquire().await.unwrap();
    let day = "2026-04-25".parse().unwrap();
    let catalog = super::super::catalog::load(&mut conn, day, &[])
        .await
        .unwrap();
    for name in ONE_PER_BOARD
        .iter()
        .flat_map(|(_, members)| *members)
        .chain(BROAD)
    {
        assert!(
            catalog.clues.values().any(|clue| named(clue, name)),
            "{name}"
        );
    }
}

#[test]
fn a_board_says_won_once() {
    let keys = [
        "wins:3",
        "event:Nationals:1",
        "SOTY:10",
        "host:1:8",
        "partner:d1",
        "school:9",
    ];
    let relabel = |labels: &'static [(&str, &str)]| {
        move |catalog: &mut Catalog| {
            for (key, label) in labels {
                catalog.clues.get_mut(*key).unwrap().display.label = (*label).into();
            }
        }
    };
    assert!(fits(keys, relabel(&[("wins:3", "Won 3+ tournaments")])));
    assert!(!fits(
        keys,
        relabel(&[
            ("wins:3", "Won 3+ tournaments"),
            ("event:Nationals:1", "Won Nationals"),
        ])
    ));
}

#[test]
fn different_hosts_can_fill_every_slot_except_the_required_partner() {
    let keys = [
        "host:1:8",
        "host:2:4",
        "host:3:2",
        "speaker:4:10",
        "host:5:8",
        "partner:d1",
    ];
    let day = "2026-12-28".parse().unwrap();
    for seed in [None, Some(1)] {
        let make = || catalog(keys, 16, 16, [35., 30.]);
        let board = build(day, make(), &[], seed).unwrap();
        let entry = board.archive_entry().unwrap();
        assert_eq!(entry.reason, None);
        let layout = serde_json::from_str(&entry.clues.unwrap()).unwrap();
        assert_eq!(current_reasons(&make(), &[layout]), [None]);
    }
}

#[test]
fn a_square_needs_two_clues_that_do_not_go_together_almost_every_time() {
    // Twenty people fit each clue. This many of them fit all six.
    let crossing = |shared: usize| {
        fits(CLUES, |catalog| {
            for (index, key) in CLUES.into_iter().enumerate() {
                let people = &mut catalog.clues.get_mut(key).unwrap().people;
                people.retain(|person| person.len() == 3);
                assert_eq!(people.len(), 16);
                people.extend((0..4).map(|extra| {
                    if extra < shared - 16 {
                        format!("d{}", 1000 + extra)
                    } else {
                        format!("d{}", (index + 10) * 100 + extra)
                    }
                }));
            }
        })
    };
    assert!(crossing(16), "80% is still two clues");
    assert!(!crossing(17));
}

#[test]
fn broad_all_time_clues_can_exceed_the_category_cap_but_not_the_square_cap() {
    let date = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    for &key in BROAD {
        let mut keys = CLUES;
        keys[0] = key;
        let mut broad = catalog(keys, 15, 10, [20., 15.]);
        for index in 0..500 {
            let person = format!("extra-{index}");
            broad
                .rarity
                .insert(person.clone(), CareerRarity::with_base(10.0));
            broad.plain(key.into(), key.into(), &person, []);
        }
        let board = build(date, broad, &[], Some(1)).unwrap();
        assert!(
            board
                .rows
                .iter()
                .chain(&board.columns)
                .any(|clue| clue.key == key)
        );
        assert!(build(date, catalog(keys, 101, 101, [20., 15.]), &[], Some(1)).is_none());
    }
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
    keys[1] = "speaker:1:10";
    // All six are individually viable, so failing to find a board requires the shared topic.
    for seed in [None, Some(1)] {
        let make = |keys| catalog(keys, 15, 15, [35., 30.]);
        let mut different_host = keys;
        different_host[1] = "speaker:2:10";
        assert!(build(date, make(different_host), &[], seed).is_some());
        assert!(build(date, make(keys), &[], seed).is_none());
    }
}

#[test]
fn scarce_intersections_need_five_answers_and_three_recent_debaters() {
    let day = "2026-11-18".parse().unwrap();
    let mut keys = CLUES;
    keys[0] = WON_LAST_PLACEMENT;
    let fixture = |scarce: &str, size: usize, recent: bool| {
        let mut keys = keys;
        if scarce.starts_with("partner_school:") {
            keys[1] = scarce;
        }
        let mut catalog = catalog(keys, 15, 11, [30., 25.]);
        let people = &mut catalog.clues.get_mut(scarce).unwrap().people;
        people.retain(|person| person.len() > 3);
        let shared = ["d10", "d11", "d12", "d23", "d24"];
        people.extend(shared[..size].iter().map(|person| (*person).to_owned()));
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
    assert!(build(day, fixture(WON_LAST_PLACEMENT, 5, true), &[], None).is_none());
    for scarce in ["partner:d1", "partner_school:2"] {
        let board = build(day, fixture(scarce, 5, true), &[], None).unwrap();
        let mut sizes: Vec<_> = board.answers.iter().map(HashMap::len).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [5, 5, 5, 15, 15, 15, 15, 15, 15]);
        assert!(build(day, fixture(scarce, 4, true), &[], None).is_none());
        assert!(build(day, fixture(scarce, 5, false), &[], None).is_none());
    }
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
            catalog.plain(key.into(), key.into(), &name, []);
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
        catalog.plain("partner:d1".into(), "Partner".into(), name, 0..count);
        catalog.plain("column".into(), "Column".into(), name, []);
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
        catalog.plain("event".into(), "Event".into(), person, [1]);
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
fn threshold_clues_discount_matches_above_their_minimum_requirement() {
    let mut catalog = Catalog::default();
    for (person, partners) in [("exact", 15_i64), ("extra", 25_i64)] {
        catalog
            .rarity
            .insert(person.into(), CareerRarity::with_base(50.0));
        catalog.plain(
            "partner_count:15".into(),
            "Partnered with 15+ different people".into(),
            person,
            0..partners,
        );
        catalog.plain("column".into(), "Column".into(), person, []);
    }
    catalog
        .clues
        .get_mut("partner_count:15")
        .unwrap()
        .minimum_matches = 15;

    let scores = answer_explanations(
        &catalog,
        &catalog.clues["partner_count:15"],
        &catalog.clues["column"],
    );
    let exact = scores["exact"].frequencies[0];
    let extra = scores["extra"].frequencies[0];
    assert_eq!(exact.matches, 15);
    assert_eq!(exact.minimum_matches, Some(15));
    assert_eq!(exact.discount, 0.0);
    assert_eq!(extra.matches, 25);
    assert_eq!(extra.minimum_matches, Some(15));
    assert!((extra.discount - 2.0 * (25.0_f64 / 15.0).log2()).abs() < 1e-12);
    assert!(scores["exact"].score() > scores["extra"].score());

    // Weighted threshold clues also scale against the minimum without giving a bonus below it.
    let mut weighted = Catalog::default();
    for (person, weight) in [("small", 3.75), ("average", 5.0), ("large", 10.0)] {
        weighted.plain("wins:5".into(), "Won 5+ tournaments".into(), person, 0..5);
        weighted
            .clues
            .get_mut("wins:5")
            .unwrap()
            .weighted_matches
            .insert(person.into(), weight);
    }
    weighted.clues.get_mut("wins:5").unwrap().minimum_matches = 5;
    let wins = &weighted.clues["wins:5"];
    assert_eq!(clue_frequency(wins, "small").discount, 0.0);
    assert_eq!(clue_frequency(wins, "average").discount, 0.0);
    assert_eq!(clue_frequency(wins, "large").discount, 2.0);

    // Board generation uses the same normalized discount so exact-threshold answers stay eligible.
    let date = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let mut board_catalog = self::catalog(CLUES, 15, 10, [20.5, 16.0]);
    for person in board_catalog.clues["host:1:8"]
        .people
        .iter()
        .cloned()
        .collect::<Vec<_>>()
    {
        board_catalog.plain("host:1:8".into(), "host:1:8".into(), &person, 0..15);
    }
    board_catalog
        .clues
        .get_mut("host:1:8")
        .unwrap()
        .minimum_matches = 15;
    assert!(build(date, board_catalog, &[], None).is_some());

    // Legacy serialized ScoreExplanation without minimum_matches still deserializes cleanly.
    let legacy = serde_json::json!({
        "career": CareerRarity::with_base(50.0),
        "frequencies": [
            {"matches": 1, "discount": 0.0},
            {"matches": 1, "discount": 0.0}
        ],
        "raw": 50.0,
        "curved": 65.0,
        "floor": 1.0,
        "cap": 99
    });
    let parsed: ScoreExplanation = serde_json::from_value(legacy).unwrap();
    assert_eq!(parsed.frequencies[0].minimum_matches, None);
    assert_eq!(parsed.score(), 65);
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
        catalog.plain("school:1".into(), "Debated for Columbia".into(), "d1", []);
        assert_eq!(build(date, catalog, &[], Some(0)).is_some(), school == 2);
    }
}

#[test]
fn archive_checks_the_board_as_played_and_the_same_crossings_today() {
    let date = "2026-12-28".parse().unwrap();
    let make = || catalog(CLUES, 16, 16, [35., 30.]);
    let mut board = build(date, make(), &[], Some(17)).unwrap();
    let layout: [String; 6] =
        serde_json::from_str(&board.archive_entry().unwrap().clues.unwrap()).unwrap();
    let check = |catalog: &Catalog| current_reasons(catalog, std::slice::from_ref(&layout))[0];
    assert_eq!(board.archive_entry().unwrap().reason, None);
    assert_eq!(check(&make()), None);
    let mut current = make();
    current.clues.remove("partner:d1");
    assert_eq!(check(&current), Some("Clue no longer available"));
    let mut current = make();
    current.recent.clear();
    assert_eq!(check(&current), Some("Too few recent matches for one clue"));

    // Each clue still has enough people, but one original crossing no longer does.
    let mut current = make();
    let key = layout.iter().find(|key| key.starts_with("host:")).unwrap();
    let people = &mut current.clues.get_mut(key).unwrap().people;
    for person in ["d20", "d21"] {
        people.remove(person);
    }
    assert_eq!(check(&current), Some("Too few answers in a square"));
    assert_eq!(check(&make()), None);
    // The same board can also fail solely because of its saved answer sets.
    board.answers[0].clear();
    assert_eq!(
        board.archive_entry().unwrap().reason,
        Some("Too few answers in a square")
    );
    assert_eq!(board.archive_entry().unwrap().clues, None);
}

#[test]
fn archived_boards_share_topic_limits_and_use_available_evidence() {
    let mut board = build(
        "2026-12-28".parse().unwrap(),
        catalog(CLUES, 16, 16, [35., 30.]),
        &[],
        Some(7),
    )
    .unwrap();
    let clue = |key: &str| Clue {
        key: key.into(),
        label: key.into(),
        subject: None,
    };
    board.rows = ["partner:d1", "host:1:8", "first:2021"].map(clue).into();
    board.columns = ["school:9", "SOTY:10", "hybrid"].map(clue).into();
    board.clue_memberships.clear();
    assert_eq!(board.archive_entry().unwrap().reason, None);
    for (key, reason) in [
        ("speaker:1:10", "Same host twice"),
        ("latest:2023", "Multiple time clues"),
        ("won_final", "Retired final tournament clue"),
        ("TOTY:10", "Multiple year-end award clues"),
    ] {
        board.columns[2] = clue(key);
        assert_eq!(board.archive_entry().unwrap().reason, Some(reason));
    }
    board.rows[2] = clue("host:2:1");
    board.columns[2] = clue("speaker:3:10");
    board.columns[0] = clue("host:4:8");
    assert_eq!(board.archive_entry().unwrap().reason, None);
    board.columns[0] = clue("school:9");
    board.rows[2].label = "Won at School".into();
    board.columns[1] = clue(WON_LAST_PLACEMENT);
    board.columns[1].label = "Won the last tournament where their team placed".into();
    assert_eq!(
        board.archive_entry().unwrap().reason,
        Some("Multiple “Won” clues")
    );
    board.columns[1] = clue("SOTY:10");
    board
        .clue_memberships
        .insert("host:1:8".into(), (0..20).map(|n| n.to_string()).collect());
    board
        .clue_memberships
        .insert("school:9".into(), (0..20).map(|n| n.to_string()).collect());
    assert_eq!(board.archive_entry().unwrap().reason, None); // 16 of 20 is allowed.
    board.answers[3].insert("extra".into(), 2);
    assert_eq!(
        board.archive_entry().unwrap().reason,
        Some("Overlapping clues")
    );
}
