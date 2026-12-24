use std::{
    collections::HashMap,
    sync::{Mutex, atomic::Ordering},
    time::Duration,
};

use super::*;
use crate::live::{
    RECENT,
    tests::{Source, earlier, is_earlier, site, wait_until},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};

type Items = Arc<Mutex<HashMap<String, (String, Vec<u8>)>>>;

async fn answer(stream: tokio::net::TcpStream, items: Items) -> Option<()> {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await.ok()?;
    let fields: Vec<_> = line.split_ascii_whitespace().collect();
    let reply = match *fields.first()? {
        "get" => {
            let found = items.lock().unwrap().get(fields[1]).cloned();
            let mut reply = Vec::new();
            if let Some((flags, body)) = found {
                reply = format!("VALUE {} {flags} {}\r\n", fields[1], body.len()).into_bytes();
                reply.extend(body);
                reply.extend(b"\r\n");
            }
            reply.extend(b"END\r\n");
            reply
        }
        "delete" => match items.lock().unwrap().remove(fields[1]) {
            Some(_) => b"DELETED\r\n".to_vec(),
            None => b"NOT_FOUND\r\n".to_vec(),
        },
        operation => {
            let mut body = vec![0; fields[4].parse::<usize>().ok()? + 2];
            stream.read_exact(&mut body).await.ok()?;
            body.truncate(body.len() - 2);
            let mut items = items.lock().unwrap();
            if operation == "add" && items.contains_key(fields[1]) {
                b"NOT_STORED\r\n".to_vec()
            } else {
                items.insert(fields[1].to_owned(), (fields[2].to_owned(), body));
                b"STORED\r\n".to_vec()
            }
        }
    };
    stream.get_mut().write_all(&reply).await.ok()
}

struct Site {
    state: AppState,
    live: Arc<Live>,
    source: Source,
    items: Items,
    server: JoinHandle<()>,
}

impl Drop for Site {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Site {
    async fn new() -> Self {
        let (mut state, live, source) = site().await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        state.memcached = Some(Memcached::for_loopback_test(listener.local_addr().unwrap()));
        let items = Items::default();
        let shared = items.clone();
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(answer(stream, shared.clone()));
            }
        });
        Self {
            state,
            live,
            source,
            items,
            server,
        }
    }

    fn cache(&self) -> &Memcached {
        self.state.memcached.as_ref().unwrap()
    }

    async fn page(&self) -> Arc<Payload> {
        timeout(
            Duration::from_secs(10),
            data(&self.live, &self.state, 2026, self.cache()),
        )
        .await
        .expect("the visitor should be answered")
        .unwrap()
    }

    // Leaves only the longer-lived copy, as when the current one expires.
    async fn expired(&self, payload: &[u8]) -> String {
        let key = active_key(self.cache(), 2026).await.unwrap();
        self.items
            .lock()
            .unwrap()
            .insert(format!("{key}:stale"), ("1".to_owned(), payload.to_vec()));
        key
    }

    async fn published(&self, key: &str) {
        let lock = format!("{key}:lock");
        wait_until(|| {
            let items = self.items.lock().unwrap();
            items.contains_key(key) && !items.contains_key(&lock)
        })
        .await;
    }
}

fn expired_payload() -> Vec<u8> {
    serialize(&earlier(FRESH + Duration::from_secs(1))).unwrap()
}

#[tokio::test]
async fn an_expired_shared_copy_is_served_during_one_background_refresh() {
    let site = Site::new().await;
    let key = site.expired(&expired_payload()).await;
    for _ in 0..3 {
        assert!(is_earlier(site.page().await));
        site.source.requested(1).await;
    }
    assert_eq!(site.source.requests.load(Ordering::SeqCst), 1);
    site.source.answers.add_permits(1);
    site.published(&key).await;
    assert!(!is_earlier(site.page().await));
    assert_eq!(site.source.requests.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_old_or_undated_shared_copy_waits_for_current_results() {
    let mut undated = expired_payload();
    let field = undated
        .windows(8)
        .position(|bytes| bytes == b"built_at")
        .unwrap();
    undated[field..field + 8].copy_from_slice(b"built_by");
    for payload in [serialize(&earlier(RECENT)).unwrap(), undated] {
        let site = Site::new().await;
        site.expired(&payload).await;
        site.source.answers.add_permits(1);
        assert!(!is_earlier(site.page().await));
    }
}

#[tokio::test]
async fn an_edit_discards_a_recent_copy_and_a_refresh_already_under_way() {
    let site = Site::new().await;
    site.expired(&expired_payload()).await;
    assert!(is_earlier(site.page().await));
    site.source.requested(1).await;
    invalidate(site.cache(), 2026).await;
    let (page, ()) = tokio::join!(site.page(), async {
        site.source.answers.add_permits(2);
    });
    assert!(!is_earlier(page));
    assert_eq!(site.source.requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_departed_visitor_still_publishes_and_releases_the_shared_lock() {
    let site = Site::new().await;
    let key = active_key(site.cache(), 2026).await.unwrap();
    tokio::select! {
        _ = data(&site.live, &site.state, 2026, site.cache()) => panic!("the source is held"),
        () = site.source.requested(1) => {}
    }
    site.source.answers.add_permits(1);
    site.published(&key).await;
}

#[tokio::test]
async fn visitors_without_memcached_share_only_a_rebuild_that_started_after_they_arrived() {
    let site = Site::new().await;
    site.server.abort();
    wait_until(|| site.server.is_finished()).await;
    site.source.answers.add_permits(100);
    let visits: Vec<_> = (0..8)
        .map(|_| {
            let (live, state) = (site.live.clone(), site.state.clone());
            tokio::spawn(async move {
                let cache = state.memcached.clone().unwrap();
                data(&live, &state, 2026, &cache).await.unwrap()
            })
        })
        .collect();
    for visit in visits {
        visit.await.unwrap();
    }
    let shared = site.source.requests.load(Ordering::SeqCst);
    assert!(shared < 8, "{shared} rebuilds for 8 visitors");
    site.page().await;
    assert_eq!(site.source.requests.load(Ordering::SeqCst), shared + 1);
}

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
        built_at: 0,
    };
    publish_and_unlock(&cache, "test-live", Some(&payload)).await;
    server.await.unwrap();
}
