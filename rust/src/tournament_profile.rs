pub(crate) mod edit;

use std::collections::{HashMap, HashSet};

use axum::{
    Extension, Json,
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sqlx::{AnyConnection, AssertSqlSafe, Row, any::AnyRow};

use crate::{
    ApiError, AppState, api_response, is_django_integer, json_error, options,
    schedule::{TOURNAMENT_COLUMNS, Tournament, proxy_url},
    schools::{DEBATER_COLUMNS, Debater},
    session::{self, User},
    standings::tournament_place,
    team_profile::{
        SCHOOL_COLUMNS, ScoreColumns, Team, hybrid, read_transaction, school, tournament_cards,
    },
};

const TOURNAMENT: &str = "
    SELECT {columns}
    FROM core_tournament t LEFT JOIN core_school s ON s.id = t.host_id
    WHERE t.id = $1
";
const AWARDS: &str = "
    SELECT CAST(r.id AS BIGINT) AS id, CAST(r.team_id AS BIGINT) AS team_id,
           CAST(r.place AS BIGINT) AS place, CAST(r.type_of_place AS BIGINT) AS division,
           CAST(CASE WHEN r.ghost_points THEN 1 ELSE 0 END AS BIGINT) AS ghost,
           CAST(CASE WHEN r.counts_for_points THEN 1 ELSE 0 END AS BIGINT) AS scoring,
           t.name AS team_name
    FROM core_teamresult r JOIN core_team t ON t.id = r.team_id
    WHERE r.tournament_id = $1 AND r.place > 0 AND r.type_of_place IN (0,1)
    ORDER BY r.type_of_place DESC, r.place, r.id
";
// A tie flag belongs to the entry following the first speaker at that rank.
// Compute ranks on the whole division before selecting an individual profile.
// A missing predecessor cannot move a speaker into a gap or a different division.
pub(crate) fn speaker_rank_query(scope: &'static str, select: &'static str) -> String {
    format!(
        "WITH neighbors AS (
            SELECT s.*,
                   LAG(place) OVER by_place AS previous_place,
                   LEAD(place) OVER by_place AS next_place,
                   LEAD(tie) OVER by_place AS next_tie
            FROM core_speakerresult s
            WHERE {scope}
            WINDOW by_place AS (PARTITION BY tournament_id, type_of_place ORDER BY place, id)
        ), ranked_speakers AS (
            SELECT *,
                   CAST(MAX(CASE WHEN tie AND place > 1 AND previous_place = place - 1
                                 THEN NULL ELSE place END)
                        OVER (PARTITION BY tournament_id, type_of_place ORDER BY place, id
                              ROWS UNBOUNDED PRECEDING) AS BIGINT) AS display_place,
                   CAST(CASE WHEN (tie AND place > 1 AND previous_place = place - 1)
                                   OR (next_tie AND place > 0 AND next_place = place + 1)
                             THEN 1 ELSE 0 END AS BIGINT) AS tie_display
            FROM neighbors
        ) {select}"
    )
}

const SPEAKERS: &str = "
    SELECT {debater}, {school}, CAST(r.id AS BIGINT) AS result_id,
           CAST(r.place AS BIGINT) AS place, CAST(r.type_of_place AS BIGINT) AS division,
           CAST(CASE WHEN r.tie THEN 1 ELSE 0 END AS BIGINT) AS tie,
           r.display_place, r.tie_display
    FROM ranked_speakers r JOIN core_debater d ON d.id = r.debater_id
    LEFT JOIN core_school s ON s.id = d.school_id
    WHERE r.tournament_id = $1 AND r.type_of_place IN (0,1)
    ORDER BY r.type_of_place DESC, r.place, r.id
