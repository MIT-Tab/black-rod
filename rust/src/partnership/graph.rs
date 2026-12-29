use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, VecDeque},
};

use serde::Serialize;
use sqlx::AnyConnection;

use crate::{ApiError, bulk};

type Vertex = i64;
pub(super) type Graph = BTreeMap<Vertex, BTreeSet<Vertex>>;

const PEOPLE_SQLITE: &str = "SELECT COALESCE(json_group_array(json_array(
        CAST(d.id AS BIGINT), CAST(d.alias_group_id AS BIGINT),
        TRIM(d.first_name || ' ' || d.last_name), CAST(d.school_id AS BIGINT),
        s.name, d.first_season, d.latest_season
    )), '[]')
    FROM core_debater d LEFT JOIN core_school s ON s.id=d.school_id
    WHERE NOT d.synthetic AND NOT d.temporary";
const PEOPLE_POSTGRES: &str = "SELECT CAST(COALESCE(json_agg(json_build_array(
        CAST(d.id AS BIGINT), CAST(d.alias_group_id AS BIGINT),
        TRIM(d.first_name || ' ' || d.last_name), CAST(d.school_id AS BIGINT),
        s.name, d.first_season, d.latest_season
    )), '[]'::json) AS TEXT)
    FROM core_debater d LEFT JOIN core_school s ON s.id=d.school_id
    WHERE NOT d.synthetic AND NOT d.temporary";
const ROSTERS_SQLITE: &str =
    "SELECT COALESCE(group_concat(m.team_id || ',' || m.debater_id, ';'), '')
    FROM core_team_debaters m JOIN core_team t ON t.id=m.team_id
    WHERE NOT t.synthetic AND t.id NOT IN (
        SELECT r.team_id FROM core_teamresult r
        JOIN core_teamresult_hidden_from_debaters h ON h.teamresult_id=r.id
        WHERE r.team_id IS NOT NULL
    )";
const ROSTERS_POSTGRES: &str =
    "SELECT COALESCE(string_agg(CAST(m.team_id AS TEXT) || ',' || CAST(m.debater_id AS TEXT), ';'), '')
    FROM core_team_debaters m JOIN core_team t ON t.id=m.team_id
    WHERE NOT t.synthetic AND t.id NOT IN (
        SELECT r.team_id FROM core_teamresult r
        JOIN core_teamresult_hidden_from_debaters h ON h.teamresult_id=r.id
        WHERE r.team_id IS NOT NULL
    )";

#[derive(Serialize)]
pub(super) struct Person {
    pub(super) id: i64,
    pub(super) name: String,
    pub(super) school_id: Option<i64>,
    pub(super) school: Option<String>,
    pub(super) first_season: Option<String>,
    pub(super) latest_season: Option<String>,
}

pub(super) struct People {
    pub(super) profiles: BTreeMap<i64, Person>,
    pub(super) canonical: HashMap<i64, i64>,
    pub(super) groups: BTreeMap<i64, Vec<i64>>,
}

type RawPerson = (
    i64,
    Option<i64>,
    String,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
);

impl People {
    // The network needs each profile’s actual school for filters and its
    // full list of affiliations. Only single-school labels use this view.
    pub(super) async fn for_display(conn: &mut AnyConnection) -> Result<Self, ApiError> {
        let mut people = Self::load(conn).await?;
        for (id, school) in crate::affiliations::primary(conn, None).await? {
            if let Some(profile) = people.profiles.get_mut(&id) {
                profile.school_id = Some(school.id);
                profile.school = Some(school.name);
            }
        }
        Ok(people)
    }

    pub(super) async fn load(conn: &mut AnyConnection) -> Result<Self, ApiError> {
        let mut rows: Vec<RawPerson> =
            bulk::json_rows(conn, PEOPLE_SQLITE, PEOPLE_POSTGRES).await?;
        rows.sort_unstable_by_key(|row| row.0);
        let mut profiles = BTreeMap::new();
        let mut canonical = HashMap::with_capacity(rows.len());
        let mut groups: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        let mut aliases = HashMap::new();
        for (id, alias, name, school_id, school, first_season, latest_season) in rows {
            let canonical_id = alias
                .filter(|alias| *alias != 0)
                .map_or(id, |alias| *aliases.entry(alias).or_insert(id));
            canonical.insert(id, canonical_id);
            groups.entry(canonical_id).or_default().push(id);
            profiles.insert(
                id,
                Person {
                    id,
                    name,
                    school_id,
                    school,
                    first_season,
                    latest_season,
                },
            );
        }
        Ok(Self {
            profiles,
            canonical,
            groups,
        })
    }

    pub(super) async fn rosters(
        &self,
        conn: &mut AnyConnection,
    ) -> Result<HashMap<i64, Vec<i64>>, ApiError> {
        let mut rosters: HashMap<i64, Vec<i64>> = HashMap::with_capacity(self.canonical.len());
        bulk::int_pairs(conn, ROSTERS_SQLITE, ROSTERS_POSTGRES, |team_id, person| {
            if let Some(&id) = self.canonical.get(&person) {
                rosters.entry(team_id).or_default().push(id);
            }
        })
        .await?;
        for members in rosters.values_mut() {
            if members.len() > 1 {
                members.sort_unstable();
                members.dedup();
            }
        }
        Ok(rosters)
    }
}

