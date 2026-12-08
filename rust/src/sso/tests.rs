use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header},
};
use chrono::Utc;
use sqlx::{AnyPool, any::AnyPoolOptions};
use tower::ServiceExt;

use super::*;
use crate::{AppState, app, migrations};

async fn test_pool() -> AnyPool {
    sqlx::any::install_default_drivers();
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    migrations::migrate(&pool).await.unwrap();
    pool
}

fn sample_claims(uid: i64, roles: Vec<&str>, sid: &str, exp_offset: i64) -> Claims {
    let now = Utc::now().timestamp();
    Claims {
        v: 1,
        uid,
        login: format!("wpuser{uid}"),
        email: format!("wpuser{uid}@example.edu"),
        first: "Jane".to_owned(),
        last: "Doe".to_owned(),
        roles: roles.into_iter().map(str::to_owned).collect(),
        sid: sid.to_owned(),
        iat: now,
        exp: now + exp_offset,
    }
}

#[test]
fn cookie_signing_and_tamper_rejection() {
    let secret = b"0123456789abcdef0123456789abcdef";
    let now = Utc::now().timestamp();
    let claims = sample_claims(42, vec!["subscriber", "private_side_viewer"], "sid42", 3600);
    let cookie = sign_cookie_with_secret(secret, &claims).unwrap();

    let parsed = verify_cookie_with_secret(secret, &cookie, now).unwrap();
    assert_eq!(parsed.uid, 42);
    assert!(parsed.can_view_private_videos());

    // Tampered signature rejected
    let tampered = format!("{cookie}x");
    assert!(verify_cookie_with_secret(secret, &tampered, now).is_none());

    // Wrong secret rejected
    assert!(
        verify_cookie_with_secret(b"wrong-secret-0123456789abcdef0123", &cookie, now).is_none()
    );

    // Expired cookie rejected
    let expired = sample_claims(42, vec![], "sid42", -10);
    let expired_cookie = sign_cookie_with_secret(secret, &expired).unwrap();
    assert!(verify_cookie_with_secret(secret, &expired_cookie, now).is_none());
}

#[tokio::test]
async fn sso_auto_provisions_syncs_roles_and_honors_revocation() {
    let pool = test_pool().await;
    let secret = b"0123456789abcdef0123456789abcdef".to_vec();
    let sso = Sso::new(
        secret.clone(),
        "https://apda.online",
        Some(".apda.online".to_owned()),
    );

    // 1. First visit auto-provisions core_user + socialaccount_socialaccount
    let claims = sample_claims(
        777,
        vec!["subscriber", "private_side_viewer"],
        "sid777",
        3600,
    );
    let cookie = sign_cookie_with_secret(&secret, &claims).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("{COOKIE_NAME}={cookie}")).unwrap(),
    );

    let user = sso
        .resolve_user(&pool, &headers)
        .await
        .unwrap()
        .expect("should provision");
    assert!(user.is_authenticated);
    assert!(user.can_view_private_videos);
    let core_id = user.id.unwrap();

    let linked_uid: String = sqlx::query_scalar(
        "SELECT uid FROM socialaccount_socialaccount WHERE provider='apdaonline' AND user_id=$1",
    )
    .bind(core_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(linked_uid, "777");

    // 2. Role removal syncs can_view_private_videos -> false
    let claims2 = sample_claims(777, vec!["subscriber"], "sid777", 3600);
    let cookie2 = sign_cookie_with_secret(&secret, &claims2).unwrap();
    let mut headers2 = HeaderMap::new();
    headers2.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("{COOKIE_NAME}={cookie2}")).unwrap(),
    );
    let user2 = sso
        .resolve_user(&pool, &headers2)
        .await
        .unwrap()
        .expect("should resolve");
    assert_eq!(user2.id, Some(core_id));
    assert!(!user2.can_view_private_videos);

    // 3. Revocation immediately rejects the sid
    sso.revoke_sid("sid777").await;
    assert!(sso.resolve_user(&pool, &headers2).await.unwrap().is_none());
}