";
const VIDEO_COLUMNS: &str = "
    CAST(v.id AS BIGINT) AS id, CAST(v.round AS BIGINT) AS round,
    CAST(v.permissions AS BIGINT) AS permissions,
    CAST(v.pm_id AS BIGINT) AS pm_id, CAST(v.lo_id AS BIGINT) AS lo_id,
    CAST(v.mg_id AS BIGINT) AS mg_id, CAST(v.mo_id AS BIGINT) AS mo_id,
    v.link, v.description, v.\"case\"
";

fn debater(row: &AnyRow, origin: &str) -> Result<Value, ApiError> {
    let school = school(row, origin)?;
    Ok(serde_json::to_value(Debater::from_row(
        row,
        origin,
        school.as_ref(),
    )?)?)
}

pub(crate) async fn debater_by_id(
    conn: &mut AnyConnection,
    id: i64,
    origin: &str,
) -> Result<Value, ApiError> {
    let query = format!(
        "SELECT {DEBATER_COLUMNS}, {SCHOOL_COLUMNS} FROM core_debater d LEFT JOIN core_school s ON s.id = d.school_id WHERE d.id = $1"
    );
    let row = sqlx::query(AssertSqlSafe(query))
        .bind(id)
        .fetch_one(conn)
        .await?;
    debater(&row, origin)
}

pub(crate) fn labels(round: i64, permissions: i64) -> (Value, Value) {
    let round_label = match round {
        0 => json!("UNKNOWN"),
        1..=5 => json!(round.to_string()),
        14 => json!("6"),
        6 => json!("Varsity Octafinals"),
        7 => json!("Varsity Quarterfinals"),
        8 => json!("Varsity Semifinals"),
        9 => json!("Varsity Finals"),
        10 => json!("Novice Quarterfinals"),
        11 => json!("Novice Semifinals"),
        12 => json!("Novice Finals"),
        13 => json!("Demo Round"),
        _ => json!(round),
    };
    let permission_label = match permissions {
        0 => json!("All"),
        1 => json!("Accounts Only"),
        2 => json!("Debaters in Round"),
        _ => json!(permissions),
    };
    (round_label, permission_label)
}

