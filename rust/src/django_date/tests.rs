use super::*;

#[test]
fn numeric_dates_respect_djangos_year_width_and_century_boundary() {
    for (value, expected) in [
        ("2/14/26", "2026-02-14"),
        ("2/14/2026", "2026-02-14"),
        ("11/27/68", "2068-11-27"),
        ("11/27/69", "1969-11-27"),
    ] {
        assert_eq!(numeric(value).unwrap().to_string(), expected);
    }
    for value in ["2/14/2", "2/14/026", "26-2-14", "0000-02-14", "2/29/26"] {
        assert!(numeric(value).is_none(), "{value}");
    }
}
