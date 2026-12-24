use std::{sync::Arc, time::Instant};

use serde_pickle::{HashableValue, Value as Pickle};
use tokio::sync::OwnedMutexGuard;

use super::{FRESH, Live, Payload, STALE};
use crate::{
    ApiError, AppState,
    cache::{Memcached, python_value},
    diagnostics,
};

const LOCK_SECONDS: u32 = 60;

fn key(season: i32) -> String {
    format!(":1:live-standings:v5:{season}")
}

async fn active_key(cache: &Memcached, season: i32) -> Option<String> {
    let key = key(season);
    let generation = cache.generation(&format!("{key}:generation")).await?;
    Some(format!("{key}:{}", generation.simple()))
}

async fn load(cache: &Memcached, key: &str) -> Option<Arc<Payload>> {
    let (1, bytes) = cache.read_raw(key).await? else {
        return None;
    };
    serde_pickle::from_slice(&bytes, Default::default())
        .ok()
        .map(Arc::new)
}

fn serialize(payload: &Payload) -> Result<Vec<u8>, serde_pickle::Error> {
    let fields = [
        ("season", Pickle::String(payload.season.clone())),
        ("boards", python_value(&payload.boards)),
        (
            "active_sources",
            Pickle::List(
                payload
                    .active_sources
                    .iter()
                    .cloned()
                    .map(Pickle::String)
                    .collect(),
            ),
        ),
        ("built_at", Pickle::I64(payload.built_at as i64)),
    ];
    let value = Pickle::Dict(
        fields
            .into_iter()
            .map(|(key, value)| (HashableValue::String(key.to_owned()), value))
            .collect(),
    );
    serde_pickle::value_to_vec(&value, Default::default())
}

async fn refresh(
    live: &Live,
    state: &AppState,
    season: i32,
    cache: &Memcached,
    key: &str,
    lock_held: bool,
) -> Result<Arc<Payload>, ApiError> {
    if lock_held && let Some(found) = load(cache, key).await {
        cache.delete_raw(&format!("{key}:lock")).await;
        return Ok(found);
    }
    let result = live.rebuild(state, season).await;
    if lock_held {
        publish_and_unlock(cache, key, result.as_deref().ok()).await;
    }
    result
}

async fn publish_and_unlock(cache: &Memcached, key: &str, payload: Option<&Payload>) {
    if let Some(payload) = payload
        && let Ok(bytes) = serialize(payload)
    {
        cache
            .write_raw(key, 1, &bytes, FRESH.as_secs() as u32, true)
            .await;
        cache
            .write_raw(
                &format!("{key}:stale"),
                1,
                &bytes,
                STALE.as_secs() as u32,
                true,
            )
            .await;
    }
    cache.delete_raw(&format!("{key}:lock")).await;
}

pub(super) async fn active(
    live: &Arc<Live>,
    state: &AppState,
    season: i32,
    cache: &Memcached,
) -> Vec<String> {
    let Some(key) = active_key(cache, season).await else {
        return Vec::new();
    };
    if let Some(found) = load(cache, &key).await {
        return found.active_sources.clone();
    }
    let stale = load(cache, &format!("{key}:stale")).await;
    refresh_in_background(live, state, season, cache, key);
    stale.map_or_else(Vec::new, |payload| payload.active_sources.clone())
}

fn refresh_in_background(
    live: &Arc<Live>,
    state: &AppState,
    season: i32,
    cache: &Memcached,
    key: String,
) {
    if let Ok(guard) = live.refreshing.clone().try_lock_owned() {
        let live = live.clone();
        let state = state.clone();
        let cache = cache.clone();
        tokio::spawn(async move {
            let _guard = guard;
            if lock(&cache, &key).await {
                let _ = refresh(&live, &state, season, &cache, &key, true).await;
            }
        });
    }
}

async fn lock(cache: &Memcached, key: &str) -> bool {
    cache
        .write_raw(&format!("{key}:lock"), 2, b"1", LOCK_SECONDS, false)
        .await
}

pub(super) async fn data(
    live: &Arc<Live>,
    state: &AppState,
    season: i32,
    cache: &Memcached,
) -> Result<Arc<Payload>, ApiError> {
    let arrived = Instant::now();
    let Some(key) = active_key(cache, season).await else {
        return unshared(live, state, season, arrived).await;
    };
    if let Some(found) = load(cache, &key).await {
        return Ok(found);
    }
    if let Some(stale) = load(cache, &format!("{key}:stale")).await
        && stale.is_recent()
    {
        refresh_in_background(live, state, season, cache, key);
        return Ok(stale);
    }
    let guard = live.refreshing.clone().lock_owned().await;
    if let Some(found) = load(cache, &key).await {
        return Ok(found);
    }
    // Finish and release the shared lock even if this visitor leaves.
    let work = finish_refresh(
        live.clone(),
        state.clone(),
        season,
        cache.clone(),
        key,
        guard,
    );
    diagnostics::detached(work)
        .await
        .unwrap_or(Err(ApiError::Database))
}

async fn finish_refresh(
    live: Arc<Live>,
    state: AppState,
    season: i32,
    cache: Memcached,
    key: String,
    _guard: OwnedMutexGuard<()>,
) -> Result<Arc<Payload>, ApiError> {
    let locked = lock(&cache, &key).await;
    refresh(&live, &state, season, &cache, &key, locked).await
}

// Without memcached no process can see another's invalidations. Visitors only
// share a rebuild that started after they arrived, which is as new as their own.
async fn unshared(
    live: &Live,
    state: &AppState,
    season: i32,
    arrived: Instant,
) -> Result<Arc<Payload>, ApiError> {
    let mut latest = live.unshared.lock().await;
    if let Some((started, payload)) = latest.as_ref()
        && *started >= arrived
    {
        return Ok(payload.clone());
    }
    let started = Instant::now();
    let payload = live.rebuild(state, season).await?;
    *latest = Some((started, payload.clone()));
    Ok(payload)
}

pub(super) async fn invalidate(cache: &Memcached, season: i32) {
    let key = key(season);
    let stale = format!("{key}:stale");
    let generation = format!("{key}:generation");
    let previous = active_key(cache, season).await;
    // A refresh only writes to the generation it read before starting.
    tokio::join!(
        cache.advance_generation(&generation),
        cache.invalidate_raw(&key),
        cache.invalidate_raw(&stale),
    );
    if let Some(previous) = previous {
        let stale = format!("{previous}:stale");
        tokio::join!(
            cache.invalidate_raw(&previous),
            cache.invalidate_raw(&stale)
        );
    }
}

#[cfg(test)]
mod tests;
