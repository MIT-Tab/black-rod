use super::*;

#[test]
fn remember_accepts_django_checkbox_values() {
    for value in [None, Some(""), Some("0"), Some("false"), Some("FALSE")] {
        assert!(!remember_choice(value));
    }
    assert!(remember_choice(Some("on")));
}

#[test]
fn cookie_builder_preserves_session_and_csrf_attributes() {
    let mut response = StatusCode::OK.into_response();
    set_cookie(&mut response, "sessionid", "session123", None, true, true);
    set_cookie(
        &mut response,
        "csrftoken",
        "csrf123",
        Some(CSRF_AGE),
        true,
        false,
    );
    let mut cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| Cookie::parse(value.to_str().unwrap()).unwrap());
    let session = cookies.next().unwrap();
    assert_eq!(session.name_value(), ("sessionid", "session123"));
    assert_eq!(session.secure(), Some(true));
    assert_eq!(session.http_only(), Some(true));
    assert_eq!(session.path(), Some("/"));
    assert_eq!(session.same_site(), Some(SameSite::Lax));
    assert_eq!(session.max_age(), None);
    assert_eq!(session.expires(), None);

    let csrf = cookies.next().unwrap();
    assert_eq!(csrf.name_value(), ("csrftoken", "csrf123"));
    assert_eq!(csrf.secure(), Some(true));
    assert_ne!(csrf.http_only(), Some(true));
    assert_eq!(csrf.path(), Some("/"));
    assert_eq!(csrf.same_site(), Some(SameSite::Lax));
    assert_eq!(csrf.max_age(), Some(Duration::seconds(i64::from(CSRF_AGE))));
    assert!(csrf.expires().is_some());
    assert!(cookies.next().is_none());
}

#[test]
fn csrf_token_round_trips_mask_without_leaking_secret() {
    let secret = "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
    let token = mask(secret).unwrap();
    assert_eq!(token.len(), 64);
    assert_eq!(unmask(&token).as_deref(), Some(secret));
    assert!(unmask(&format!("{token}!")).is_none());
}

#[tokio::test]
async fn form_fields_apply_djangos_field_count_to_both_encodings() {
    for (multipart, content_type) in [
        (false, "application/x-www-form-urlencoded"),
        (true, "multipart/form-data; boundary=parity-form"),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        for count in [MAX_FORM_FIELDS, MAX_FORM_FIELDS + 1] {
            let text = if multipart {
                let part =
                    "--parity-form\r\nContent-Disposition: form-data; name=field\r\n\r\nvalue\r\n";
                part.repeat(count) + "--parity-form--\r\n"
            } else {
                "field=value&"
                    .repeat(count)
                    .trim_end_matches('&')
                    .to_owned()
            };
            let result = form_fields(&headers, Body::from(text), 1_048_576).await;
            if count == MAX_FORM_FIELDS {
                assert_eq!(result.unwrap().len(), count);
            } else {
                assert_eq!(result, Err(StatusCode::BAD_REQUEST));
            }
        }
    }
}

#[test]
fn continuation_checks_normalized_origins() {
    for input in [
        "//other.test/example",
        "https://other.test",
        "/\\other.test",
        "javascript:alert(1)",
        "/p\nnext",
    ] {
        assert_eq!(safe_next(input, "https://results.test"), "");
    }
    assert_eq!(
        safe_next("/games/?next=1", "https://results.test"),
        "/games/?next=1"
    );
    assert_eq!(
        safe_next("https://results.test/games/", "https://results.test"),
        "https://results.test/games/"
    );
    for path in ["../games/", "games/?next=1", "?page=2", "#results"] {
        assert_eq!(safe_next(path, "https://results.test"), path);
    }
}
