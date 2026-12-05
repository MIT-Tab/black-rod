use std::collections::{BTreeMap, HashMap, HashSet};

use axum::{
    Json,
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use minijinja::context;
use serde::Serialize;
use serde_json::json;
use sqlx::AnyConnection;

use crate::{ApiError, AppState, bulk, session, team_profile::read_transaction};

use super::{
    PATH, failed,
    graph::{People, pairs, shortest_paths_fast},
    page, selected,
};

const AXES: &[(&str, &str)] = &[
    ("", "None"),
    ("toty_points", "TOTY points"),
    ("qual_points", "Qual points"),
    ("first_year", "First year in league"),
    ("final_year", "Final year in league"),
    ("tournaments", "Tournaments attended"),
    ("partner_count", "Partners"),
    ("school", "School"),
    ("qualification_count", "Nationals-qualified seasons"),
];
const EVENTS_SQLITE: &str = "
    SELECT COALESCE(group_concat(team_id || ',' || tournament_id, ';'), '') FROM (
        SELECT r.team_id, r.tournament_id
        FROM core_teamresult r JOIN core_tournament t ON t.id=r.tournament_id
        WHERE ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)
        UNION ALL
        SELECT r.gov_id, r.tournament_id
        FROM core_round r JOIN core_tournament t ON t.id=r.tournament_id
        WHERE ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)
        UNION ALL
        SELECT r.opp_id, r.tournament_id
        FROM core_round r JOIN core_tournament t ON t.id=r.tournament_id
        WHERE ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)
    )";
const EVENTS_POSTGRES: &str = "
    SELECT COALESCE(string_agg(CAST(team_id AS TEXT) || ',' || CAST(tournament_id AS TEXT), ';'), '') FROM (
        SELECT r.team_id, r.tournament_id
        FROM core_teamresult r JOIN core_tournament t ON t.id=r.tournament_id
        WHERE ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)
        UNION ALL
        SELECT r.gov_id, r.tournament_id
        FROM core_round r JOIN core_tournament t ON t.id=r.tournament_id
        WHERE ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)
        UNION ALL
        SELECT r.opp_id, r.tournament_id
        FROM core_round r JOIN core_tournament t ON t.id=r.tournament_id
        WHERE ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)
    ) ev";
const EVENTS_ALL_SQLITE: &str = "
    SELECT COALESCE(group_concat(team_id || ',' || tournament_id, ';'), '') FROM (
        SELECT team_id, tournament_id FROM core_teamresult
        UNION ALL SELECT gov_id, tournament_id FROM core_round
        UNION ALL SELECT opp_id, tournament_id FROM core_round
    )";
const EVENTS_ALL_POSTGRES: &str = "
    SELECT COALESCE(string_agg(CAST(team_id AS TEXT) || ',' || CAST(tournament_id AS TEXT), ';'), '') FROM (
        SELECT team_id, tournament_id FROM core_teamresult
        UNION ALL SELECT gov_id, tournament_id FROM core_round
        UNION ALL SELECT opp_id, tournament_id FROM core_round
    ) ev";
const SPEAKER_EVENTS_SQLITE: &str = "
    SELECT COALESCE(group_concat(r.debater_id || ',' || r.tournament_id, ';'), '')
    FROM core_speakerresult r JOIN core_tournament t ON t.id=r.tournament_id
    WHERE NOT r.hidden_from_profile AND ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)";
const SPEAKER_EVENTS_POSTGRES: &str = "
    SELECT COALESCE(string_agg(CAST(r.debater_id AS TEXT) || ',' || CAST(r.tournament_id AS TEXT), ';'), '')
    FROM core_speakerresult r JOIN core_tournament t ON t.id=r.tournament_id
    WHERE NOT r.hidden_from_profile AND ($1='' OR t.season >= $1) AND ($2='' OR t.season <= $2)";
const SPEAKER_EVENTS_ALL_SQLITE: &str = "
    SELECT COALESCE(group_concat(debater_id || ',' || tournament_id, ';'), '')
    FROM core_speakerresult WHERE NOT hidden_from_profile";
