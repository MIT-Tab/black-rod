use super::{place_display, tournament_place};

#[test]
fn placement_labels_match_the_archived_round_boundaries() {
    for (places, expected) in [
        (&[1][..], "1st"),
        (&[2], "2nd"),
        (&[3, 4], "Semi-Finalist"),
        (&[5, 8], "Quarter-Finalist"),
        (&[9, 16], "Octo-Finalist"),
        (&[17, 32], "Double Octo-Finalist"),
        (&[33, 64], "Quadruple Octo-Finalist"),
        (&[65], "Top 65"),
    ] {
        for &place in places {
            assert_eq!(place_display(place), expected, "{place}");
        }
    }
}

#[test]
fn early_seasons_give_a_rank_without_naming_a_round() {
    for (place, early, later) in [
        (1, "1st", "1st"),
        (4, "4th", "Semi-Finalist"),
        (12, "12th", "Octo-Finalist"),
        (22, "22nd", "Double Octo-Finalist"),
        (0, "", ""),
    ] {
        assert_eq!(tournament_place(place, "1995"), early, "{place}");
        assert_eq!(tournament_place(place, "1996"), later, "{place}");
    }
}
