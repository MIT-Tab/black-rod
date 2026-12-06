use super::*;

#[test]
fn each_admin_format_preserves_headers_and_cell_data() {
    let headers = ["id", "name", "short_name", "season"]
        .map(str::to_owned)
        .to_vec();
    let rows = vec![
        vec![
            json!(42),
            json!("Équipe A & B"),
            json!("A, B"),
            json!("2026"),
        ],
        vec![
            json!(43),
            json!("Line 1\nLine 2"),
            json!("<example>"),
            json!("2004"),
        ],
    ];
    for format in ["csv", "xls", "xlsx", "tsv", "ods", "json", "yaml", "html"] {
        let data = write(format, &headers, &rows)
            .unwrap_or_else(|error| panic!("{format} export: {error}"));
        let observed = read(format, Cursor::new(&data))
            .unwrap_or_else(|error| panic!("{format} import: {error}"));
        let observed = observed
            .iter()
            .map(|row| {
                headers
                    .iter()
                    .map(|header| text(&row[header]))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let expected = rows
            .iter()
            .map(|row| row.iter().map(text).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert_eq!(expected, observed, "{format}");
    }
}

#[test]
fn imports_preserve_blank_values_and_reject_oversized_rows() {
    let input = b"id,name,included_in_oty\r\n1,First School,1\r\n,New School,0\r\n";
    let parsed = read("csv", Cursor::new(input)).unwrap();
    assert_eq!(parsed[0]["id"], json!("1"));
    assert_eq!(parsed[1]["id"], json!(""));
    assert_eq!(parsed[1]["included_in_oty"], json!("0"));
    assert!(read("tsv", Cursor::new(b"id\tname\n1\tSchool\tUnexpected")).is_err());
    assert!(read("json", Cursor::new(b"{}")).is_err());
}
