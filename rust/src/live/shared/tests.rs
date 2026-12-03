use super::*;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

#[tokio::test]
async fn live_refresh_releases_the_lock_after_both_publications() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cache = Memcached::for_loopback_test(listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for key in ["test-live", "test-live:stale"] {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut header = String::new();
            stream.read_line(&mut header).await.unwrap();
            let fields: Vec<_> = header.split_ascii_whitespace().collect();
            assert_eq!(&fields[..3], &["set", key, "1"]);
            let size = fields[4].parse::<usize>().unwrap();
            let mut body = vec![0; size + 2];
            stream.read_exact(&mut body).await.unwrap();
            stream.get_mut().write_all(b"STORED\r\n").await.unwrap();
        }
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        assert_eq!(line, "delete test-live:lock\r\n");
        stream.get_mut().write_all(b"DELETED\r\n").await.unwrap();
    });
    let payload = Payload {
        season: "2025".to_owned(),
        boards: serde_json::json!({}),
        active_sources: Vec::new(),
    };
    publish_and_unlock(&cache, "test-live", Some(&payload)).await;
    server.await.unwrap();
}
