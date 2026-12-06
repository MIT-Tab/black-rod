use super::*;
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use serde_json::json;
use tokio::net::TcpListener;

#[tokio::test]
async fn exchanges_codes_with_apdaonline_legacy_token_responses() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let callback = format!("{base}{CALLBACK}");
    let routes = Router::new()
        .route(
            "/oauth/token",
            post(move |body: String| {
                let callback = callback.clone();
                async move {
                    let fields: std::collections::HashMap<_, _> =
                        url::form_urlencoded::parse(body.as_bytes())
                            .into_owned()
                            .collect();
                    for (key, expected) in [
                        ("client_id", "fixture-client"),
                        ("client_secret", "fixture-secret"),
                        ("grant_type", "authorization_code"),
                        ("code", "fixture-code"),
                        ("redirect_uri", callback.as_str()),
                    ] {
                        assert_eq!(fields.get(key).map(String::as_str), Some(expected));
                    }
                    Json(json!({"access_token": "fixture-access", "expires_in": 600}))
                }
            }),
        )
        .route(
            "/oauth/me",
            get(|| async {
                (
                    StatusCode::MOVED_PERMANENTLY,
                    [(header::LOCATION, "/oauth/me/")],
                )
            }),
        )
        .route(
            "/oauth/me/",
            get(|headers: HeaderMap| async move {
                assert_eq!(headers[header::AUTHORIZATION], "Bearer fixture-access");
                Json(json!({
                    "ID": 42,
                    "user_nicename": "fixture",
                    "user_email": "fixture@example.test",
                    "display_name": "Fixture Person",
                    "user_roles": ["private_side_viewer"]
                }))
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let provider = OAuth::new(
        "fixture-client".into(),
        "fixture-secret".into(),
        Some(base.clone()),
    )
    .unwrap();
    let url = provider.authorization_url(&base, "fixture-state");
    assert_eq!(
        url.query_pairs().find(|(key, _)| key == "scope").unwrap().1,
        ""
    );
    let (token, _, profile) = provider.profile(&base, "fixture-code").await.unwrap();
    assert_eq!(token.access_token, "fixture-access");
    assert_eq!(token.refresh_token, "");
    assert_eq!(token.expires_in, Some(600));
    assert_eq!(profile.uid().as_deref(), Some("42"));
    assert_eq!(profile.user_nicename, "fixture");
    assert_eq!(profile.user_email.as_deref(), Some("fixture@example.test"));
    assert_eq!(profile.display_name, "Fixture Person");
    assert!(profile.can_view_video());
    let mut unprivileged = profile;
    unprivileged.user_roles.clear();
    assert!(!unprivileged.can_view_video());
    server.abort();
}
