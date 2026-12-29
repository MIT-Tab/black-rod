use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap, VecDeque},
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    extract::{OriginalUri, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
};
use minijinja::context;
use serde_json::json;
use tokio::sync::Mutex;

use crate::{ApiError, AppState, flash, login, session, team_profile::read_transaction, web};

#[cfg(test)]
mod tests;

use super::{
    PATH, failed,
    graph::{Graph, People, pairs},
    page, selected,
};

mod shared;

const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

type Cached = (u64, Instant, Arc<str>);

#[derive(Default)]
pub(crate) struct Cache {
    generation: AtomicU64,
    data: RwLock<Option<Cached>>,
    computing: Arc<Mutex<()>>,
}

impl Cache {
    fn current(&self, generation: u64) -> Option<Arc<str>> {
        self.data
            .read()
            .ok()?
            .as_ref()
            .filter(|(tag, expires, _)| *tag == generation && expires.elapsed() < CACHE_TTL)
            .map(|(_, _, html)| html.clone())
    }
}

async fn whole_graph(state: &AppState) -> Result<(People, Graph), ApiError> {
    let mut tx = read_transaction(&state.pool).await?;
    let people = People::for_display(&mut tx).await?;
    let mut graph = people
        .groups
        .keys()
        .map(|&id| (id, Default::default()))
        .collect::<Graph>();
    for members in people.rosters(&mut tx).await?.into_values() {
        for (left, right) in pairs(&members) {
            graph.entry(left).or_default().insert(right);
            graph.entry(right).or_default().insert(left);
        }
    }
    tx.commit().await?;
    Ok((people, graph))
}

struct Compact {
    ids: Vec<i64>,
    edges: Vec<Vec<usize>>,
}

impl Compact {
    fn new(graph: &Graph) -> Self {
        let ids = graph.keys().copied().collect::<Vec<_>>();
        let positions = ids
            .iter()
            .enumerate()
            .map(|(index, &id)| (id, index))
            .collect::<BTreeMap<_, _>>();
        let edges = graph
            .values()
            .map(|neighbors| neighbors.iter().map(|id| positions[id]).collect())
            .collect();
        Self { ids, edges }
    }

    fn distances(&self, source: usize) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.ids.len()];
        seen[source] = true;
        let mut queue = VecDeque::from([(source, 0)]);
        let mut layers: Vec<Vec<usize>> = Vec::new();
        while let Some((vertex, distance)) = queue.pop_front() {
            for &next in &self.edges[vertex] {
                if seen[next] {
                    continue;
                }
                seen[next] = true;
                queue.push_back((next, distance + 1));
                if layers.len() == distance {
                    layers.push(Vec::new());
                }
                layers[distance].push(next);
            }
        }
        layers
    }

    fn path_counts(&self, source: usize, unique: bool) -> [Vec<u64>; 3] {
        let mut counts = std::array::from_fn(|_| vec![0; self.ids.len()]);
        let minimum = if unique { source + 1 } else { 0 };
        let mut visited = [source; 4];
        self.visit(source, 1, &mut visited, minimum, &mut counts);
        counts
    }

    fn visit(
        &self,
        vertex: usize,
        hop: usize,
        visited: &mut [usize; 4],
        minimum: usize,
        counts: &mut [Vec<u64>; 3],
    ) {
        for &next in &self.edges[vertex] {
            if visited[..hop].contains(&next) {
                continue;
            }
            if hop >= 2 && next >= minimum {
                counts[hop - 2][next] += 1;
            }
            if hop < 4 {
                visited[hop] = next;
                self.visit(next, hop + 1, visited, minimum, counts);
            }
        }
    }

    fn visit_sparse(
        &self,
        vertex: usize,
        hop: usize,
        visited: &mut [usize; 4],
        minimum: usize,
        counts: &mut [Vec<u64>; 3],
        touched: &mut [Vec<usize>; 3],
    ) {
        for &next in &self.edges[vertex] {
            if visited[..hop].contains(&next) {
                continue;
            }
            if hop >= 2 && next >= minimum {
                let slot = hop - 2;
                let entry = &mut counts[slot][next];
                if *entry == 0 {
                    touched[slot].push(next);
                }
                *entry += 1;
            }
            if hop < 4 {
                visited[hop] = next;
                self.visit_sparse(next, hop + 1, visited, minimum, counts, touched);
            }
        }
    }
}

