use super::*;
#[test]
fn tied_partners_use_the_lower_id_for_higher_share() {
    let tournament = Debate {
        season: "2026".to_owned(),
        timestamp: Utc::now(),
        order: [0, 1, 1],
        tournament_key: "test".to_owned(),
        elimination: false,
        winner: 0,
        teams: [
            vec![(2, "A".into()), (1, "B".into())],
            vec![(3, "C".into()), (4, "D".into())],
        ],
        pro_am: false,
    };
    let settings = Settings {
        start: 1500.0,
        k_max: 40.0,
        k_min: 10.0,
        decay: 75.0,
        win_share: 1.0,
        loss_share: 0.5,
        exclude_proam: false,
    };
    let result = compute(1, &[tournament], settings);
    let rows = result
        .players
        .into_iter()
        .map(|(id, row)| (id, row.current.elo))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        rows,
        BTreeMap::from([(1, 1540.0), (2, 1500.0), (3, 1480.0), (4, 1480.0)])
    );
}
