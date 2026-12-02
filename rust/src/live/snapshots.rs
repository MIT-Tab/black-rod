use std::{
    collections::HashMap,
    io::{self, Write},
};

use flate2::write::ZlibDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::task::JoinSet;

use crate::cache::Memcached;

pub(crate) const INDEX: &str = ":1:mittab-import:index:v1";
pub(crate) const RETENTION: f64 = 7.0 * 24.0 * 3600.0;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Source {
    pub(crate) url: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) updated_at: Option<String>,
    pub(crate) missing_since: Option<f64>,
    pub(crate) chunks: Vec<String>,
}

pub(crate) async fn source_index(cache: &Memcached) -> io::Result<HashMap<String, Source>> {
    let Some((flags, data)) = cache.read_raw_checked(INDEX).await? else {
        return Ok(HashMap::new());
    };
    if flags != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid snapshot index flags",
        ));
    }
    let mut index = serde_pickle::from_slice::<HashMap<String, Source>>(&data, Default::default())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid snapshot index"))?;
    let now = chrono::Utc::now().timestamp() as f64;
    index.retain(|_, source| {
        source
            .missing_since
            .is_none_or(|date| now - date < RETENTION)
    });
    Ok(index)
}

pub(super) async fn missing(
    cache: &Memcached,
    active: &HashMap<String, Value>,
) -> HashMap<String, Value> {
    let mut sources = source_index(cache)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, source)| !active.contains_key(&source.url));
    let mut waiting = JoinSet::new();
    let load = |waiting: &mut JoinSet<_>, (key, source): (String, Source)| {
        let cache = cache.clone();
        waiting.spawn(async move {
            let response = cached_source(&cache, &key, &source.chunks).await;
            response.and_then(|mut value| {
                let payload = value.as_object_mut()?;
                payload.remove("bundle");
                payload.remove("new_debater_data");
                payload.insert("_cached_only".into(), Value::Bool(true));
                Some((source.url, value))
            })
        });
    };
    for source in sources.by_ref().take(8) {
        load(&mut waiting, source);
    }
    let mut result = HashMap::new();
    // Each cache read has its own deadline. Unlike remote requests, retained
    // snapshots must all be attempted before publishing the rebuilt standings.
    while let Some(value) = waiting.join_next().await {
        if let Ok(Some((url, payload))) = value {
            result.insert(url, payload);
        }
        if let Some(source) = sources.next() {
            load(&mut waiting, source);
        }
    }
    result
}

pub(crate) async fn cached_source(
    cache: &Memcached,
    key: &str,
    chunks: &[String],
) -> Option<Value> {
    let prefix = format!("mittab-import:{key}:");
    if !chunks.iter().all(|chunk| chunk.starts_with(&prefix)) {
        return None;
    }
    let keys = chunks
        .iter()
        .map(|chunk| format!(":1:{chunk}"))
        .collect::<Vec<_>>();
    let compressed = cache.read_many_bytes(&keys).await.ok()?;
    tokio::task::spawn_blocking(move || {
        let mut decoder = ZlibDecoder::new(Vec::new());
        for chunk in compressed {
            decoder.write_all(&chunk).ok()?;
        }
        let decoded = decoder.finish().ok()?;
        serde_json::from_slice(&decoded).ok()
    })
    .await
    .ok()?
}

#[cfg(test)]
mod tests;
