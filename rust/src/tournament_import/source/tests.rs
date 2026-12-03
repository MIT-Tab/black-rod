use std::sync::RwLock;

use super::*;

use axum::{Json, Router, extract::Path, routing::get};
use ring::rand::{SecureRandom, SystemRandom};
use tokio::net::TcpListener;

#[tokio::test]
async fn import_snapshot_validates_the_source_response_and_times_out() {
    let app = Router::new().route(
        "/{scenario}/api/import-results",
        get(|Path(scenario): Path<String>| async move {
            match scenario.as_str() {
                "forbidden" => (StatusCode::FORBIDDEN, "forbidden").into_response(),
                "empty" => "   ".into_response(),
                "timeout" => {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    StatusCode::OK.into_response()
                }
                "valid" => {
                    let mut data = json!({
                        "schema_version":1,
                        "tournament":{"name":"City Invitational"},
                        "import_ready":false,
                        "debater_counts":{"teams":24,"novice":12,"varsity":36}
                    });
                    for key in RESULT_KEYS {
                        data[key] = json!([]);
                    }
                    Json(data).into_response()
                }
                _ => unreachable!("unexpected fixture request {scenario}"),
            }
        }),
    );
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let (url, snapshot) = fetch_payload(&client, &format!("  {base}/valid/ "))
        .await
        .unwrap();
    assert_eq!(url, format!("{base}/valid"));
    assert_eq!(snapshot["source_url"], url);
    assert_eq!(snapshot["tournament"]["name"], "City Invitational");
    assert_eq!(
        snapshot["debater_counts"],
        json!({"teams":24,"novice":12,"varsity":36})
    );
    for (scenario, expected) in [
        ("forbidden", "The tournament import source is unavailable."),
        ("empty", "Unsupported tournament import snapshot"),
        ("timeout", "The tournament import source is unavailable."),
    ] {
        let actual = fetch_payload(&client, &format!("{base}/{scenario}")).await;
        assert!(matches!(actual, Err(Error::Invalid(message)) if message == expected));
    }
    server.abort();
}

#[tokio::test]
async fn source_refresh_retains_snapshots_until_confirmed_disappearance_expires() {
    #[derive(Clone, Copy)]
    enum DirectoryState {
        Listed,
        Unavailable,
        Removed,
        Relisted,
    }

    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect("sqlite::memory:").await.unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let phase = Arc::new(RwLock::new(DirectoryState::Listed));
    let directory = {
        let url = url.clone();
        let phase = phase.clone();
        move || async move {
            match *phase.read().unwrap() {
                DirectoryState::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null)),
                DirectoryState::Removed => (StatusCode::OK, Json(json!({"tournaments":[]}))),
                _ => (StatusCode::OK, Json(json!({"tournaments":[{"url":url}]}))),
            }
        }
    };
    let source = {
        let phase = phase.clone();
        move || async move {
            let (count, name, rounds) = match *phase.read().unwrap() {
                DirectoryState::Listed => (32, "Retained Open", json!([{"import_key":"initial"}])),
                DirectoryState::Relisted => {
                    (64, "Revised Open", json!([{"import_key":"corrected"}]))
                }
                _ => return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null)),
            };
            let mut snapshot = json!({"schema_version":1,"import_ready":true,
                    "tournament":{"name":name},"debater_counts":{"teams":count},"bundle":{"rounds":rounds}});
            for name in RESULT_KEYS {
                snapshot[name] = json!([]);
            }
            (StatusCode::OK, Json(snapshot))
        }
    };
    let app = Router::new()
        .route("/directory", get(directory))
        .route("/api/import-results", get(source));
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let state = AppState::new(pool, 2026)
        .with_live(crate::Live::new(Some(format!("{url}/directory")), Vec::new()).unwrap());
    let id = key(&url);

    assert_eq!(refresh(&state).await.unwrap(), 1);
    assert_eq!(index(&state).await[&id].missing_since, None);
    *phase.write().unwrap() = DirectoryState::Unavailable;
    assert_eq!(refresh(&state).await.unwrap(), 1);
    assert_eq!(index(&state).await[&id].missing_since, None);
    let before = fresh_or_cached(&state, &url).await.unwrap();
    assert_eq!(before["debater_counts"]["teams"], 32);

    *phase.write().unwrap() = DirectoryState::Removed;
    assert_eq!(refresh(&state).await.unwrap(), 1);
    let missing_since = index(&state).await[&id].missing_since.unwrap();
    assert_eq!(refresh(&state).await.unwrap(), 1);
    assert_eq!(index(&state).await[&id].missing_since, Some(missing_since));
    assert_eq!(fresh_or_cached(&state, &url).await.unwrap(), before);
    let (mut row, data) = state.import_cache.sources.get(&id).await.unwrap();
    row.missing_since = Some(missing_since - RETENTION - 1.0);
    state
        .import_cache
        .sources
        .insert(id.clone(), (row, data))
        .await;
    assert!(!index(&state).await.contains_key(&id));
    assert!(fresh_or_cached(&state, &url).await.is_err());

    *phase.write().unwrap() = DirectoryState::Relisted;
    assert_eq!(refresh(&state).await.unwrap(), 1);
    assert_eq!(index(&state).await[&id].missing_since, None);
    *phase.write().unwrap() = DirectoryState::Unavailable;
    let recovered = fresh_or_cached(&state, &url).await.unwrap();
    let mut expected = (*before).clone();
    expected["debater_counts"]["teams"] = json!(64);
    expected["tournament"]["name"] = json!("Revised Open");
    expected["bundle"]["rounds"] = json!([{"import_key":"corrected"}]);
    assert_eq!(*recovered, expected);
    server.abort();
}

