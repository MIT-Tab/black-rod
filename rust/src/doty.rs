use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    extract::{OriginalUri, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use minijinja::{
    Value, context,
    value::{Enumerator, Object, ObjectRepr},
};
#[cfg(test)]
use serde::Serialize;
use sqlx::{AnyPool, AssertSqlSafe, Row};

use crate::{
    ApiError, AppState, bulk, login,
    points::{speaker_points_for_size, team_points_for_size},
    schedule::season_display,
    session, web,
};

const REAFFIRMATIONS: &str = "SELECT CAST(old_debater_id AS BIGINT) AS old_id,
    CAST(new_debater_id AS BIGINT) AS new_id FROM core_reaff WHERE season=$1 ORDER BY id";
const DEBATERS_BY_IDS: &str =
    "SELECT CAST(d.id AS BIGINT) AS id, TRIM(d.first_name || ' ' || d.last_name) AS name,
    CAST(s.id AS BIGINT) AS school_id, s.name AS school FROM core_debater d
    JOIN core_school s ON s.id=d.school_id WHERE s.included_in_oty AND d.id IN ({ids})";
const RESULTS_SQLITE: &str = "SELECT COALESCE(json_group_array(json_array(
    debater_id, tournament_id, name, date, size, place, adjustment, speaking
)), '[]') FROM (
    SELECT CAST(r.debater_id AS BIGINT) AS debater_id,
        CAST(t.id AS BIGINT) AS tournament_id, t.name, CAST(t.date AS TEXT) AS date,
        CAST(t.num_teams AS BIGINT) AS size, CAST(r.place AS BIGINT) AS place,
        CAST(CASE WHEN r.tie THEN 1 ELSE 0 END AS BIGINT) AS adjustment,
        CAST(1 AS BIGINT) AS speaking
    FROM core_speakerresult r JOIN core_tournament t ON t.id=r.tournament_id
    WHERE t.season=$1 AND t.soty AND r.type_of_place=1 AND r.counts_for_points
    UNION ALL
    SELECT CAST(m.debater_id AS BIGINT), CAST(t.id AS BIGINT), t.name, CAST(t.date AS TEXT),
        CAST(t.num_teams AS BIGINT), CAST(r.place AS BIGINT),
        CAST(CASE WHEN r.ghost_points THEN 1 ELSE 0 END AS BIGINT), CAST(0 AS BIGINT)
    FROM core_teamresult r JOIN core_tournament t ON t.id=r.tournament_id
    JOIN core_team_debaters m ON m.team_id=r.team_id
    JOIN core_debater d ON d.id=m.debater_id AND NOT(d.temporary OR d.synthetic)
    WHERE t.season=$1 AND t.qual AND r.type_of_place=1 AND r.counts_for_points
)";
const RESULTS_POSTGRES: &str = "SELECT CAST(COALESCE(json_agg(json_build_array(
    debater_id, tournament_id, name, date, size, place, adjustment, speaking
)), '[]'::json) AS TEXT) FROM (
    SELECT CAST(r.debater_id AS BIGINT) AS debater_id,
        CAST(t.id AS BIGINT) AS tournament_id, t.name, CAST(t.date AS TEXT) AS date,
        CAST(t.num_teams AS BIGINT) AS size, CAST(r.place AS BIGINT) AS place,
        CAST(CASE WHEN r.tie THEN 1 ELSE 0 END AS BIGINT) AS adjustment,
        CAST(1 AS BIGINT) AS speaking
    FROM core_speakerresult r JOIN core_tournament t ON t.id=r.tournament_id
    WHERE t.season=$1 AND t.soty AND r.type_of_place=1 AND r.counts_for_points
    UNION ALL
    SELECT CAST(m.debater_id AS BIGINT), CAST(t.id AS BIGINT), t.name, CAST(t.date AS TEXT),
        CAST(t.num_teams AS BIGINT), CAST(r.place AS BIGINT),
        CAST(CASE WHEN r.ghost_points THEN 1 ELSE 0 END AS BIGINT), CAST(0 AS BIGINT)
    FROM core_teamresult r JOIN core_tournament t ON t.id=r.tournament_id
    JOIN core_team_debaters m ON m.team_id=r.team_id
    JOIN core_debater d ON d.id=m.debater_id AND NOT(d.temporary OR d.synthetic)
    WHERE t.season=$1 AND t.qual AND r.type_of_place=1 AND r.counts_for_points
) res";