pub(crate) async fn videos(
    conn: &mut AnyConnection,
    tournament: &Tournament,
    origin: &str,
    user: &User,
    participant: Option<i64>,
) -> Result<Vec<Value>, ApiError> {
    let query = format!("SELECT {VIDEO_COLUMNS} FROM core_video v WHERE v.tournament_id = $1
        AND (v.permissions = 0 OR CAST($2 AS BIGINT) = 1 OR (v.permissions = 1 AND CAST($3 AS BIGINT) = 1))
        AND (CAST($4 AS BIGINT) IS NULL OR $4 IN (v.pm_id, v.mg_id, v.lo_id, v.mo_id))
        ORDER BY v.id");
    let rows = sqlx::query(AssertSqlSafe(query))
        .bind(tournament.id)
        .bind(i64::from(user.can_view_video))
        .bind(i64::from(user.can_view_private_videos))
        .bind(participant)
        .fetch_all(&mut *conn)
        .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut debater_ids = Vec::with_capacity(rows.len() * 4);
    let mut video_ids = Vec::with_capacity(rows.len());
    for row in &rows {
        video_ids.push(row.try_get::<i64, _>("id")?);
        for col in ["pm_id", "mg_id", "lo_id", "mo_id"] {
            debater_ids.push(row.try_get::<i64, _>(col)?);
        }
    }
    debater_ids.sort_unstable();
    debater_ids.dedup();
    let mut people = HashMap::with_capacity(debater_ids.len());
    for chunk in debater_ids.chunks(200) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let query = format!(
            "SELECT {DEBATER_COLUMNS}, {SCHOOL_COLUMNS} FROM core_debater d
            LEFT JOIN core_school s ON s.id = d.school_id WHERE d.id IN ({placeholders})"
        );
        let mut statement = sqlx::query(AssertSqlSafe(query));
        for id in chunk {
            statement = statement.bind(id);
        }
        for row in statement.fetch_all(&mut *conn).await? {
            let id: i64 = row.try_get("id")?;
            people.insert(id, debater(&row, origin)?);
        }
    }
    let order = if origin.is_empty() { "ti.id" } else { "t.id" };
    let mut tags_by_video: HashMap<i64, Vec<String>> = HashMap::with_capacity(video_ids.len());
    for chunk in video_ids.chunks(200) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let query = format!(
            "SELECT CAST(ti.object_id AS BIGINT) AS video_id, t.name
            FROM taggit_tag t JOIN taggit_taggeditem ti ON ti.tag_id = t.id
            JOIN django_content_type ct ON ct.id = ti.content_type_id
            WHERE ct.app_label = 'core' AND ct.model = 'video' AND ti.object_id IN ({placeholders})
            ORDER BY ti.object_id, {order}"
        );
        let mut statement = sqlx::query(AssertSqlSafe(query));
        for id in chunk {
            statement = statement.bind(id);
        }
        for row in statement.fetch_all(&mut *conn).await? {
            tags_by_video
                .entry(row.try_get("video_id")?)
                .or_default()
                .push(row.try_get("name")?);
        }
    }
    let mut videos = Vec::with_capacity(rows.len());
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let round: i64 = row.try_get("round")?;
        let permissions: i64 = row.try_get("permissions")?;
        let (round_label, permission_label) = labels(round, permissions);
        let mut participants = serde_json::Map::with_capacity(4);
        for (role, col) in [
            ("pm", "pm_id"),
            ("mg", "mg_id"),
            ("lo", "lo_id"),
            ("mo", "mo_id"),
        ] {
            let person_id: i64 = row.try_get(col)?;
            let person = people.get(&person_id).cloned().ok_or(ApiError::Database)?;
            participants.insert(role.into(), person);
        }
        let tags = tags_by_video.remove(&id).unwrap_or_default();
        videos.push(json!({
            "id": id, "round": round_label, "round_code": round,
            "link": row.try_get::<&str, _>("link")?,
            "description": row.try_get::<&str, _>("description")?,
            "case": row.try_get::<&str, _>("case")?,
            "permissions": permission_label, "tournament": tournament,
            "participants": participants,
            "tags": tags, "url": format!("{origin}/core/videos/{id}"),
        }));
    }
    Ok(videos)
}

fn division_label(division: i64) -> &'static str {
    if division == 1 { "Varsity" } else { "Novice" }
}

/// Keep both lists as recorded at recovered events. The same applies when
/// a non-scoring supplement adds a novice award or a varsity finish for
/// a novice pair. Re-applying the exclusion can erase a published winner.
/// A stray varsity entry must not change an otherwise ordinary novice list.
async fn team_awards(
    conn: &mut AnyConnection,
    tournament: &Tournament,
    origin: &str,
) -> Result<(Vec<Value>, Vec<Value>, Vec<i64>), ApiError> {
    let rows = sqlx::query(AWARDS)
        .bind(tournament.id)
        .fetch_all(&mut *conn)
        .await?;
    let mut team_ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get("team_id"))
        .collect::<Result<_, _>>()?;
    team_ids.sort_unstable();
    team_ids.dedup();
    let all_members = crate::team_profile::members_for(&mut *conn, &team_ids, origin).await?;
    let empty_members = Vec::new();
    // AWARDS is ordered varsity first. Decide how to handle the whole
    // novice list before omitting an overlap or adjusting any lower place.
    let mut as_recorded = tournament.recovered;
    let mut varsity_ids = HashSet::new();
    let mut supplemental_varsity = HashSet::new();
    for row in &rows {
        let team_id = row.try_get::<i64, _>("team_id")?;
        let supplemental = row.try_get::<i64, _>("scoring")? == 0;
        if row.try_get::<i64, _>("division")? == 1 {
            varsity_ids.insert(team_id);
            if supplemental {
                supplemental_varsity.insert(team_id);
            }
        } else if supplemental || supplemental_varsity.contains(&team_id) {
            as_recorded = true;
            break;
        }
    }
    let mut varsity = Vec::new();
    let mut novice = Vec::new();
    let mut listed_in_varsity = Vec::new();
    for row in rows {
        let division = row.try_get::<i64, _>("division")?;
        let team_id = row.try_get::<i64, _>("team_id")?;
        let place: i64 = row.try_get("place")?;
        if !as_recorded && division == 0 && varsity_ids.contains(&team_id) {
            listed_in_varsity.push(place);
            continue;
        }
        let people = all_members.get(&team_id).unwrap_or(&empty_members);
        let team = Team::new(
            team_id,
            row.try_get("team_name")?,
            hybrid(people),
            people,
            origin,
        );
        let result = json!({
            "id": row.try_get::<i64, _>("id")?, "place": place,
            "place_display": tournament_place(place, &tournament.season),
            "type": division_label(division), "type_code": division,
            "ghost_points": row.try_get::<i64, _>("ghost")? != 0,
            "team": team, "tournament": tournament,
        });
        if division == 1 {
            varsity.push(result);
        } else {
            novice.push(result);
        }
    }
    Ok((varsity, novice, listed_in_varsity))
}