const SPEAKER_EVENTS_ALL_POSTGRES: &str = "
    SELECT COALESCE(string_agg(CAST(debater_id AS TEXT) || ',' || CAST(tournament_id AS TEXT), ';'), '')
    FROM core_speakerresult WHERE NOT hidden_from_profile";
const TOTY_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(CAST(team_id AS BIGINT), CAST(points AS DOUBLE PRECISION))), '[]')
    FROM core_toty WHERE points>=0 AND ($1='' OR season >= $1) AND ($2='' OR season <= $2)";
const TOTY_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(CAST(team_id AS BIGINT), CAST(points AS DOUBLE PRECISION))), '[]'::json) AS TEXT)
    FROM core_toty WHERE points>=0 AND ($1='' OR season >= $1) AND ($2='' OR season <= $2)";
const QUAL_POINTS_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(CAST(debater_id AS BIGINT), CAST(points AS DOUBLE PRECISION))), '[]')
    FROM core_qualpoints WHERE ($1='' OR season >= $1) AND ($2='' OR season <= $2)";
const QUAL_POINTS_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(CAST(debater_id AS BIGINT), CAST(points AS DOUBLE PRECISION))), '[]'::json) AS TEXT)
    FROM core_qualpoints WHERE ($1='' OR season >= $1) AND ($2='' OR season <= $2)";
const QUALS_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(CAST(debater_id AS BIGINT), season)), '[]')
    FROM core_qual WHERE ($1='' OR season >= $1) AND ($2='' OR season <= $2)";
const QUALS_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(CAST(debater_id AS BIGINT), season)), '[]'::json) AS TEXT)
    FROM core_qual WHERE ($1='' OR season >= $1) AND ($2='' OR season <= $2)";

type Errors = BTreeMap<&'static str, Vec<String>>;

#[derive(Serialize)]
struct Filters {
    x_axis: String,
    y_axis: String,
    from_season: String,
    to_season: String,
    schools: Vec<(i64, String)>,
    qualified: bool,
    min_tournaments: String,
    minimum: usize,
}

impl Filters {
    async fn read(
        conn: &mut AnyConnection,
        uri: &Uri,
    ) -> Result<(Self, Vec<String>, Errors), ApiError> {
        let params = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
            .collect::<Vec<_>>();
        let value = |key| {
            params
                .iter()
                .rfind(|(name, _)| name == key)
                .map_or("", |(_, value)| value.as_ref())
        };
        let seasons = sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT season FROM core_tournament ORDER BY season",
        )
        .fetch_all(&mut *conn)
        .await?;
        let mut errors = Errors::new();
        for key in ["x_axis", "y_axis", "from_season", "to_season"] {
            let raw = value(key);
            let valid = raw.is_empty()
                || match key {
                    "x_axis" | "y_axis" => AXES.iter().any(|(choice, _)| *choice == raw),
                    _ => seasons.iter().any(|season| season == raw),
                };
            if !valid {
                errors.insert(
                    key,
                    vec![format!(
                        "Select a valid choice. {raw} is not one of the available choices."
                    )],
                );
            }
        }
        let from = value("from_season");
        let to = value("to_season");
        if !from.is_empty()
            && !to.is_empty()
            && from > to
            && !errors.contains_key("from_season")
            && !errors.contains_key("to_season")
        {
            errors.insert(
                "to_season",
                vec!["Choose a season on or after the starting season.".to_owned()],
            );
        }
        let mut schools = Vec::new();
        let mut seen = HashSet::new();
        for (_, raw) in params.iter().filter(|(name, _)| name == "schools") {
            if let Ok(id) = raw.parse::<i64>() {
                if seen.insert(id) {
                    if let Some(name) = sqlx::query_scalar::<_, String>(
                        "SELECT name FROM core_school WHERE id=$1 AND NOT temporary",
                    )
                    .bind(id)
                    .fetch_optional(&mut *conn)
                    .await?
                    {
                        schools.push((id, name));
                    } else {
                        errors.insert(
                            "schools",
                            vec![format!(
                                "Select a valid choice. {raw} is not one of the available choices."
                            )],
                        );
                    }
                }
            } else {
                errors.insert("schools", vec![format!("“{raw}” is not a valid value.")]);
            }
        }
        schools.sort_by(|a, b| a.1.cmp(&b.1));
        let raw_minimum = value("min_tournaments").trim();
        let minimum = if raw_minimum.is_empty() {
            0
        } else {
            match raw_minimum
                .strip_suffix(".0")
                .unwrap_or(raw_minimum)
                .parse::<i64>()
            {
                Ok(number) if number >= 0 => number as usize,
                Ok(_) => {
                    errors.insert(
                        "min_tournaments",
                        vec!["Ensure this value is greater than or equal to 0.".to_owned()],
                    );
                    0
                }
                Err(_) => {
                    errors.insert("min_tournaments", vec!["Enter a whole number.".to_owned()]);
                    0
                }
            }
        };
        Ok((
            Self {
                x_axis: value("x_axis").to_owned(),
                y_axis: value("y_axis").to_owned(),
                from_season: from.to_owned(),
                to_season: to.to_owned(),
                schools,
                qualified: !value("qualified").is_empty()
                    && !value("qualified").eq_ignore_ascii_case("false"),
                min_tournaments: raw_minimum.to_owned(),
                minimum,
            },
            seasons,
            errors,
        ))
    }
}