pub(super) fn pairs(ids: &[i64]) -> impl Iterator<Item = (i64, i64)> + '_ {
    ids.iter()
        .enumerate()
        .flat_map(|(index, left)| ids[index + 1..].iter().map(|right| (*left, *right)))
}

fn shortest_fast(
    graph: &HashMap<i64, Vec<i64>>,
    start: i64,
    end: i64,
    blocked: &[i64],
    edges: &HashSet<(i64, i64)>,
) -> Option<Vec<i64>> {
    let mut parents = HashMap::from([(start, None)]);
    let mut queue = VecDeque::from([start]);
    while let Some(current) = queue.pop_front() {
        if current == end {
            let mut path = Vec::new();
            let mut vertex = Some(end);
            while let Some(id) = vertex {
                path.push(id);
                vertex = parents[&id];
            }
            path.reverse();
            return Some(path);
        }
        for &neighbor in graph.get(&current).into_iter().flatten() {
            if !blocked.contains(&neighbor)
                && !edges.contains(&(current, neighbor))
                && let std::collections::hash_map::Entry::Vacant(entry) = parents.entry(neighbor)
            {
                entry.insert(Some(current));
                queue.push_back(neighbor);
            }
        }
    }
    None
}

pub(super) fn shortest_paths_fast(
    graph: &HashMap<i64, Vec<i64>>,
    first: i64,
    last: i64,
) -> Vec<Vec<i64>> {
    let Some(path) = shortest_fast(graph, first, last, &[], &HashSet::new()) else {
        return Vec::new();
    };
    let mut paths = vec![path];
    let mut queued = HashSet::new();
    let mut candidates = BinaryHeap::new();
    while paths.len() < 5 {
        let previous = paths.last().unwrap();
        for (index, &vertex) in previous.iter().take(previous.len() - 1).enumerate() {
            let prefix = &previous[..=index];
            let blocked_edges = paths
                .iter()
                .filter(|path| path.len() > index + 1 && path.starts_with(prefix))
                .map(|path| (vertex, path[index + 1]))
                .collect();
            if let Some(suffix) =
                shortest_fast(graph, vertex, last, &previous[..index], &blocked_edges)
            {
                let mut candidate = previous[..index].to_vec();
                candidate.extend(suffix);
                if queued.insert(candidate.clone()) {
                    candidates.push(Reverse((candidate.len(), candidate)));
                }
            }
        }
        let Some(Reverse((_, next))) = candidates.pop() else {
            break;
        };
        paths.push(next);
    }
    paths
}

#[cfg(test)]
fn shortest(
    graph: &Graph,
    start: i64,
    end: i64,
    blocked: &[i64],
    edges: &HashSet<(i64, i64)>,
) -> Option<Vec<i64>> {
    let mut parents = HashMap::from([(start, None)]);
    let mut queue = VecDeque::from([start]);
    while let Some(current) = queue.pop_front() {
        if current == end {
            let mut path = Vec::new();
            let mut vertex = Some(end);
            while let Some(id) = vertex {
                path.push(id);
                vertex = parents[&id];
            }
            path.reverse();
            return Some(path);
        }
        for &neighbor in graph.get(&current).into_iter().flatten() {
            if !blocked.contains(&neighbor)
                && !edges.contains(&(current, neighbor))
                && let std::collections::hash_map::Entry::Vacant(entry) = parents.entry(neighbor)
            {
                entry.insert(Some(current));
                queue.push_back(neighbor);
            }
        }
    }
    None
}

#[cfg(test)]
pub(super) fn shortest_paths(graph: &Graph, first: i64, last: i64) -> Vec<Vec<i64>> {
    let Some(path) = shortest(graph, first, last, &[], &HashSet::new()) else {
        return Vec::new();
    };
    let mut paths = vec![path];
    let mut queued = HashSet::new();
    let mut candidates = BinaryHeap::new();
    while paths.len() < 5 {
        let previous = paths.last().unwrap();
        for (index, &vertex) in previous.iter().take(previous.len() - 1).enumerate() {
            let prefix = &previous[..=index];
            let blocked_edges = paths
                .iter()
                .filter(|path| path.len() > index + 1 && path.starts_with(prefix))
                .map(|path| (vertex, path[index + 1]))
                .collect();
            if let Some(suffix) = shortest(graph, vertex, last, &previous[..index], &blocked_edges)
            {
                let mut candidate = previous[..index].to_vec();
                candidate.extend(suffix);
                if queued.insert(candidate.clone()) {
                    candidates.push(Reverse((candidate.len(), candidate)));
                }
            }
        }
        let Some(Reverse((_, next))) = candidates.pop() else {
            break;
        };
        paths.push(next);
    }
    paths
}

#[cfg(test)]
mod tests;
