use super::*;

#[test]
fn uses_djangos_sqlite_spacing_and_ascii_json() {
    let value = serde_json::json!([{"name": "Été 🌌", "score": 42}]);
    assert_eq!(
        encode(&value).unwrap(),
        r#"[{"name": "\u00c9t\u00e9 \ud83c\udf0c", "score": 42}]"#
    );
}

#[test]
fn spaced_json_canonicalizes_numbers_like_python_dumps() {
    for raw in [
        r#"{"speaks":26.50,"tiny":0.000010000,"big":1E16,"zero":-0,"integer_value":4e0}"#,
        r#"{"tiny":1e-05,"zero":0,"speaks":26.5,"integer_value":4.0,"big":10000000000000000.0}"#,
    ] {
        let value: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(
            encode(&value).unwrap(),
            r#"{"big": 1e+16, "integer_value": 4.0, "speaks": 26.5, "tiny": 1e-05, "zero": 0}"#
        );
    }
}
