use flate2::{Compression, write::ZlibEncoder};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

use super::*;

async fn serve_get(listener: &TcpListener, records: &[(String, u32, &[u8])]) {
    let (connection, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(connection);
    let mut command = String::new();
    reader.read_line(&mut command).await.unwrap();
    let requested = records
        .iter()
        .map(|(key, _, _)| key.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(command, format!("get {requested}\r\n"));
    let stream = reader.get_mut();
    for (key, flags, data) in records.iter().rev() {
        stream
            .write_all(format!("VALUE {key} {flags} {}\r\n", data.len()).as_bytes())
            .await
            .unwrap();
        stream.write_all(data).await.unwrap();
        stream.write_all(b"\r\n").await.unwrap();
    }
    stream.write_all(b"END\r\n").await.unwrap();
}

#[tokio::test]
async fn fetches_all_retained_chunks_together_in_manifest_order() {
    let chunks: Vec<_> = (0..180)
        .map(|number| format!("mittab-import:fixture:generation:{number}"))
        .collect();
    let sources = HashMap::from([(
        "fixture",
        Source {
            url: "http://fixture.example".into(),
            name: "Fixture Tournament".into(),
            updated_at: None,
            missing_since: None,
            chunks: chunks.clone(),
        },
    )]);
    let index = serde_pickle::to_vec(&sources, Default::default()).unwrap();
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(br#"{"tournament":{"name":"Fixture Tournament"}}"#)
        .unwrap();
    let compressed = encoder.finish().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cache = Memcached::for_loopback_test(listener.local_addr().unwrap());
    let fixture = tokio::spawn(async move {
        let indexed = chunks
            .iter()
            .enumerate()
            .map(|(part, key)| {
                let length = compressed.len();
                (
                    format!(":1:{key}"),
                    0,
                    &compressed[part * length / chunks.len()..(part + 1) * length / chunks.len()],
                )
            })
            .collect::<Vec<_>>();
        serve_get(&listener, &[(INDEX.to_owned(), 1, index.as_slice())]).await;
        serve_get(&listener, &indexed).await;
    });
    let result = missing(&cache, &HashMap::new()).await;
    assert_eq!(result["http://fixture.example"]["_cached_only"], true);
    fixture.await.unwrap();
}

#[tokio::test]
async fn reads_python_cache_index_and_reassembles_compressed_chunks() {
    // Protocol 5 pickle produced by the Django cache's Python serializer.
    let index = hex::decode(concat!(
        "800595de000000000000007d948c0766697874757265947d94288c0375726c948c16687474703a2f2f6669",
        "78747572652e6578616d706c65948c046e616d65948c124669787475726520546f75726e616d656e74948c",
        "0a757064617465645f6174948c19323032352d30312d30315430303a30303a30302b30303a3030948c0d6d",
        "697373696e675f73696e6365944e8c066368756e6b73945d94288c226d69747461622d696d706f72743a66",
        "6978747572653a67656e65726174696f6e3a30948c226d69747461622d696d706f72743a66697874757265",
        "3a67656e65726174696f6e3a35946575732e",
    ))
    .unwrap();
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(
            br#"{"tournament":{"name":"Fixture Tournament"},"bundle":{},"new_debater_data":[]}"#,
        )
        .unwrap();
    let compressed = encoder.finish().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cache = Memcached::for_loopback_test(listener.local_addr().unwrap());
    let fixture = tokio::spawn(async move {
        serve_get(&listener, &[(INDEX.to_owned(), 1, index.as_slice())]).await;
        serve_get(
            &listener,
            &[
                (
                    ":1:mittab-import:fixture:generation:0".to_owned(),
                    0,
                    &compressed[..5],
                ),
                (
                    ":1:mittab-import:fixture:generation:5".to_owned(),
                    0,
                    &compressed[5..],
                ),
            ],
        )
        .await;
    });
    let result = missing(&cache, &HashMap::new()).await;
    assert_eq!(
        result.get("http://fixture.example"),
        Some(&json!({
            "tournament":{"name":"Fixture Tournament"}, "_cached_only":true,
        }))
    );
    fixture.await.unwrap();
}