#[derive(Serialize)]
struct Node<'a> {
    id: i64,
    label: &'a str,
    schools: Vec<&'a str>,
    school_id: i64,
    tournaments: usize,
    qualified: bool,
    url: String,
    toty_points: f64,
    qual_points: f64,
    qualification_count: usize,
    partner_count: usize,
    first_year: Option<i32>,
    final_year: Option<i32>,
}

#[derive(Serialize)]
struct Edge {
    from: i64,
    to: i64,
    tournaments: usize,
}

#[derive(Serialize)]
struct Network<'a> {
    nodes: Vec<Node<'a>>,
    edges: Vec<Edge>,
}

fn season_year(value: Option<&str>) -> Option<i32> {
    let season = value?.trim().split('-').next()?;
    (!season.is_empty() && season.bytes().all(|digit| digit.is_ascii_digit()))
        .then(|| season.parse().ok())
        .flatten()
}

async fn build<'a>(
    conn: &mut AnyConnection,
    filters: &Filters,
    people: &'a People,
) -> Result<Network<'a>, ApiError> {
    let memberships = people.rosters(conn).await?;
    let restricted = !filters.from_season.is_empty() || !filters.to_season.is_empty();
    let mut team_events: HashMap<i64, Vec<i64>> = HashMap::with_capacity(memberships.len());
    if restricted {
        bulk::int_pairs_2(
            conn,
            EVENTS_SQLITE,
            EVENTS_POSTGRES,
            &filters.from_season,
            &filters.to_season,
            |team, tournament| {
                if memberships.contains_key(&team) {
                    team_events.entry(team).or_default().push(tournament);
                }
            },
        )
        .await?;
    } else {
        bulk::int_pairs(
            conn,
            EVENTS_ALL_SQLITE,
            EVENTS_ALL_POSTGRES,
            |team, tournament| {
                if memberships.contains_key(&team) {
                    team_events.entry(team).or_default().push(tournament);
                }
            },
        )
        .await?;
    }
    for events in team_events.values_mut() {
        if events.len() > 1 {
            events.sort_unstable();
            events.dedup();
        }
    }
    let mut tournaments: HashMap<i64, Vec<i64>> = HashMap::with_capacity(people.groups.len());
    let mut partnerships: HashMap<(i64, i64), Vec<i64>> = HashMap::with_capacity(memberships.len());
    for (team, members) in &memberships {
        let events = team_events.get(team).map_or(&[][..], Vec::as_slice);
        if restricted && events.is_empty() {
            continue;
        }
        for person in members {
            tournaments
                .entry(*person)
                .or_default()
                .extend_from_slice(events);
        }
        for pair in pairs(members) {
            partnerships
                .entry(pair)
                .or_default()
                .extend_from_slice(events);
        }
    }
    if restricted {
        bulk::int_pairs_2(
            conn,
            SPEAKER_EVENTS_SQLITE,
            SPEAKER_EVENTS_POSTGRES,
            &filters.from_season,
            &filters.to_season,
            |id, tournament| {
                if let Some(&identity) = people.canonical.get(&id) {
                    tournaments.entry(identity).or_default().push(tournament);
                }
            },
        )
        .await?;
    } else {
        bulk::int_pairs(
            conn,
            SPEAKER_EVENTS_ALL_SQLITE,
            SPEAKER_EVENTS_ALL_POSTGRES,
            |id, tournament| {
                if let Some(&identity) = people.canonical.get(&id) {
                    tournaments.entry(identity).or_default().push(tournament);
                }
            },
        )
        .await?;
    }
    for events in tournaments.values_mut() {
        if events.len() > 1 {
            events.sort_unstable();
            events.dedup();
        }
    }
    let mut toty = HashMap::new();
    let toty_rows: Vec<(i64, f64)> = bulk::json_rows_2(
        conn,
        TOTY_SQLITE,
        TOTY_POSTGRES,
        &filters.from_season,
        &filters.to_season,
    )
    .await?;
    for (id, points) in toty_rows {
        for member in memberships.get(&id).into_iter().flatten() {
            *toty.entry(*member).or_insert(0.0) += points;
        }
    }
    let mut qual_points = HashMap::new();
    let qp_rows: Vec<(i64, f64)> = bulk::json_rows_2(
        conn,
        QUAL_POINTS_SQLITE,
        QUAL_POINTS_POSTGRES,
        &filters.from_season,
        &filters.to_season,
    )
    .await?;
    for (id, points) in qp_rows {
        if let Some(&identity) = people.canonical.get(&id) {
            *qual_points.entry(identity).or_insert(0.0) += points;
        }
    }
    let mut quals: HashMap<i64, HashSet<String>> = HashMap::new();
    let qual_rows: Vec<(i64, String)> = bulk::json_rows_2(
        conn,
        QUALS_SQLITE,
        QUALS_POSTGRES,
        &filters.from_season,
        &filters.to_season,
    )
    .await?;
    for (id, season) in qual_rows {
        if let Some(&identity) = people.canonical.get(&id) {
            quals.entry(identity).or_default().insert(season);
        }
    }
    let schools: HashSet<i64> = filters.schools.iter().map(|(id, _)| *id).collect();
    let eligible = people
        .groups
        .iter()
        .filter_map(|(identity, members)| {
            let attends_school = schools.is_empty()
                || members.iter().any(|member| {
                    people.profiles[member]
                        .school_id
                        .is_some_and(|id| schools.contains(&id))
                });
            (attends_school
                && (!filters.qualified || quals.contains_key(identity))
                && tournaments.get(identity).map_or(0, Vec::len) >= filters.minimum)
                .then_some(*identity)
        })
        .collect::<HashSet<_>>();
    let mut edges = partnerships
        .into_iter()
        .filter_map(|((from, to), mut events)| {
            if eligible.contains(&from) && eligible.contains(&to) {
                if events.len() > 1 {
                    events.sort_unstable();
                    events.dedup();
                }
                Some(Edge {
                    from,
                    to,
                    tournaments: events.len(),
                })
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    edges.sort_unstable_by_key(|edge| (edge.from, edge.to));
    let mut partner_counts: HashMap<i64, usize> = HashMap::with_capacity(eligible.len());
    for edge in &edges {
        *partner_counts.entry(edge.from).or_insert(0) += 1;
        *partner_counts.entry(edge.to).or_insert(0) += 1;
    }
    let mut ordered_nodes: Vec<(i64, usize)> = partner_counts.into_iter().collect();
    ordered_nodes.sort_unstable_by_key(|(id, _)| *id);
    let mut nodes = Vec::with_capacity(ordered_nodes.len());
    for (id, partner_count) in ordered_nodes {
        let person = &people.profiles[&id];
        let profiles = people.groups[&id].iter().map(|id| &people.profiles[id]);
        let mut node_schools: Vec<&'a str> = profiles
            .clone()
            .filter_map(|person| person.school.as_deref())
            .collect();
        if node_schools.len() > 1 {
            node_schools.sort_unstable();
            node_schools.dedup();
        }
        nodes.push(Node {
            id,
            label: &person.name,
            schools: node_schools,
            school_id: person.school_id.unwrap_or_default(),
            tournaments: tournaments.get(&id).map_or(0, Vec::len),
            qualified: quals.contains_key(&id),
            url: format!("/core/debaters/{id}"),
            toty_points: toty.get(&id).copied().unwrap_or_default(),
            qual_points: qual_points.get(&id).copied().unwrap_or_default(),
            qualification_count: quals.get(&id).map_or(0, HashSet::len),
            partner_count,
            first_year: profiles
                .clone()
                .filter_map(|person| season_year(person.first_season.as_deref()))
                .min(),
            final_year: profiles
                .filter_map(|person| season_year(person.latest_season.as_deref()))
                .max(),
        });
    }
    Ok(Network { nodes, edges })
}

async fn result(state: &AppState, uri: &Uri, want_paths: bool) -> Result<Response, ApiError> {
    let mut tx = read_transaction(&state.pool).await?;
    let (filters, _, mut errors) = Filters::read(&mut tx, uri).await?;
    let people = People::load(&mut tx).await?;
    let endpoints = if want_paths {
        let values = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
        ["first_debater", "second_debater"].map(|key| match selected(&people, &values, key) {
            Ok(person) => Some(people.canonical[&person.id]),
            Err(error) => {
                errors.insert(key, vec![error.to_owned()]);
                None
            }
        })
    } else {
        [None, None]
    };
    if !errors.is_empty() {
        return Ok((StatusCode::BAD_REQUEST, Json(json!({"errors":errors}))).into_response());
    }
    let data = build(&mut tx, &filters, &people).await?;
    tx.commit().await?;
    if let [Some(a), Some(b)] = endpoints {
        let nodes = data
            .nodes
            .iter()
            .map(|node| (node.id, node))
            .collect::<HashMap<_, _>>();
        let paths = if nodes.contains_key(&a) && nodes.contains_key(&b) {
            let mut graph: HashMap<i64, Vec<i64>> = HashMap::with_capacity(nodes.len());
            for edge in data.edges {
                graph.entry(edge.from).or_default().push(edge.to);
                graph.entry(edge.to).or_default().push(edge.from);
            }
            for neighbors in graph.values_mut() {
                if neighbors.len() > 1 {
                    neighbors.sort_unstable();
                    neighbors.dedup();
                }
            }
            shortest_paths_fast(&graph, a, b)
                .into_iter()
                .map(|path| path.into_iter().map(|id| nodes[&id]).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        Ok(Json(json!({"paths": paths})).into_response())
    } else {
        Ok(Json(data).into_response())
    }
}

pub(crate) async fn data(State(state): State<AppState>, OriginalUri(uri): OriginalUri) -> Response {
    result(&state, &uri, uri.path().ends_with("/paths/"))
        .await
        .unwrap_or_else(failed)
}

async fn render(state: &AppState, uri: &Uri, headers: &HeaderMap) -> Result<Response, ApiError> {
    let user = session::user(&state.pool, headers, state.secret.as_deref()).await?;
    let mut conn = state.pool.acquire().await?;
    let (filters, seasons, errors) = Filters::read(&mut conn, uri).await?;
    let query =
        url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).collect::<Vec<_>>();
    let mut encoded = url::form_urlencoded::Serializer::new(String::new());
    encoded.extend_pairs(
        query
            .iter()
            .map(|(name, value)| (name.as_ref(), value.as_ref())),
    );
    let encoded = encoded.finish();
    let network_url = errors
        .is_empty()
        .then(|| format!("{PATH}network/data/?{encoded}"));
    let fields = context! {filters,errors,axis_choices=>AXES,network_url, season_choices=>seasons};
    page(
        state,
        uri,
        &user,
        "debaters/partnership_network.html",
        fields,
    )
}

pub(crate) async fn network(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    render(&state, &uri, &headers).await.unwrap_or_else(failed)
}
