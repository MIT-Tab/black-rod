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

#[tokio::test]
async fn simultaneous_page_misses_share_only_cacheable_html() {
    use axum::{Router, body::Body, http::Request, middleware, response::Html, routing::get};
    use http_body_util::BodyExt;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tower::ServiceExt;

    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .unwrap();
    let state = crate::AppState::new(pool, 2026);
    let renders = Arc::new(AtomicUsize::new(0));
    let count = renders.clone();
    let router = Router::new()
        .route(
            "/games/",
            get(move || {
                let count = count.clone();
                async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    tokio::task::yield_now().await;
                    Html("shared")
                }
            }),
        )
        .route(
            "/stats/",
            get(|headers: HeaderMap| async move {
                tokio::task::yield_now().await;
                (
                    [(header::SET_COOKIE, "private=1")],
                    Html(headers["x-test"].to_str().unwrap().to_owned()),
                )
            }),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            super::public_page_cache,
        ));
    let fetch = |path: &'static str, tag: &'static str| {
        let app = router.clone();
        async move {
            let request = Request::get(path)
                .header("x-test", tag)
                .body(Body::empty())
                .unwrap();
            let response = app.oneshot(request).await.unwrap();
            response.into_body().collect().await.unwrap().to_bytes()
        }
    };
    let (a, b) = tokio::join!(fetch("/games/", "a"), fetch("/games/", "b"));
    assert_eq!(a, "shared");
    assert_eq!(b, a);
    assert_eq!(renders.load(Ordering::SeqCst), 1);
    state.invalidate_page_html();
    assert_eq!(fetch("/games/", "c").await, "shared");
    assert_eq!(renders.load(Ordering::SeqCst), 2);
    let (a, b) = tokio::join!(fetch("/stats/", "a"), fetch("/stats/", "b"));
    assert_eq!(a, "a");
    assert_eq!(b, "b");
}

#[tokio::test]
async fn playing_and_signing_in_keep_public_pages_cached() {
    use axum::{
        Router,
        body::Body,
        http::{Method, Request, StatusCode},
        middleware,
        response::Html,
        routing::get,
    };
    use tower::ServiceExt;

    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .unwrap();
    let state = crate::AppState::new(pool, 2026);
    let app = Router::new()
        .route("/games/", get(|| async { Html("page") }))
        .fallback(|| async { StatusCode::NO_CONTENT })
        .layer(middleware::from_fn_with_state(
            state.clone(),
            super::public_page_cache,
        ));
    let send = async |method: Method, path: &str| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        matches!(response.extensions().get(), Some(crate::CacheStatus::Hit))
    };
    send(Method::GET, "/games/").await;
    for path in [
        "/auth/login/",
        "/auth/logout/",
        "/admin/logout/",
        "/immaculate-grid/guess/",
        "/immaculate-grid/infinite/",
        "/immaculate-grid/infinite/1v1/abc/",
    ] {
        send(Method::POST, path).await;
        assert!(
            send(Method::GET, "/games/").await,
            "{path} cleared the page"
        );
    }
    for path in [
        "/core/debaters/1/edit",
        "/core/tournaments/1/import/",
        "/admin/core/school/1/change/",
        "/accounts/signup/",
        "/immaculate-grid",
    ] {
        send(Method::POST, path).await;
        assert!(!send(Method::GET, "/games/").await, "{path} kept the page");
    }
}