#[derive(Debug)]
#[cfg_attr(test, derive(Serialize))]
struct Debater {
    id: i64,
    name: String,
    school_id: i64,
    school: String,
}

impl Object for Debater {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match key.as_str()? {
            "id" => Some(Value::from(self.id)),
            "name" => Some(Value::from(self.name.as_str())),
            "school_id" => Some(Value::from(self.school_id)),
            "school" => Some(Value::from(self.school.as_str())),
            _ => None,
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Str(&["id", "name", "school_id", "school"])
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(test, derive(Serialize))]
struct Marker {
    tournament_id: i64,
    tournament: String,
    date: String,
    soty_points: f64,
    qual_points: f64,
    points: f64,
}

impl Object for Marker {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match key.as_str()? {
            "tournament_id" => Some(Value::from(self.tournament_id)),
            "tournament" => Some(Value::from(self.tournament.as_str())),
            "date" => Some(Value::from(self.date.as_str())),
            "soty_points" => Some(Value::from(self.soty_points)),
            "qual_points" => Some(Value::from(self.qual_points)),
            "points" => Some(Value::from(self.points)),
            _ => None,
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Str(&[
            "tournament_id",
            "tournament",
            "date",
            "soty_points",
            "qual_points",
            "points",
        ])
    }
}

#[derive(Debug)]
struct Shared<T>(Arc<T>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

#[cfg(test)]
impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

fn marker_order(left: &Marker, right: &Marker) -> Ordering {
    right
        .points
        .total_cmp(&left.points)
        .then_with(|| left.date.cmp(&right.date))
        .then_with(|| left.tournament_id.cmp(&right.tournament_id))
}

fn components(markers: &[Shared<Marker>]) -> Vec<Shared<Marker>> {
    let mut separate = Vec::new();
    for marker in markers {
        if marker.0.soty_points > 0.0 {
            separate.push(Shared(Arc::new(Marker {
                points: marker.0.soty_points,
                qual_points: 0.0,
                ..(*marker.0).clone()
            })));
        }
        if marker.0.qual_points > 0.0 {
            separate.push(Shared(Arc::new(Marker {
                points: marker.0.qual_points,
                soty_points: 0.0,
                ..(*marker.0).clone()
            })));
        }
    }
    separate.sort_by(|a, b| marker_order(&a.0, &b.0));
    separate
}

#[derive(Debug)]
struct MarkerSlots(Vec<Option<Shared<Marker>>>);

impl Object for MarkerSlots {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Seq
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        let index = key.as_usize()?;
        self.0.get(index).map(|slot| match slot {
            Some(marker) => Value::from_dyn_object(Arc::clone(&marker.0)),
            None => Value::from(()),
        })
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Seq(self.0.len())
    }
}

#[derive(Debug)]
#[cfg_attr(test, derive(Serialize))]
struct Standing {
    debater: Shared<Debater>,
    counting_markers: Vec<Option<Shared<Marker>>>,
    points: f64,
    place: usize,
    tied: bool,
}

impl Object for Standing {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match key.as_str()? {
            "debater" => Some(Value::from_dyn_object(Arc::clone(&self.debater.0))),
            "counting_markers" => Some(Value::from_object(MarkerSlots(
                self.counting_markers.clone(),
            ))),
            "points" => Some(Value::from(self.points)),
            "place" => Some(Value::from(self.place)),
            "tied" => Some(Value::from(self.tied)),
            _ => None,
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Str(&["debater", "counting_markers", "points", "place", "tied"])
    }
}

#[derive(Debug)]
struct StandingList(Vec<Arc<Standing>>);

impl Object for StandingList {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Seq
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        let index = key.as_usize()?;
        self.0
            .get(index)
            .map(|row| Value::from_dyn_object(Arc::clone(row)))
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Seq(self.0.len())
    }
}

#[derive(Debug)]
struct Leaderboard {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    separate: bool,
    standings: Arc<StandingList>,
    slots: Vec<usize>,
    colspan: usize,
}

impl Object for Leaderboard {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match key.as_str()? {
            "id" => Some(Value::from(self.id)),
            "title" => Some(Value::from(self.title)),
            "description" => Some(Value::from(self.description)),
            "separate" => Some(Value::from(self.separate)),
            "standings" => Some(Value::from_dyn_object(Arc::clone(&self.standings))),
            "slots" => Some(Value::from_iter(self.slots.iter().copied())),
            "colspan" => Some(Value::from(self.colspan)),
            _ => None,
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Str(&[
            "id",
            "title",
            "description",
            "separate",
            "standings",
            "slots",
            "colspan",
        ])
    }
}

