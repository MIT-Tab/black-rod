use super::*;

#[test]
fn paths_are_shortest_first_and_loopless() {
    let graph = Graph::from([
        (1, BTreeSet::from([2, 3])),
        (2, BTreeSet::from([1, 3, 4])),
        (3, BTreeSet::from([1, 2, 4])),
        (4, BTreeSet::from([2, 3])),
    ]);
    assert_eq!(
        shortest_paths(&graph, 1, 4),
        vec![
            vec![1, 2, 4],
            vec![1, 3, 4],
            vec![1, 2, 3, 4],
            vec![1, 3, 2, 4]
        ]
    );
    assert_eq!(shortest_paths(&graph, 3, 3), vec![vec![3]]);
    assert!(shortest_paths(&graph, 1, 9).is_empty());
}