type Ranked = (Reverse<u64>, i64, i64);

fn rank_leader(ranking: &mut BinaryHeap<Ranked>, count: u64, left: i64, right: i64, limit: usize) {
    if count == 0 {
        return;
    }
    ranking.push((Reverse(count), left, right));
    if ranking.len() > limit {
        ranking.pop();
    }
}

fn calculate(people: People, graph: Graph) -> Result<String, ApiError> {
    let compact = Compact::new(&graph);
    let n = compact.ids.len();
    let workers = if n >= 64 {
        std::thread::available_parallelism()
            .map(|count| count.get().min(16))
            .unwrap_or(1)
    } else {
        1
    };
    let next_source = std::sync::atomic::AtomicUsize::new(0);
    type WorkerPartial = (
        usize,
        Vec<(i64, i64)>,
        [BinaryHeap<Ranked>; 6],
        [BinaryHeap<Ranked>; 3],
    );
    let partials: Vec<WorkerPartial> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let compact = &compact;
                let next_source = &next_source;
                scope.spawn(move || {
                    let mut diameter = 0_usize;
                    let mut furthest: Vec<(i64, i64)> = Vec::new();
                    let mut reach: [BinaryHeap<Ranked>; 6] =
                        std::array::from_fn(|_| BinaryHeap::new());
                    let mut interconnected: [BinaryHeap<Ranked>; 3] =
                        std::array::from_fn(|_| BinaryHeap::new());
                    let mut seen = vec![0_u32; n];
                    let mut stamp = 0_u32;
                    let mut frontier: Vec<usize> = Vec::with_capacity(256);
                    let mut next_frontier: Vec<usize> = Vec::with_capacity(256);
                    let mut counts: [Vec<u64>; 3] = std::array::from_fn(|_| vec![0; n]);
                    let mut touched: [Vec<usize>; 3] = std::array::from_fn(|_| Vec::new());

                    loop {
                        let start = next_source.fetch_add(32, Ordering::Relaxed);
                        if start >= n {
                            break;
                        }
                        let end = (start + 32).min(n);
                        for source in start..end {
                            let id = compact.ids[source];
                            if compact.edges[source].is_empty() {
                                continue;
                            }
                            stamp = stamp.wrapping_add(1);
                            if stamp == 0 {
                                seen.fill(0);
                                stamp = 1;
                            }
                            seen[source] = stamp;
                            frontier.clear();
                            frontier.push(source);
                            let mut depth = 0_usize;
                            let mut cumulative = 0_u64;
                            while !frontier.is_empty() {
                                next_frontier.clear();
                                for &vertex in &frontier {
                                    for &neighbor in &compact.edges[vertex] {
                                        if seen[neighbor] != stamp {
                                            seen[neighbor] = stamp;
                                            next_frontier.push(neighbor);
                                        }
                                    }
                                }
                                if next_frontier.is_empty() {
                                    break;
                                }
                                depth += 1;
                                cumulative += next_frontier.len() as u64;
                                if depth <= 6 {
                                    rank_leader(&mut reach[depth - 1], cumulative, id, 0, 3);
                                }
                                std::mem::swap(&mut frontier, &mut next_frontier);
                            }
                            for slot in reach.iter_mut().skip(depth) {
                                rank_leader(slot, cumulative, id, 0, 3);
                            }
                            if depth > 0 && depth >= diameter {
                                if depth > diameter {
                                    diameter = depth;
                                    furthest.clear();
                                }
                                for &index in &frontier {
                                    let target_id = compact.ids[index];
                                    if target_id > id {
                                        furthest.push((id, target_id));
                                    }
                                }
                            }
                            let mut visited = [source; 4];
                            compact.visit_sparse(
                                source,
                                1,
                                &mut visited,
                                source + 1,
                                &mut counts,
                                &mut touched,
                            );
                            for slot in 0..3 {
                                for target in touched[slot].drain(..) {
                                    let count = counts[slot][target];
                                    counts[slot][target] = 0;
                                    rank_leader(
                                        &mut interconnected[slot],
                                        count,
                                        id,
                                        compact.ids[target],
                                        5,
                                    );
                                }
                            }
                        }
                    }
                    (diameter, furthest, reach, interconnected)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("partnership stats worker"))
            .collect()
    });

    let mut diameter = 0_usize;
    let mut furthest_ids: Vec<(i64, i64)> = Vec::new();
    let mut reach: [BinaryHeap<Ranked>; 6] = std::array::from_fn(|_| BinaryHeap::new());
    let mut interconnected: [BinaryHeap<Ranked>; 3] = std::array::from_fn(|_| BinaryHeap::new());
    for (local_diameter, local_furthest, local_reach, local_interconnected) in partials {
        if local_diameter > diameter {
            diameter = local_diameter;
            furthest_ids = local_furthest;
        } else if local_diameter == diameter {
            furthest_ids.extend(local_furthest);
        }
        for (slot, heap) in local_reach.into_iter().enumerate() {
            for (Reverse(count), left, right) in heap {
                rank_leader(&mut reach[slot], count, left, right, 3);
            }
        }
        for (slot, heap) in local_interconnected.into_iter().enumerate() {
            for (Reverse(count), left, right) in heap {
                rank_leader(&mut interconnected[slot], count, left, right, 5);
            }
        }
    }
    furthest_ids.sort_unstable();
    let furthest = furthest_ids
        .into_iter()
        .map(|(a, b)| (&people.profiles[&a], &people.profiles[&b]))
        .collect::<Vec<_>>();
    let reach = reach.map(|ranking| {
        ranking
            .into_sorted_vec()
            .into_iter()
            .map(|(Reverse(count), id, _)| (&people.profiles[&id], count))
            .collect::<Vec<_>>()
    });
    let interconnected = interconnected.map(|ranking| {
        ranking
            .into_sorted_vec()
            .into_iter()
            .map(|(Reverse(count), a, b)| (&people.profiles[&a], &people.profiles[&b], count))
            .collect::<Vec<_>>()
    });
    web::render_direct("debaters/_partnership_stats_results.html",context!{
        diameter,furthest_pairs=>furthest,reach_leaders=>reach,interconnection_leaders=>interconnected,
    }).map_err(|error|{
        eprintln!("Partnership statistics template failed: {error}");
        ApiError::Serialization
    })
}

