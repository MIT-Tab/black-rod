use super::*;

#[test]
fn team_awards_boundaries_and_ghost_places() {
    for (teams, place, ghost, expected) in [
        (6, 1, false, 0.0),
        (7, 1, false, 0.0),
        (8, 1, false, 8.0),
        (10, 1, false, 8.0),
        (10, 2, false, 4.0),
        (10, 3, false, 0.0),
        (15, 2, false, 4.0),
        (16, 1, false, 12.0),
        (24, 1, false, 13.0),
        (24, 2, false, 9.0),
        (24, 3, false, 3.75),
        (24, 5, false, 0.5),
        (24, 5, true, 3.75),
        (24, 9, true, 0.5),
        (40, 99, false, 0.0),
        (71, 1, false, 18.0),
        (72, 1, false, 19.0),
        (79, 2, false, 15.0),
        (80, 1, false, 20.0),
        (80, 2, false, 16.0),
        (80, 5, false, 4.0),
        (80, 5, true, 9.0),
        (72, 9, false, 0.75),
        (72, 9, true, 3.5),
        (72, 17, false, 0.0),
        (72, 33, true, 0.75),
        (75, 1, false, 19.0),
        (75, 5, false, 3.5),
        (75, 10, false, 0.75),
        (71, 5, true, 7.5),
        (71, 5, false, 3.0),
        (80, -1, true, 0.0),
        (80, 6, false, 4.0),
        (80, 10, false, 1.5),
    ] {
        assert_eq!(
            team_points_for_size(teams, place, ghost),
            expected,
            "{teams} {place} {ghost}"
        );
    }
}

#[test]
fn oty_guide_team_table_matches_team_points() {
    let mut rows = 0;
    for line in crate::OTY_GUIDE
        .lines()
        .filter(|line| line.starts_with('|'))
    {
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        let Some((low, high)) = guide_team_range(cells[0]) else {
            continue;
        };
        let values: Vec<f64> = cells[1..]
            .iter()
            .map(|cell| cell.parse().unwrap_or_else(|_| panic!("{line}")))
            .collect();
        assert_eq!(values.len(), 5, "{line}");
        rows += 1;
        for teams in low..=high {
            for (places, expected) in [
                (1..=1, values[0]),
                (2..=2, values[1]),
                (3..=4, values[2]),
                (5..=8, values[3]),
                (9..=16, values[4]),
            ] {
                for place in places {
                    assert_eq!(
                        team_points_for_size(teams, place, false),
                        expected,
                        "{teams} teams, place {place}: {line}"
                    );
                }
            }
            assert_eq!(team_points_for_size(teams, 17, false), 0.0, "{teams}");
        }
    }
    assert_eq!(rows, 10);
}

fn guide_team_range(cell: &str) -> Option<(i64, i64)> {
    if let Some(low) = cell.strip_suffix('+') {
        let low = low.parse().ok()?;
        return Some((low, low + 120));
    }
    let (low, high) = cell.split_once('–')?;
    Some((low.parse().ok()?, high.parse().ok()?))
}

#[test]
fn speaker_awards_preserve_place_arithmetic() {
    for (teams, place, expected) in [
        (6, 1, 0.0),
        (7, 1, 0.0),
        (8, 1, 8.0),
        (10, 1, 8.0),
        (10, 3, 3.0),
        (16, 2, 9.5),
        (24, 1, 13.0),
        (24, 2, 10.5),
        (40, 99, 0.0),
        (79, 1, 19.0),
        (80, 1, 20.0),
        (80, 3, 15.0),
        (80, 5, 10.0),
        (80, 10, 0.0),
        (8, 0, 10.5),
    ] {
        assert_eq!(speaker_points_for_size(teams, place), expected);
    }
}

#[test]
fn novice_awards_increase_with_field_size_and_cap_at_twenty() {
    for (novices, place, expected) in [
        (5, 1, 10.0),
        (5, 2, 7.5),
        (20, 1, 12.0),
        (60, 1, 17.0),
        (60, 4, 9.5),
        (96, 1, 20.0),
        (96, 10, 0.0),
    ] {
        assert_eq!(
            novice_points_for_size(novices, place),
            expected,
            "{novices} {place}"
        );
    }
}

#[test]
fn online_qualification_points_drop_at_the_award_boundaries() {
    for (place, expected) in [
        (1, 12.5),
        (2, 10.0),
        (3, 7.5),
        (4, 7.5),
        (5, 5.0),
        (8, 5.0),
        (9, 2.5),
        (16, 2.5),
        (17, 1.25),
        (32, 1.25),
        (33, 0.0),
    ] {
        assert_eq!(online_points(place), expected, "{place}");
    }
}
