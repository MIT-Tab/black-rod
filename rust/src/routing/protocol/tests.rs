use super::limit;

#[test]
fn caps_large_valid_limits_and_rejects_invalid_integer_syntax() {
    assert_eq!(limit("limit=1&limit=%2B1_0"), Some(10));
    assert_eq!(limit("limit=%D9%A2"), Some(2));
    assert_eq!(limit("limit=999999999999999999999"), Some(200));
    assert_eq!(limit(&format!("limit={}", "9".repeat(4301))), None);
    for invalid in ["_1", "1_", "1__0", "-1", "0", "2.1", "%C2%B2"] {
        assert_eq!(limit(&format!("limit={invalid}")), None);
    }
}
