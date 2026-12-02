use super::place_display;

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
