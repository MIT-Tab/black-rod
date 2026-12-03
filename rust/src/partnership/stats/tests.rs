use super::*;

fn fixture(count: i64, edges: &[(i64, i64)]) -> Compact {
    let mut graph: Graph = (1..=count).map(|id| (id, Default::default())).collect();
    for &(first, second) in edges {
        graph.get_mut(&first).unwrap().insert(second);
        graph.get_mut(&second).unwrap().insert(first);
    }
    Compact::new(&graph)
}

#[test]
fn distances_count_cumulative_reach_and_keep_every_furthest_partner() {
    let graph = fixture(
        12,
        &[
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 8),
            (7, 9),
            (10, 11),
        ],
    );
    let all_distances: Vec<_> = (0..graph.ids.len())
        .map(|index| graph.distances(index))
        .collect();
    let diameter = all_distances.iter().map(Vec::len).max().unwrap();
    assert_eq!(diameter, 7);
    let ids = &graph.ids;
    let mut pairs = all_distances
        .iter()
        .enumerate()
        .filter(|(_, layers)| layers.len() == diameter)
        .flat_map(|(source, layers)| {
            layers[diameter - 1]
                .iter()
                .filter_map(move |&target| (source < target).then_some((ids[source], ids[target])))
        })
        .collect::<Vec<_>>();
    pairs.sort_unstable();
    assert_eq!(pairs, [(1, 8), (1, 9)]);
    let reach = |id: usize| {
        (1..=6)
            .map(|distance| {
                all_distances[id - 1]
                    .iter()
                    .take(distance)
                    .map(Vec::len)
                    .sum()
            })
            .collect::<Vec<usize>>()
    };
    assert_eq!(reach(7), [3, 4, 5, 6, 7, 8]);
    assert_eq!(reach(1), [1, 2, 3, 4, 5, 6]);
    assert_eq!(reach(10), [1; 6]);
    assert!(all_distances[11].is_empty());
}

#[test]
fn ranked_partnership_paths_count_distinct_connections_without_revisits() {
    let graph = fixture(5, &[(1, 3), (1, 4), (1, 5), (2, 3), (2, 4), (2, 5)]);
    let mut ranks: [BinaryHeap<Ranked>; 3] = std::array::from_fn(|_| BinaryHeap::new());
    for (source, &id) in graph.ids.iter().enumerate() {
        for (length, totals) in graph.path_counts(source, true).into_iter().enumerate() {
            for (target, count) in totals.into_iter().enumerate() {
                rank_leader(&mut ranks[length], count, id, graph.ids[target], 5);
            }
        }
    }
    let [shared, three_hops, four_hops] = ranks.map(|ranking| {
        ranking
            .into_sorted_vec()
            .into_iter()
            .map(|(Reverse(count), left, right)| (left, right, count))
            .collect::<Vec<_>>()
    });
    assert_eq!(shared, [(1, 2, 3), (3, 4, 2), (3, 5, 2), (4, 5, 2)]);
    assert_eq!(
        three_hops,
        [(1, 3, 2), (1, 4, 2), (1, 5, 2), (2, 3, 2), (2, 4, 2)]
    );
    assert_eq!(four_hops, [(3, 4, 2), (3, 5, 2), (4, 5, 2)]);
}

#[tokio::test]
async fn another_fragment_request_returns_pending_while_the_cache_is_computing() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect("sqlite::memory:").await.unwrap();
    let state = AppState::new(pool, 2026);
    let _working = state.partnership_stats.computing.clone().lock_owned().await;
    let response = results(State(state)).await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert!(
        response.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
}
