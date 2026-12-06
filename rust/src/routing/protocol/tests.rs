use axum::http::{HeaderMap, HeaderValue, header};

use super::{accepts_gzip, cacheable_public_html_path, limit};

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

#[test]
fn gzip_negotiation_respects_q_values() {
    let headers = |val: &str| {
        let mut map = HeaderMap::new();
        map.insert(header::ACCEPT_ENCODING, HeaderValue::from_str(val).unwrap());
        map
    };
    assert!(accepts_gzip(&headers("gzip")));
    assert!(accepts_gzip(&headers("br, gzip, deflate")));
    assert!(accepts_gzip(&headers("gzip;q=0.5")));
    assert!(!accepts_gzip(&headers("gzip;q=0")));
    assert!(!accepts_gzip(&headers("br, deflate")));
    assert!(!accepts_gzip(&HeaderMap::new()));
}

#[test]
fn public_html_cache_allowlist_excludes_mutations_and_private_paths() {
    for allowed in [
        "/core/debaters/627",
        "/core/schools/7",
        "/core/teams/3250",
        "/core/tournaments/1188",
        "/core/debaters/",
        "/core/schools/",
        "/core/tournaments/",
        "/core/videos/12",
        "/core/motions/",
        "/core/resources/",
        "/DOTY",
        "/stats/",
        "/games/",
    ] {
        assert!(
            cacheable_public_html_path(allowed),
            "{allowed} should be cacheable"
        );
    }
    for blocked in [
        "/",
        "/auth/login/",
        "/accounts/login/",
        "/admin/",
        "/core/debaters/627/edit",
        "/core/debaters/create",
        "/core/videos/random",
        "/core/motions/random",
        "/core/resources/my-resources",
        "/core/tournaments/1188/tab-cards/",
        "/core/tournaments/1188/data-entry",
        "/core/debaters/autocomplete",
        "/api/schools/",
    ] {
        assert!(
            !cacheable_public_html_path(blocked),
            "{blocked} must not be cached"
        );
    }
}
