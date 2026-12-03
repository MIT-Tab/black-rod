use super::csv_rows;

#[test]
fn csv_counts_empty_records_but_not_line_breaks_inside_quotes() {
    for newline in ["\n", "\r\n", "\r"] {
        let input = format!(
            "Motion{newline}{newline}\"First{newline}motion\"{newline}{newline}Last{newline}"
        );
        let rows = csv_rows(input.as_bytes()).unwrap();
        assert_eq!(rows.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1, 3, 5]);
        assert_eq!(rows[1].1[0], format!("First{newline}motion"));
    }
    assert!(csv_rows(b"").unwrap().is_empty());
    assert_eq!(csv_rows(b"\r\n").unwrap(), [(1, vec![])]);
    assert_eq!(
        csv_rows(b"\r\nMotion\r\nExample").unwrap(),
        [
            (1, vec![]),
            (2, vec!["Motion".to_owned()]),
            (3, vec!["Example".to_owned()])
        ]
    );
}