async fn speaker_awards(
    conn: &mut AnyConnection,
    tournament: &Tournament,
    origin: &str,
) -> Result<(Vec<Value>, Vec<Value>), ApiError> {
    let query = speaker_rank_query("s.tournament_id = $1", SPEAKERS)
        .replace("{debater}", DEBATER_COLUMNS)
        .replace("{school}", SCHOOL_COLUMNS);
    let rows = sqlx::query(AssertSqlSafe(query))
        .bind(tournament.id)
        .fetch_all(conn)
        .await?;
    let mut varsity = Vec::new();
    let mut novice = Vec::new();
    for row in &rows {
        let division = row.try_get::<i64, _>("division")?;
        let place = row.try_get::<i64, _>("place")?;
        let tie = row.try_get::<i64, _>("tie")? != 0;
        let tie_display = row.try_get::<i64, _>("tie_display")? != 0;
        let display_place = row.try_get::<i64, _>("display_place")?;
        let payload = json!({
            "id": row.try_get::<i64, _>("result_id")?, "place": place,
            "type": division_label(division), "type_code": division, "tie": tie,
            "debater": debater(row, origin)?, "tournament": tournament,
            "display_place": display_place, "tie_display": tie_display,
        });
        if division == 1 {
            varsity.push(payload);
        } else {
            novice.push(payload);
        }
    }
    Ok((varsity, novice))
}

pub(crate) async fn tournament(
    conn: &mut AnyConnection,
    id: i64,
    origin: &str,
) -> Result<Tournament, ApiError> {
    let row = sqlx::query(AssertSqlSafe(
        TOURNAMENT.replace("{columns}", TOURNAMENT_COLUMNS),
    ))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(ApiError::NotFound("Tournament not found"))?;
    Ok(Tournament::from_row(&row, origin)?)
}

