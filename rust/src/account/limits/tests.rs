use super::*;
use axum::body::Body;
use sqlx::any::{AnyPoolOptions, install_default_drivers};

#[tokio::test]
async fn fallback_buckets_expire_after_inactivity() {
    let limits = cache();
    assert_eq!(limits.policy().time_to_idle(), Some(MAX_ATTEMPT_WINDOW));
    assert_eq!(limits.policy().time_to_live(), None);
}

#[tokio::test]
async fn client_address_requires_a_matching_immediate_proxy() {
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .unwrap();
    let state = AppState::new(pool, 2026).with_trusted_proxy("127.0.0.1".parse().unwrap());
    let mut request = Request::builder()
        .header("x-forwarded-for", "198.51.100.1, 203.0.113.27")
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo("192.0.2.5:1234".parse::<SocketAddr>().unwrap()));
    assert_eq!(ip(&state, &request), "ip:192.0.2.5");
    request
        .extensions_mut()
        .insert(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    assert_eq!(ip(&state, &request), "ip:203.0.113.27");
    request
        .headers_mut()
        .insert("x-forwarded-for", "198.51.100.1, invalid".parse().unwrap());
    assert_eq!(ip(&state, &request), "ip:127.0.0.1");
}