fn uncached(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("max-age=0, no-cache, no-store, must-revalidate, private"),
    );
    response.headers_mut().insert(
        header::EXPIRES,
        HeaderValue::from_str(&chrono::Utc::now().format("%a, %d %b %Y %T GMT").to_string())
            .unwrap(),
    );
    response
}

fn html(data: Arc<str>) -> Response {
    uncached(Html(data.to_string()).into_response())
}

async fn compute(state: &AppState) -> Result<Arc<str>, ApiError> {
    let (people, graph) = whole_graph(state).await?;
    tokio::task::spawn_blocking(move || calculate(people, graph))
        .await
        .map_err(|_| ApiError::Serialization)?
        .map(Arc::from)
}

pub(crate) async fn results(State(state): State<AppState>) -> Response {
    if let Some(cache) = &state.memcached {
        match shared::results(&state, cache).await {
            shared::Fragment::Ready(Ok(data)) => return html(data),
            shared::Fragment::Ready(Err(error)) => return uncached(failed(error)),
            shared::Fragment::Pending => return uncached(StatusCode::ACCEPTED.into_response()),
            shared::Fragment::Unavailable => (),
        }
    }
    let cache = state.partnership_stats.clone();
    let generation = cache.generation.load(Ordering::Acquire);
    if let Some(data) = cache.current(generation) {
        return html(data);
    }
    let Ok(guard) = cache.computing.clone().try_lock_owned() else {
        return uncached(StatusCode::ACCEPTED.into_response());
    };
    if let Some(data) = cache.current(generation) {
        return html(data);
    }
    let pending = tokio::spawn(async move {
        let _guard = guard;
        let result = compute(&state).await?;
        if let Ok(mut data) = cache.data.write()
            && cache.generation.load(Ordering::Acquire) == generation
        {
            *data = Some((generation, Instant::now(), result.clone()));
        }
        Ok::<_, ApiError>(result)
    });
    match pending.await {
        Ok(Ok(data)) => html(data),
        Ok(Err(error)) => uncached(failed(error)),
        Err(_) => uncached(StatusCode::INTERNAL_SERVER_ERROR.into_response()),
    }
}