async fn load(
    state: &AppState,
    id: i64,
    origin: &str,
    user: &User,
    path: &str,
) -> Result<Value, ApiError> {
    let mut tx = read_transaction(&state.pool).await?;
    let tournament = tournament(&mut tx, id, origin).await?;
    let (varsity, novice, _) = team_awards(&mut tx, &tournament, origin).await?;
    let (varsity_speakers, novice_speakers) = speaker_awards(&mut tx, &tournament, origin).await?;
    let has_rounds = sqlx::query_scalar::<_, i64>(
        "
        SELECT CAST(CASE WHEN EXISTS (SELECT 1 FROM core_round WHERE tournament_id = $1)
                         THEN 1 ELSE 0 END AS BIGINT)
    ",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?
        != 0;
    let mut team_tab_cards = Vec::new();
    if has_rounds && user.is_authenticated {
        for card in tournament_cards(&mut tx, id, origin, ScoreColumns::Recorded).await? {
            let people = &card.people;
            let team = Team::new(card.id, &card.name, hybrid(people), people, origin);
            team_tab_cards.push(json!({"team": team, "tab_card": card.rounds}));
        }
    }
    let videos = videos(&mut tx, &tournament, origin, user, None).await?;
    tx.commit().await?;
    Ok(json!({
        "tournament": tournament,
        "team_awards": {"varsity": varsity, "novice": novice},
        "speaker_awards": {"varsity": varsity_speakers, "novice": novice_speakers},
        "tab_cards_available": has_rounds, "team_tab_cards": team_tab_cards,
        "videos": videos, "links": {"self": proxy_url(origin, path)},
    }))
}

pub(crate) async fn detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    user: Option<Extension<User>>,
) -> Response {
    if !is_django_integer(&id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(id) = id.parse() else {
        return json_error(StatusCode::NOT_FOUND, "Tournament not found");
    };
    let Some(origin) = state.origin(&headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Extension(user) = user.unwrap_or_default();
    let path = uri
        .path_and_query()
        .map(|path| path.as_str())
        .unwrap_or_default();
    match load(&state, id, &origin, &user, path).await {
        Ok(result) => api_response(Json(result)),
        Err(ApiError::NotFound(detail)) => json_error(StatusCode::NOT_FOUND, detail),
        Err(_) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error."),
    }
}

pub(crate) async fn detail_options(Path(id): Path<String>) -> Response {
    if !is_django_integer(&id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    options(
        "Tournament Detail Api",
        "Provide tournament metadata, awards, speaker results, tab cards, and videos.",
    )
}

pub(crate) async fn page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    use axum::{http::header, response::Html};
    let Some(id) = id.parse::<i64>().ok().filter(|_| is_django_integer(&id)) else {
        return crate::routing::missing_route(&uri);
    };
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let notices = state
        .secret
        .as_deref()
        .map(|secret| crate::flash::alerts(&headers, secret))
        .unwrap_or_default();
    match html(&state, &user, id, &uri, &notices, None).await {
        Ok(html) => {
            let mut response = ([(header::VARY, "Cookie")], Html(html)).into_response();
            if !notices.is_empty() {
                let secure = state
                    .origin(&headers)
                    .is_some_and(|origin| origin.starts_with("https://"));
                crate::flash::clear(&mut response, secure);
            }
            response
        }
        Err(ApiError::NotFound(_)) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn html(
    state: &AppState,
    user: &User,
    id: i64,
    uri: &axum::http::Uri,
    messages: &[crate::flash::Alert],
    editing: Option<minijinja::Value>,
) -> Result<String, ApiError> {
    let mut tx = read_transaction(&state.pool).await?;
    let tournament = tournament(&mut tx, id, "").await?;
    let (varsity_team_results, mut novice_team_results, listed_in_varsity) =
        team_awards(&mut tx, &tournament, "").await?;
    // Only move past an actual exclusion. Missing places never close up.
    for row in &mut novice_team_results {
        let place = row["place"].as_i64().unwrap_or_default();
        let skipped = listed_in_varsity
            .iter()
            .filter(|&&varsity| varsity < place)
            .count();
        row["place"] = (place - i64::try_from(skipped).unwrap_or_default()).into();
    }
    let (mut varsity_speaker_results, mut novice_speaker_results) =
        speaker_awards(&mut tx, &tournament, "").await?;
    for row in varsity_speaker_results
        .iter_mut()
        .chain(novice_speaker_results.iter_mut())
    {
        row["place"] = row["display_place"].clone();
        row["tie"] = row["tie_display"].clone();
    }
    let autoquals = if tournament.no_team_points {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(DISTINCT debater_id) FROM core_qual
             WHERE tournament_id=$1 AND qual_type>0",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        0
    };
    let recipients_rows = sqlx::query(
        "
        SELECT CAST(d.id AS BIGINT) AS id, d.first_name, d.last_name
        FROM core_tournamentautoqual a JOIN core_debater d ON d.id = a.debater_id
        WHERE a.tournament_id = $1 ORDER BY d.last_name, d.first_name, d.id
    ",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let mut recipients = Vec::new();
    for row in recipients_rows {
        let id: i64 = row.try_get("id")?;
        let first: &str = row.try_get("first_name")?;
        let last: &str = row.try_get("last_name")?;
        recipients.push(json!({"debater": {"name":format!("{first} {last}").trim(), "url":format!("/core/debaters/{id}")}}));
    }
    // The historical tournament table lists titles and participants. Links to
    // videos are resolved by the video view, which checks access separately.
    let visible_metadata_user = User {
        can_view_video: true,
        ..User::default()
    };
    let mut metadata = videos(&mut tx, &tournament, "", &visible_metadata_user, None).await?;
    for row in &mut metadata {
        if let Some(map) = row.as_object_mut() {
            map.remove("link");
            map.remove("case");
            map.remove("description");
        }
        for role in ["pm", "mg", "lo", "mo"] {
            row[role] = row["participants"][role].clone();
        }
        row["tags"] = json!(
            row["tags"]
                .as_array()
                .map(|tags| tags
                    .iter()
                    .map(|name| json!({"name":name}))
                    .collect::<Vec<_>>())
                .unwrap_or_default()
        );
    }
    let archive_available = editing.is_none() && crate::tab_cards::available(&mut tx, id).await?;
    let forum_linked = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_tournament WHERE id=$1 AND forum_publication_id IS NOT NULL",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?
        != 0;
    let tab_cards_search_enabled = state.tournament_tab_card_search || forum_linked;
    let mut teams = Vec::new();
    if tab_cards_search_enabled && user.is_authenticated && editing.is_none() {
        for card in tournament_cards(&mut tx, id, "", ScoreColumns::BothSpeakers).await? {
            teams.push(json!([{"id": card.id, "name": card.name}, card.rounds]));
        }
    }
    tx.commit().await?;
    let mut buttons = Vec::new();
    for (permission, name, suffix, class) in [
        ("remove_tournament", "Delete", "delete", "btn-danger"),
        ("change_tournament", "Edit", "edit", "btn-info"),
    ] {
        if editing.is_none() && session::has_permission(&state.pool, user, permission).await? {
            buttons.push(json!({"name":name,"class":class,"href":format!("/core/tournaments/{id}/{suffix}")}));
        }
    }
    let perms = if session::has_permission(&state.pool, user, "change_tournament").await? {
        vec!["core.change_tournament"]
    } else {
        Vec::new()
    };
    let ctx = crate::web::base_context(state, user, uri);
    let specific = minijinja::context! {
        object => tournament,
        hosts => tournament.hosts(),
        no_speaker_points => tournament.no_speaker_points,
        no_team_points => tournament.no_team_points,
        autoquals,
        perms,
        buttons => crate::web::from_json_slice(&buttons),
        recipients => crate::web::from_json_slice(&recipients),
        varsity_team_results => crate::web::from_json_slice(&varsity_team_results),
        novice_team_results => crate::web::from_json_slice(&novice_team_results),
        varsity_speaker_results => crate::web::from_json_slice(&varsity_speaker_results),
        novice_speaker_results => crate::web::from_json_slice(&novice_speaker_results),
        videos => crate::web::from_json_slice(&metadata),
        archive_available, tab_cards_search_enabled, tab_cards_available => !teams.is_empty(),
        teams => crate::web::from_json_slice(&teams),
        messages,
    };
    let rendered = match editing {
        Some(form) => crate::web::render(
            "tournaments/update.html",
            minijinja::context! {..form,..specific,..ctx},
        ),
        None => crate::web::render_direct(
            "tournaments/detail.html",
            minijinja::context! {..specific,..ctx},
        ),
    };
    rendered.map_err(|error| {
        eprintln!("Tournament template failed: {error}");
        ApiError::Serialization
    })
}