#[tokio::test]
async fn unified_login_redirect_and_revoke_endpoint() {
    let pool = test_pool().await;
    let secret = b"0123456789abcdef0123456789abcdef".to_vec();
    let sso = Sso::new(
        secret.clone(),
        "https://apda.online",
        Some(".apda.online".to_owned()),
    );
    let state = AppState::new(pool, 2026)
        .with_public_origin("https://results.apda.online")
        .unwrap()
        .with_sso(sso);
    let router = app(state);

    // GET /auth/login/?next=/core/tournaments/ redirects straight to WordPress SSO login
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/auth/login/?next=/core/tournaments/")
                .header(header::HOST, "results.apda.online")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FOUND);
    let loc = resp
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        loc.starts_with("https://apda.online/?apda_sso=login&redirect_to="),
        "got {loc}"
    );
    assert!(loc.contains("results.apda.online"), "got {loc}");

    // POST /accounts/sso/revoke/ rejects bad sig and accepts valid HMAC sig
    let bad = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/accounts/sso/revoke/")
                .header(header::HOST, "results.apda.online")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("sid=abc&ts=1700000000&sig=00"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::FORBIDDEN);

    let now = Utc::now().timestamp();
    let sig = sign_hex(&secret, &format!("revoke|{now}|sid-live"));
    let ok = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/accounts/sso/revoke/")
                .header(header::HOST, "results.apda.online")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("sid=sid-live&ts={now}&sig={sig}")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::NO_CONTENT);

    // Unified logout redirect builds signed WP logout URL & clears apda_sso cookie
    let sso_for_logout = Sso::new(
        secret.clone(),
        "https://apda.online",
        Some(".apda.online".to_owned()),
    );
    let claims = sample_claims(99, vec!["subscriber"], "sid99", 3600);
    let cookie = sign_cookie_with_secret(&secret, &claims).unwrap();
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("{COOKIE_NAME}={cookie}")).unwrap(),
    );
    let logout_resp =
        logout_redirect(&sso_for_logout, &h, "https://results.apda.online", "/").await;
    assert_eq!(logout_resp.status(), StatusCode::FOUND);
    let logout_loc = logout_resp
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        logout_loc.starts_with("https://apda.online/?apda_sso=logout&ts="),
        "got {logout_loc}"
    );
    assert!(logout_loc.contains("&sig="), "got {logout_loc}");
    assert!(sso_for_logout.is_revoked("sid99"));
    let cookies: Vec<&str> = logout_resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert!(cookies.iter().any(|c| c.starts_with("apda_sso=;")
        && c.contains("Domain=.apda.online")
        && c.contains("Max-Age=0")));
}

#[tokio::test]
async fn sso_backed_stored_session_supports_infinite_mode_without_sessionid_cookie() {
    let pool = test_pool().await;
    let secret = b"django-test-secret";
    let sso_key = session_key_for_sid("abcdef1234567890abcdef12").unwrap();
    assert_eq!(sso_key, "ssoabcdef1234567890abcdef12");

    // Works with NO sessionid cookie AND even with a stale/deleted sessionid cookie
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_static("sessionid=staleoldsessionkey12345"),
    );

    let mut stored =
        session::StoredSession::read_with_sso_key(&pool, &headers, secret, Some(sso_key.clone()))
            .await
            .unwrap()
            .expect("SSO users should get a lazy StoredSession");
    stored
        .set_string("immaculate_grid_practice", "board-v1")
        .unwrap();
    let refreshed = stored
        .refresh(&pool, secret)
        .await
        .unwrap()
        .expect("first SSO session insert should succeed");

    // Must NOT emit a sessionid cookie (stays strictly bound to apda_sso)
    let mut resp = StatusCode::OK.into_response();
    refreshed.set_cookie(&mut resp, true);
    assert!(resp.headers().get(header::SET_COOKIE).is_none());

    // Subsequent read sees the persisted value and updates it via optimistic concurrency
    let mut again =
        session::StoredSession::read_with_sso_key(&pool, &headers, secret, Some(sso_key.clone()))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        again.string("immaculate_grid_practice").as_deref(),
        Some("board-v1")
    );
    again
        .set_string("immaculate_grid_practice", "board-v2")
        .unwrap();
    again
        .refresh(&pool, secret)
        .await
        .unwrap()
        .expect("second SSO session update should succeed");

    let final_read =
        session::StoredSession::read_with_sso_key(&pool, &headers, secret, Some(sso_key))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        final_read.string("immaculate_grid_practice").as_deref(),
        Some("board-v2")
    );
}
