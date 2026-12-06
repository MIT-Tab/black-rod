use super::pagination_numbers;

#[test]
fn admin_pagination_shows_short_ranges_and_keeps_links_beside_ellipses() {
    assert_eq!(
        pagination_numbers(1, 7).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6, 7]
    );
    assert_eq!(
        pagination_numbers(8, 20).collect::<Vec<_>>(),
        [1, 2, 5, 6, 7, 8, 9, 10, 11, 19, 20]
    );
    assert_eq!(
        pagination_numbers(14, 20).collect::<Vec<_>>(),
        [1, 2, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]
    );
}