async fn dashboard(state: &AppState, uri: &Uri, headers: &HeaderMap) -> Result<Response, ApiError> {
    let user = session::user(&state.pool, headers, state.secret.as_deref()).await?;
    let messages = state
        .secret
        .as_deref()
        .map(|secret| flash::messages(headers, secret))
        .unwrap_or_default();
    let csrf = if user.is_superuser {
        login::csrf_tokens(headers).ok()
    } else {
        None
    };
    let mut response = page(
        state,
        uri,
        &user,
        "debaters/partnership_stats.html",
        context! {
            messages,csrf=>csrf.as_ref().map(|(_,token)|token),
        },
    )?;
    let secure = state
        .origin(headers)
        .is_some_and(|url| url.starts_with("https://"));
    if !messages.is_empty() {
        flash::clear(&mut response, secure);
    }
    if let Some((csrf, _)) = csrf {
        login::set_csrf_cookie(&mut response, &csrf, secure);
    }
    Ok(response)
}

pub(crate) async fn stats(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    dashboard(&state, &uri, &headers)
        .await
        .unwrap_or_else(failed)
}

pub(crate) async fn invalidate(state: &AppState) {
    if let Some(cache) = &state.memcached {
        shared::clear(cache).await;
    }
    state
        .partnership_stats
        .generation
        .fetch_add(1, Ordering::AcqRel);
}

pub(crate) async fn clear(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let form = match login::parse_form(&parts.headers, body, 2_621_440).await {
        Ok(fields) => fields,
        Err(status) => return status.into_response(),
    };
    let Some(origin) = state.origin(&parts.headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !login::csrf_valid(
        &parts.headers,
        form.get("csrfmiddlewaretoken").map(String::as_str),
        &origin,
    ) {
        return login::csrf_failure();
    }
    let Ok(user) = session::user(&state.pool, &parts.headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if !user.is_superuser {
        return web::permission_denied(&state, &user, &parts.uri);
    }
    invalidate(&state).await;
    let mut response = (
        StatusCode::FOUND,
        [(header::LOCATION, format!("{PATH}stats/"))],
    )
        .into_response();
    if let Some(secret) = state.secret.as_deref() {
        flash::push(
            &mut response,
            &parts.headers,
            secret,
            25,
            "Partnership statistics cache cleared.",
            origin.starts_with("https://"),
        );
    }
    response
}

async fn person(state: &AppState, uri: &Uri, headers: &HeaderMap) -> Result<Response, ApiError> {
    let user = session::user(&state.pool, headers, state.secret.as_deref()).await?;
    let values = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .into_owned()
        .collect::<BTreeMap<_, _>>();
    let mut bindings = context! {fields=>json!({"debater":{}})};
    if !values.is_empty() {
        let (people, graph) = whole_graph(state).await?;
        bindings = match selected(&people, &values, "debater") {
            Ok(chosen) => {
                let id = people.canonical[&chosen.id];
                let compact = Compact::new(&graph);
                let source = compact.ids.binary_search(&id).unwrap();
                let layers = compact.distances(source);
                let mut furthest = layers
                    .last()
                    .into_iter()
                    .flatten()
                    .map(|&index| compact.ids[index])
                    .collect::<Vec<_>>();
                furthest.sort_unstable();
                let furthest = furthest
                    .into_iter()
                    .map(|id| &people.profiles[&id])
                    .collect::<Vec<_>>();
                let rankings = compact.path_counts(source, false).map(|counts| {
                    let mut ranking = BinaryHeap::new();
                    for (target, count) in counts.into_iter().enumerate() {
                        rank_leader(&mut ranking, count, compact.ids[target], 0, 5);
                    }
                    ranking
                        .into_sorted_vec()
                        .into_iter()
                        .map(|(Reverse(count), id, _)| (&people.profiles[&id], count))
                        .collect::<Vec<_>>()
                });
                context! {selected_debater=>chosen, distance=>layers.len(),furthest_debaters=>furthest,
                personal_rankings=>rankings,fields=>json!({"debater":{"value":chosen.id,"label":chosen.name}})}
            }
            Err(error) => context! {fields=>json!({"debater":{"error":error}})},
        };
    }
    page(
        state,
        uri,
        &user,
        "debaters/personal_partnership_stats.html",
        bindings,
    )
}

pub(crate) async fn personal(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    person(&state, &uri, &headers).await.unwrap_or_else(failed)
}
