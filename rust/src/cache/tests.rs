use super::*;
use tokio::net::TcpListener;

impl Memcached {
    pub(crate) fn for_loopback_test(address: SocketAddr) -> Self {
        // Loopback protocol tests allow time for other test threads to run.
        Self {
            address,
            timeout: Duration::from_secs(5),
        }
    }
}

#[tokio::test]
async fn checked_reads_distinguish_miss_from_protocol_and_transport_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cache = Memcached::for_loopback_test(listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for reply in [
            b"END\r\n".as_slice(),
            b"SERVER_ERROR unavailable\r\n",
            b"VALUE other 0 1\r\nx\r\nEND\r\n",
            b"VALUE index 1 3\r\nx",
        ] {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(socket);
            let mut command = String::new();
            stream.read_line(&mut command).await.unwrap();
            assert_eq!(command, "get index\r\n");
            stream.get_mut().write_all(reply).await.unwrap();
        }
    });
    assert!(cache.read_raw_checked("index").await.unwrap().is_none());
    for _ in 0..3 {
        assert!(cache.read_raw_checked("index").await.is_err());
    }
    server.await.unwrap();
}

#[tokio::test]
async fn checked_writes_distinguish_rejection_from_lost_acknowledgement() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cache = Memcached::for_loopback_test(listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for reply in [
            b"STORED\r\n".as_slice(),
            b"SERVER_ERROR object too large for cache\r\n",
            b"",
        ] {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(socket);
            let mut command = String::new();
            stream.read_line(&mut command).await.unwrap();
            assert_eq!(command, "set index 1 0 3\r\n");
            let mut payload = [0; 5];
            stream.read_exact(&mut payload).await.unwrap();
            assert_eq!(&payload, b"abc\r\n");
            stream.get_mut().write_all(reply).await.unwrap();
        }
    });
    assert!(
        cache
            .write_raw_checked("index", 1, b"abc", 0, true)
            .await
            .unwrap()
    );
    assert!(
        !cache
            .write_raw_checked("index", 1, b"abc", 0, true)
            .await
            .unwrap()
    );
    assert!(
        cache
            .write_raw_checked("index", 1, b"abc", 0, true)
            .await
            .is_err()
    );
    server.await.unwrap();
}

#[tokio::test]
async fn records_use_memcached_ascii_commands_and_keep_remaining_time() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let key = Memcached::key("directory", "https://results.test", ("school", 1));
    let server_key = key.clone();
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(socket);
        let mut header = String::new();
        stream.read_line(&mut header).await.unwrap();
        assert_eq!(header, format!("set {server_key} 0 300 10\r\n"));
        let mut body = [0; 12];
        stream.read_exact(&mut body).await.unwrap();
        assert_eq!(&body[8..], b"{}\r\n");
        stream.get_mut().write_all(b"STORED\r\n").await.unwrap();

        let (socket, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(socket);
        header.clear();
        stream.read_line(&mut header).await.unwrap();
        assert_eq!(header, format!("get {server_key}\r\n"));
        stream
            .get_mut()
            .write_all(format!("VALUE {server_key} 0 10\r\n").as_bytes())
            .await
            .unwrap();
        stream.get_mut().write_all(&body).await.unwrap();
        stream.get_mut().write_all(b"END\r\n").await.unwrap();
    });
    let cache = Memcached::for_loopback_test(address);
    cache
        .set(&key, &Bytes::from_static(b"{}"), Duration::from_secs(300))
        .await;
    let body = cache.get(&key).await.unwrap();
    assert_eq!(body.bytes, "{}");
    assert!(body.lifetime > Duration::from_secs(298));
    assert!(body.lifetime <= Duration::from_secs(300));
    task.await.unwrap();
}