#[derive(Debug)]
struct SeasonOption {
    value: String,
    label: String,
}

impl Object for SeasonOption {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match key.as_str()? {
            "value" => Some(Value::from(self.value.as_str())),
            "label" => Some(Value::from(self.label.as_str())),
            _ => None,
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Str(&["value", "label"])
    }
}

fn rank<'a>(
    rows: impl Iterator<Item = (&'a Shared<Debater>, &'a [Shared<Marker>])>,
    limit: usize,
) -> Vec<Arc<Standing>> {
    let mut standings = rows
        .map(|(debater, markers)| Standing {
            debater: debater.clone(),
            counting_markers: (0..limit).map(|i| markers.get(i).cloned()).collect(),
            points: markers
                .iter()
                .take(limit)
                .map(|marker| marker.0.points)
                .sum(),
            place: 0,
            tied: false,
        })
        .collect::<Vec<_>>();
    standings.sort_by(|left, right| {
        right
            .points
            .total_cmp(&left.points)
            .then_with(|| left.debater.0.name.cmp(&right.debater.0.name))
            .then_with(|| left.debater.0.id.cmp(&right.debater.0.id))
    });
    let mut index = 0;
    while index < standings.len() {
        let points = standings[index].points;
        let len = standings[index..]
            .iter()
            .take_while(|row| row.points == points)
            .count();
        for row in &mut standings[index..index + len] {
            row.place = index + 1;
            row.tied = len > 1;
        }
        index += len;
    }
    standings.into_iter().map(Arc::new).collect()
}

type RawResult = (i64, i64, String, String, i64, i64, i64, i64);

async fn compute_boards(pool: &AnyPool, season: &str) -> Result<Vec<Leaderboard>, ApiError> {
    let fetch_results = async {
        let mut conn = pool.acquire().await?;
        bulk::json_rows_1::<RawResult>(&mut conn, RESULTS_SQLITE, RESULTS_POSTGRES, season).await
    };
    let (reaff_rows, result_rows) = tokio::try_join!(
        async {
            sqlx::query(REAFFIRMATIONS)
                .bind(season)
                .fetch_all(pool)
                .await
                .map_err(ApiError::from)
        },
        fetch_results,
    )?;
    let mut former = HashSet::new();
    let mut transfers = HashMap::new();
    let mut new_debaters = HashSet::new();
    for row in reaff_rows {
        let old_id: i64 = row.try_get("old_id")?;
        let new_id: i64 = row.try_get("new_id")?;
        former.insert(old_id);
        if new_debaters.insert(new_id) {
            transfers.insert(old_id, new_id);
        }
    }
    let mut totals: HashMap<i64, HashMap<i64, Marker>> = HashMap::new();
    for (raw_id, tournament_id, tournament, date, size, place, adjustment, speaking) in result_rows
    {
        let id = transfers.get(&raw_id).copied().unwrap_or(raw_id);
        if former.contains(&id) {
            continue;
        }
        let marker = totals
            .entry(id)
            .or_default()
            .entry(tournament_id)
            .or_insert_with(|| Marker {
                tournament_id,
                tournament,
                date,
                soty_points: 0.0,
                qual_points: 0.0,
                points: 0.0,
            });
        if speaking != 0 {
            marker.soty_points += speaker_points_for_size(size, place - adjustment);
        } else {
            marker.qual_points += team_points_for_size(size, place, adjustment != 0);
        }
        marker.points = marker.soty_points + marker.qual_points;
    }
    let candidate_ids: Vec<i64> = totals.keys().copied().collect();
    let mut people = HashMap::with_capacity(candidate_ids.len());
    for chunk in candidate_ids.chunks(500) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = DEBATERS_BY_IDS.replace("{ids}", &placeholders);
        let mut query = sqlx::query(AssertSqlSafe(sql));
        for id in chunk {
            query = query.bind(id);
        }
        for row in query.fetch_all(pool).await? {
            let id: i64 = row.try_get("id")?;
            people.insert(
                id,
                Shared(Arc::new(Debater {
                    id,
                    name: row.try_get("name")?,
                    school_id: row.try_get("school_id")?,
                    school: row.try_get("school")?,
                })),
            );
        }
    }
    let mut rows = Vec::with_capacity(people.len());
    for (id, markers) in totals {
        let Some(person) = people.get(&id) else {
            continue;
        };
        let mut markers = markers
            .into_values()
            .filter(|marker| marker.points > 0.0)
            .collect::<Vec<_>>();
        if !markers.is_empty() {
            markers.sort_by(marker_order);
            let combined: Vec<Shared<Marker>> =
                markers.into_iter().map(|m| Shared(Arc::new(m))).collect();
            let separate = components(&combined);
            rows.push((person, combined, separate));
        }
    }
    let mut boards = Vec::with_capacity(3);
    for (id, title, description, limit) in [
        (
            "combined",
            "Original: 6 combined markers",
            "The best six tournament totals, each adding SOTY + qual points.",
            6,
        ),
        (
            "separate_9",
            "Alternative: 9 separate markers",
            "The best nine individual SOTY or qual markers across all tournaments.",
            9,
        ),
        (
            "separate_12",
            "Alternative: 12 separate markers",
            "The best twelve individual SOTY or qual markers across all tournaments.",
            12,
        ),
    ] {
        let separate = limit != 6;
        let standings = rank(
            rows.iter().map(|(debater, combined, split)| {
                (
                    *debater,
                    if separate {
                        split.as_slice()
                    } else {
                        combined.as_slice()
                    },
                )
            }),
            limit,
        );
        boards.push(Leaderboard {
            id,
            title,
            description,
            separate,
            standings: Arc::new(StandingList(standings)),
            slots: (1..=limit).collect(),
            colspan: limit + 4,
        });
    }
    Ok(boards)
}