#[tokio::test]
async fn cached_reviews_are_immutable_scoped_and_reject_incomplete_chunks() {
    let Ok(address) = std::env::var("BLACK_ROD_TEST_MEMCACHED_ADDR") else {
        return;
    };
    let address: std::net::SocketAddr = address.parse().unwrap();
    assert!(address.ip().is_loopback());
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect("sqlite::memory:").await.unwrap();
    let writer = AppState::new(pool.clone(), 2026).with_memcached(address);
    let reader = AppState::new(pool, 2026).with_memcached(address);
    let mut bytes = vec![0; 320_000];
    SystemRandom::new().fill(&mut bytes).unwrap();
    let before =
        Arc::new(json!({"tournament":{"name":"Frozen Open"},"export_data":hex::encode(bytes)}));
    let first = save_review(&writer, 101, 201, before.clone())
        .await
        .unwrap();
    let after = Arc::new(json!({"tournament":{"name":"Updated Open"}}));
    let second = save_review(&writer, 101, 201, after.clone()).await.unwrap();
    assert_ne!(first, second);
    let frozen = load_review(&reader, &first, 101, 201).await.unwrap();
    assert!(
        frozen == before,
        "opening a new review should preserve the original export"
    );
    assert_eq!(
        load_review(&reader, &second, 101, 201).await.unwrap(),
        after
    );
    assert!(load_review(&reader, &first, 102, 201).await.is_err());
    assert!(load_review(&reader, &first, 101, 202).await.is_err());

    let cache = Memcached::new(address);
    let key = format!("mittab-review:{first}");
    let (flags, index) = cache.read_raw(&django_key(&key)).await.unwrap();
    assert_eq!(flags, 1);
    let (parts, event, actor): (Vec<String>, i64, i64) =
        serde_pickle::from_slice(&index, Default::default()).unwrap();
    assert_eq!((event, actor), (101, 201));
    assert!(parts.len() > 1);
    cache.delete_raw(&django_key(&parts[1])).await;
    assert!(load_review(&reader, &first, 101, 201).await.is_err());
    assert_eq!(
        load_review(&reader, &second, 101, 201).await.unwrap(),
        after
    );

    discard(&cache, &parts).await;
    discard(
        &cache,
        &[
            key,
            format!("mittab-review:{second}"),
            format!("mittab-review:{second}:0"),
        ],
    )
    .await;
}
