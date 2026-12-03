use super::*;
use crate::cache::Memcached;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

#[tokio::test]
async fn retries_pending_invalidation_before_reusing_shared_dashboard_data() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut state = AppState::new(pool.clone(), 2026).with_memcached(address);
    // The cache listener deliberately does not respond until after the failed invalidation.
    assert_eq!(invalidate(&state).await, None);
    let cache = Memcached::for_loopback_test(address);
    state.memcached = Some(cache.clone());
    let mut other_worker = AppState::new(pool, 2026);
    other_worker.memcached = Some(cache);
    let service = tokio::spawn(async move {
        let mut generation = 7;
        while let Ok((socket, _)) = listener.accept().await {
            let mut socket = BufReader::new(socket);
            let mut command = String::new();
            if socket.read_line(&mut command).await.is_err() {
                continue;
            }
            let reply = match command.split_whitespace().next() {
                Some("get") => format!("VALUE {NAMESPACE} 2 1\r\n{generation}\r\nEND\r\n"),
                Some("add") => "NOT_STORED\r\n".into(),
                Some("incr") => {
                    generation += 1;
                    format!("{generation}\r\n")
                }
                Some("touch") => "TOUCHED\r\n".into(),
                _ => continue,
            };
            let _ = socket.get_mut().write_all(reply.as_bytes()).await;
        }
    });
    assert_eq!(version(&other_worker).await, Some(7));
    assert_eq!(version(&state).await, Some(8));
    assert_eq!(version(&other_worker).await, Some(8));
    assert_eq!(version(&state).await, Some(8));
    service.abort();
}