#[cfg(test)]
async fn boards(pool: &AnyPool, season: &str) -> Result<serde_json::Value, ApiError> {
    #[derive(Serialize)]
    struct TestBoard<'a> {
        id: &'static str,
        title: &'static str,
        description: &'static str,
        separate: bool,
        standings: Vec<&'a Standing>,
        slots: &'a [usize],
        colspan: usize,
    }
    let boards = compute_boards(pool, season).await?;
    let serialized: Vec<TestBoard<'_>> = boards
        .iter()
        .map(|board| TestBoard {
            id: board.id,
            title: board.title,
            description: board.description,
            separate: board.separate,
            standings: board.standings.0.iter().map(Arc::as_ref).collect(),
            slots: &board.slots,
            colspan: board.colspan,
        })
        .collect();
    Ok(serde_json::to_value(serialized)?)
}

fn season_label(season: &str) -> String {
    season
        .parse::<i32>()
        .map_or_else(|_| season.to_owned(), season_display)
}

async fn render(
    state: &AppState,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let user = session::user(&state.pool, headers, state.secret.as_deref()).await?;
    if !user.is_authenticated {
        return Ok(login::redirect_to_login(uri));
    }
    if !user.is_superuser {
        return Ok(web::permission_denied(state, &user, uri));
    }
    let seasons: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT season FROM core_tournament ORDER BY season DESC")
            .fetch_all(&state.pool)
            .await?;
    let requested = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .filter(|(name, _)| name == "season")
        .last()
        .map(|(_, season)| season.into_owned());
    let current = state.current_season.to_string();
    let season = requested
        .as_ref()
        .filter(|season| seasons.contains(season))
        .or_else(|| seasons.contains(&current).then_some(&current))
        .or_else(|| seasons.first());
    let leaderboards: Vec<Value> = match season {
        Some(season) => compute_boards(&state.pool, season).await?,
        None => compute_boards(&state.pool, "").await?,
    }
    .into_iter()
    .map(Value::from_object)
    .collect();
    let common = web::base_context(state, &user, uri);
    let season_options: Vec<Value> = seasons
        .iter()
        .map(|year| {
            Value::from_object(SeasonOption {
                value: year.clone(),
                label: season_label(year),
            })
        })
        .collect();
    let bindings = context! {leaderboards, season,
        season_display => season.map_or_else(String::new, |season| season_label(season)),
        seasons => season_options,
    };
    match web::render_direct("admin/doty.html", context! {..bindings, ..common}) {
        Ok(html) => Ok(([(header::VARY, "Cookie")], Html(html)).into_response()),
        Err(error) => {
            eprintln!("DOTY template failed: {error}");
            Ok(StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

pub(crate) async fn page(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let mut response = render(&state, &uri, &headers)
        .await
        .unwrap_or_else(|error| {
            eprintln!("DOTY preview failed: {error:?}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        });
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

#[cfg(test)]
mod tests;
