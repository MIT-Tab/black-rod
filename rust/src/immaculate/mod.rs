mod catalog;
mod generate;
mod near_miss;
pub(crate) mod practice;
mod scoring;

use std::collections::{BTreeMap, HashSet};

use axum::{
    Json,
    extract::{OriginalUri, Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
};
use chrono::{DateTime, Datelike, Days, FixedOffset, NaiveDate, Utc};
use minijinja::context;
use scoring::{Board, CELLS, Guess, breakdown, person_key, solved};
use serde_json::{Value, json};
use sqlx::{Any, AnyConnection, AnyPool, AssertSqlSafe, Executor, Row};
use tokio_stream::StreamExt;
use unicode_casefold::UnicodeCaseFold;
use uuid::Uuid;

use crate::{ApiError, AppState, flash, login, session, web};

const BOARD: &str = "
    SELECT CAST(id AS BIGINT) AS id, CAST(date AS TEXT) AS day, CAST(rows AS TEXT) AS rows,
        CAST(columns AS TEXT) AS columns, CAST(answers AS TEXT) AS answers,
        CAST(aliases AS TEXT) AS aliases, CAST(clue_memberships AS TEXT) AS memberships
    FROM core_immaculategridboard WHERE CAST(date AS TEXT) = $1 AND replaced_at IS NULL
";
const PLAY: &str = "
    SELECT CAST(guesses AS TEXT) FROM core_immaculategridplay WHERE board_id = $1 AND user_id = $2
";
const RANKINGS: &str = "
    SELECT CAST(b.date AS TEXT) AS day, CAST(p.user_id AS BIGINT) AS id,
           CAST(p.guesses AS TEXT) AS guesses, u.username, u.first_name, u.last_name, u.grid_incognito_key
    FROM core_immaculategridplay p JOIN core_immaculategridboard b ON b.id = p.board_id
    JOIN core_user u ON u.id = p.user_id
    WHERE CAST(b.date AS TEXT) BETWEEN $1 AND $2 AND b.replaced_at IS NULL
";
const PLAYER: &str = "
    SELECT CAST(p.user_id AS BIGINT) AS id, CAST(p.guesses AS TEXT) AS guesses, u.username, u.first_name, u.last_name, u.grid_incognito_key
    FROM core_immaculategridplay p JOIN core_user u ON p.user_id = u.id
    WHERE p.board_id = $1 AND COALESCE(u.grid_incognito_key, CAST(u.id AS TEXT)) = $2
";
const PERSON: &str = "
    SELECT CAST(d.id AS BIGINT) AS id, CAST(d.alias_group_id AS BIGINT) AS alias_group,
        TRIM(d.first_name || ' ' || d.last_name) AS name, COALESCE(s.name, '') AS school
    FROM core_debater d LEFT JOIN core_school s ON s.id = d.school_id
    WHERE NOT d.temporary AND NOT d.synthetic
";

pub(super) fn game_day() -> NaiveDate {
    game_day_at(Utc::now())
}

fn game_day_at(now: DateTime<Utc>) -> NaiveDate {
    now.with_timezone(&FixedOffset::west_opt(5 * 3600).unwrap())
        .date_naive()
}

fn week_start(day: NaiveDate) -> NaiveDate {
    day - Days::new(u64::from(day.weekday().num_days_from_monday()))
}

fn uncached(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("max-age=0, no-cache, no-store, must-revalidate, private"),
    );
    response
}

fn render(
    state: &AppState,
    user: &session::User,
    uri: &Uri,
    template: &str,
    data: Value,
    status: StatusCode,
) -> Response {
    let common = web::base_context(state, user, uri);
    let data = minijinja::Value::from_serialize(data);
    match web::render(template, context! { ..data, ..common }) {
        Ok(html) => uncached((status, [(header::VARY, "Cookie")], Html(html)).into_response()),
        Err(error) => {
            eprintln!("Immaculate Grid template failed: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn board<'a>(
    executor: impl Executor<'a, Database = Any>,
    day: NaiveDate,
) -> Result<Option<Board>, ApiError> {
    let row = sqlx::query(BOARD)
        .bind(day.to_string())
        .fetch_optional(executor)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let id: i64 = row.try_get("id")?;
    let grid = Board {
        id: id as u128,
        date: day,
        rows: serde_json::from_str(row.try_get("rows")?)?,
        columns: serde_json::from_str(row.try_get("columns")?)?,
        answers: serde_json::from_str(row.try_get("answers")?)?,
        aliases: serde_json::from_str(row.try_get("aliases")?)?,
        clue_memberships: serde_json::from_str(row.try_get("memberships")?)?,
    };
    Ok(grid.valid_shape().then_some(grid))
}

async fn visible_on(conn: &mut AnyConnection, board: &Board) -> Result<bool, ApiError> {
    let subjects: HashSet<_> = board
        .rows
        .iter()
        .chain(&board.columns)
        .filter_map(|clue| clue.subject.as_deref())
        .collect();
    for subject in subjects {
        let Some(prefix) = subject.get(..1) else {
            return Ok(false);
        };
        let Ok(id) = subject[1..].parse::<i64>() else {
            return Ok(false);
        };
        let field = match prefix {
            "d" => "d.id",
            "a" => "d.alias_group_id",
            _ => return Ok(false),
        };
        let query = format!("
            SELECT CAST(CASE WHEN EXISTS (
                SELECT 1 FROM core_debater d WHERE {field} = $1 AND NOT d.synthetic AND NOT d.temporary
                AND NOT EXISTS (
                    SELECT 1 FROM core_immaculategridhiddendebater h JOIN core_debater hd ON hd.id = h.debater_id
                    WHERE hd.id = d.id OR (hd.alias_group_id IS NOT NULL AND hd.alias_group_id = d.alias_group_id)
                )
            ) THEN 1 ELSE 0 END AS BIGINT)
        ");
        if sqlx::query_scalar::<_, i64>(AssertSqlSafe(query))
            .bind(id)
            .fetch_one(&mut *conn)
            .await?
            == 0
        {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn clues_visible(pool: &AnyPool, board: &Board) -> Result<bool, ApiError> {
    let mut conn = pool.acquire().await?;
    visible_on(&mut conn, board).await
}

async fn guesses(pool: &AnyPool, board: u128, user: i64) -> Result<Vec<Guess>, ApiError> {
    let play = sqlx::query_scalar::<_, String>(PLAY)
        .bind(board as i64)
        .bind(user)
        .fetch_optional(pool)
        .await?;
    Ok(play
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default())
}

fn player_name(row: &sqlx::any::AnyRow, id: i64) -> Result<String, sqlx::Error> {
    if row
        .try_get::<Option<&str>, _>("grid_incognito_key")?
        .is_some()
    {
        return Ok("Incognito".to_owned());
    }
    let first: &str = row.try_get("first_name")?;
    let last: &str = row.try_get("last_name")?;
    let name = format!("{first} {last}");
    if !name.trim().is_empty() {
        return Ok(name.trim().to_owned());
    }
    let username: &str = row.try_get("username")?;
    Ok(if username.contains('@') {
        format!("Player {id}")
    } else {
        username.to_owned()
    })
}

fn score_row(id: i64, name: &str, board_key: &str, day: &str, score: scoring::Score) -> Value {
    let mut row = serde_json::to_value(score).expect("finite grid score");
    row["id"] = json!(id);
    row["name"] = json!(name);
    row["day"] = json!(day);
    row["board_key"] = json!(board_key);
    row
}

fn rank(rows: &mut [Value], viewer: i64) {
    rows.sort_by(|a, b| {
        b["score"]
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&a["score"].as_f64().unwrap_or_default())
            .then_with(|| {
                a["name"]
                    .as_str()
                    .unwrap_or_default()
                    .case_fold()
                    .collect::<String>()
                    .cmp(
                        &b["name"]
                            .as_str()
                            .unwrap_or_default()
                            .case_fold()
                            .collect::<String>(),
                    )
            })
            .then_with(|| a["id"].as_i64().cmp(&b["id"].as_i64()))
            .then_with(|| a["day"].as_str().cmp(&b["day"].as_str()))
    });
    let mut last = None;
    let mut place = 0;
    for (position, row) in rows.iter_mut().enumerate() {
        let score = row["score"].as_f64();
        if score != last {
            place = position + 1;
            last = score;
        }
        row["rank"] = json!(place);
        row["is_viewer"] = json!(row["id"].as_i64() == Some(viewer));
    }
}

struct Rankings {
    today: Vec<Value>,
    week: Vec<Value>,
    days: Vec<String>,
    all_time: Vec<Value>,
    career_total: Vec<Value>,
    career_average: Vec<Value>,
}

#[derive(Default)]
struct WeeklyPlayer {
    name: String,
    board_key: String,
    scores: BTreeMap<String, scoring::Score>,
}

async fn rankings(
    pool: &AnyPool,
    day: NaiveDate,
    viewer: i64,
    all_time: bool,
) -> Result<Rankings, ApiError> {
    let start = week_start(day);
    let dates: Vec<_> = (0..=day.weekday().num_days_from_monday())
        .map(|offset| (start + Days::new(u64::from(offset))).to_string())
        .collect();
    let monday = start.to_string();
    let end = day.to_string();
    let begin = if all_time { "0001-01-01" } else { &monday };
    let mut rows = sqlx::query(RANKINGS).bind(begin).bind(&end).fetch(pool);
    let mut result = Rankings {
        today: Vec::new(),
        week: Vec::new(),
        days: dates,
        all_time: Vec::new(),
        career_total: Vec::new(),
        career_average: Vec::new(),
    };
    let mut career = BTreeMap::<i64, (String, i64, i64)>::new();
    let mut weekly = BTreeMap::<i64, WeeklyPlayer>::new();
    while let Some(row) = rows.next().await {
        let row = row?;
        let play: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
        if play.is_empty() {
            continue;
        }
        let id = row.try_get::<i64, _>("id")?;
        let name = player_name(&row, id)?;
        let date: &str = row.try_get("day")?;
        let board_key = row
            .try_get::<Option<String>, _>("grid_incognito_key")?
            .unwrap_or_else(|| id.to_string());
        let score = breakdown(&play);
        if all_time
            && row
                .try_get::<Option<String>, _>("grid_incognito_key")?
                .is_none()
        {
            let entry = career.entry(id).or_insert_with(|| (name.clone(), 0, 0));
            entry.1 += score.score;
            entry.2 += 1;
        }
        let item = score_row(id, &name, &board_key, date, score);
        if date == end {
            result.today.push(item.clone());
        }
        if date >= monday.as_str() {
            weekly
                .entry(id)
                .or_insert_with(|| WeeklyPlayer {
                    name,
                    board_key,
                    scores: BTreeMap::new(),
                })
                .scores
                .insert(date.to_owned(), score);
        }
        if all_time && score.finished {
            result.all_time.push(item);
            rank(&mut result.all_time, viewer);
            result.all_time.truncate(10);
        }
    }
    for (
        id,
        WeeklyPlayer {
            name,
            board_key,
            scores,
        },
    ) in weekly
    {
        let daily_scores: Vec<_> = result
            .days
            .iter()
            .map(|day| (day, scores.get(day)))
            .collect();
        result.week.push(
            json!({"id":id, "name":name, "board_key":board_key, "daily_scores":daily_scores,
            "score":scores.values().map(|daily| daily.score).sum::<i64>()}),
        );
    }
    for (id, (name, total, games)) in career {
        result
            .career_total
            .push(json!({"id":id, "name":name, "score":total, "games":games}));
        result.career_average.push(
            json!({"id":id, "name":name, "score":total as f64 / games as f64, "games":games}),
        );
    }
    rank(&mut result.career_total, viewer);
    rank(&mut result.career_average, viewer);
    rank(&mut result.today, viewer);
    rank(&mut result.week, viewer);
    Ok(result)
}

async fn current_board(state: &AppState, day: NaiveDate) -> Result<Option<Board>, ApiError> {
    let board = board(&state.pool, day).await?;
    if let Some(board) = board
        && clues_visible(&state.pool, &board).await?
    {
        return Ok(Some(board));
    }
    Ok(None)
}

async fn generate_daily(state: &AppState, day: NaiveDate) -> Result<Option<Board>, ApiError> {
    if let Some(existing) = current_board(state, day).await? {
        return Ok(Some(existing));
    }
    let mut tx = state.pool.begin().await?;
    let date = day.to_string();
    sqlx::query(
        "INSERT INTO core_sitesetting (key, value) VALUES ('immaculate_grid_generation', $1)
        ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(&date)
    .execute(&mut *tx)
    .await?;
    if let Some(existing) = board(&mut *tx, day).await?
        && visible_on(&mut tx, &existing).await?
    {
        tx.commit().await?;
        return Ok(Some(existing));
    }
    let first = (day - Days::new(100)).to_string();
    let last = (day + Days::new(100)).to_string();
    let rows = sqlx::query("
        SELECT CAST(date AS TEXT) AS date, CAST(rows AS TEXT) AS rows, CAST(columns AS TEXT) AS columns
        FROM core_immaculategridboard WHERE CAST(date AS TEXT) BETWEEN $1 AND $2 AND CAST(date AS TEXT) <> $3
    ").bind(&first).bind(&last).bind(&date).fetch_all(&mut *tx).await?;
    let history = rows
        .iter()
        .map(|row| {
            Ok(generate::HistoryBoard {
                date: row
                    .try_get::<&str, _>("date")?
                    .parse()
                    .map_err(|_| ApiError::InvalidStoredDate)?,
                rows: serde_json::from_str(row.try_get("rows")?)?,
                columns: serde_json::from_str(row.try_get("columns")?)?,
            })
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    let catalog = catalog::load(&mut tx, day, &[]).await?;
    let built = tokio::task::spawn_blocking(move || generate::build(day, catalog, &history, None))
        .await
        .map_err(|_| ApiError::Serialization)?;
    let Some(next) = built else {
        return Ok(None);
    };
    if !visible_on(&mut tx, &next).await? {
        return Ok(None);
    }
    let next = save_daily_board(&mut tx, next).await?;
    tx.commit().await?;
    Ok(Some(next))
}

async fn save_daily_board(conn: &mut AnyConnection, mut next: Board) -> Result<Board, ApiError> {
    let date = next.date.to_string();
    sqlx::query(
        "UPDATE core_immaculategridboard SET replaced_at = CURRENT_TIMESTAMP
        WHERE CAST(date AS TEXT) = $1 AND replaced_at IS NULL",
    )
    .bind(&date)
    .execute(&mut *conn)
    .await?;
    let json_sql = if conn.backend_name() == "SQLite" {
        "INSERT INTO core_immaculategridboard (date, rows, columns, answers, aliases, clue_memberships)
         VALUES ($1,$2,$3,$4,$5,$6) RETURNING CAST(id AS BIGINT)"
    } else {
        "INSERT INTO core_immaculategridboard (date, rows, columns, answers, aliases, clue_memberships)
         VALUES (CAST(CAST($1 AS TEXT) AS DATE), CAST(CAST($2 AS TEXT) AS JSONB),
            CAST(CAST($3 AS TEXT) AS JSONB), CAST(CAST($4 AS TEXT) AS JSONB), CAST(CAST($5 AS TEXT) AS JSONB),
            CAST(CAST($6 AS TEXT) AS JSONB)) RETURNING CAST(id AS BIGINT)"
    };
    let memberships = next
        .clue_memberships
        .iter()
        .map(|(key, people)| {
            let mut people: Vec<_> = people.iter().collect();
            people.sort();
            (key, people)
        })
        .collect::<BTreeMap<_, _>>();
    let id = sqlx::query_scalar::<_, i64>(json_sql)
        .bind(&date)
        .bind(serde_json::to_string(&next.rows)?)
        .bind(serde_json::to_string(&next.columns)?)
        .bind(serde_json::to_string(&next.answers)?)
        .bind(serde_json::to_string(&next.aliases)?)
        .bind(serde_json::to_string(&memberships)?)
        .fetch_one(conn)
        .await?;
    next.id = id as u128;
    Ok(next)
}

async fn stored_daily_view(
    pool: &AnyPool,
    day: NaiveDate,
    user: i64,
) -> Result<Option<(Board, Vec<Guess>)>, ApiError> {
    let mut conn = pool.acquire().await?;
    let answer_shape = if conn.backend_name() == "SQLite" {
        "json_array_length(b.answers) = 9"
    } else {
        "CASE WHEN jsonb_typeof(b.answers) = 'array' THEN jsonb_array_length(b.answers) = 9 ELSE FALSE END"
    };
    let query = format!(
        "SELECT CAST(b.id AS BIGINT) AS id, CAST(b.rows AS TEXT) AS rows,
         CAST(b.columns AS TEXT) AS columns, CAST(p.guesses AS TEXT) AS guesses
         FROM core_immaculategridboard b
         LEFT JOIN core_immaculategridplay p ON p.board_id=b.id AND p.user_id=$2
         WHERE CAST(b.date AS TEXT)=$1 AND b.replaced_at IS NULL AND ({answer_shape})"
    );
    let Some(row) = sqlx::query(AssertSqlSafe(query))
        .bind(day.to_string())
        .bind(user)
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(None);
    };
    let id: i64 = row.try_get("id")?;
    let mut board = Board {
        id: id as u128,
        date: day,
        rows: serde_json::from_str(row.try_get("rows")?)?,
        columns: serde_json::from_str(row.try_get("columns")?)?,
        answers: vec![Default::default(); CELLS],
        aliases: Default::default(),
        clue_memberships: Default::default(),
    };
    if !board.valid_shape() || !visible_on(&mut conn, &board).await? {
        return Ok(None);
    }
    let guesses: Vec<Guess> = row
        .try_get::<Option<&str>, _>("guesses")?
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    if guesses.iter().any(|guess| guess.score.is_some()) {
        // The saved scores determine progress. Only rarity display needs the published answer maps.
        let Some(answers) = sqlx::query_scalar::<_, String>(
            "SELECT CAST(answers AS TEXT) FROM core_immaculategridboard WHERE id=$1 AND replaced_at IS NULL",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        board.answers = serde_json::from_str(&answers)?;
    }
    Ok(board.valid_shape().then_some((board, guesses)))
}

async fn daily_data(
    state: &AppState,
    day: NaiveDate,
    user: i64,
) -> Result<Option<Value>, ApiError> {
    let (board, guesses) = match stored_daily_view(&state.pool, day, user).await? {
        Some(view) => view,
        None => {
            let Some(board) = generate_daily(state, day).await? else {
                return Ok(None);
            };
            let guesses = guesses(&state.pool, board.id, user).await?;
            (board, guesses)
        }
    };
    let ranks = rankings(&state.pool, day, user, false).await?;
    let mut result = scoring::grid(&board, &guesses, false);
    result["today_leaders"] = json!(ranks.today.into_iter().take(3).collect::<Vec<_>>());
    result["week_leaders"] = json!(ranks.week.into_iter().take(3).collect::<Vec<_>>());
    result["week_days"] = json!(ranks.days);
    Ok(Some(result))
}

pub(crate) async fn daily(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(user_id) = user.id else {
        return uncached(login::redirect_to_login(&uri));
    };
    let Some(secret) = state.secret.as_deref() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let date = game_day();
    let (mut data, status) = match daily_data(&state, date, user_id).await {
        Ok(Some(data)) => (data, StatusCode::OK),
        Ok(None) => (
            json!({"day": date.to_string()}),
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        Err(error) => {
            eprintln!("Daily grid failed: {error:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let Ok((csrf, token)) = login::csrf_tokens(&headers) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let secure = state
        .origin(&headers)
        .is_some_and(|value| value.starts_with("https://"));
    let messages = flash::messages(&headers, secret);
    let Ok(incognito_key) = sqlx::query_scalar::<_, Option<String>>(
        "SELECT grid_incognito_key FROM core_user WHERE id = $1",
    )
    .bind(user_id)
    .fetch_one(&state.pool)
    .await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    data["incognito_enabled"] = json!(incognito_key.is_some());
    data["csrf"] = json!(token);
    data["messages"] = json!(messages);
    let mut response = render(
        &state,
        &user,
        &uri,
        "immaculate_grid/grid.html",
        data,
        status,
    );
    login::set_csrf_cookie(&mut response, &csrf, secure);
    if !messages.is_empty() {
        flash::clear(&mut response, secure);
    }
    response
}

pub(crate) async fn incognito(State(state): State<AppState>, request: Request) -> Response {
    let Ok(user) = session::user(&state.pool, request.headers(), state.secret.as_deref()).await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(user_id) = user.id else {
        return uncached(login::redirect_to_login(request.uri()));
    };
    let Some(origin) = state.origin(request.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (parts, body) = request.into_parts();
    let form = match login::parse_form(&parts.headers, body, 4096).await {
        Ok(fields) => fields,
        Err(status) => return status.into_response(),
    };
    if !login::csrf_valid(
        &parts.headers,
        form.get("csrfmiddlewaretoken").map(String::as_str),
        &origin,
    ) {
        return login::csrf_failure();
    }
    let result = match form.get("incognito").map(String::as_str) {
        Some("on") => sqlx::query(
            "UPDATE core_user SET grid_incognito_key = $1 WHERE id = $2 AND grid_incognito_key IS NULL",
        )
        .bind(Uuid::new_v4().simple().to_string())
        .bind(user_id)
        .execute(&state.pool)
        .await,
        Some("off") => sqlx::query("UPDATE core_user SET grid_incognito_key = NULL WHERE id = $1")
            .bind(user_id)
            .execute(&state.pool)
            .await,
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    if let Err(error) = result {
        eprintln!("Grid incognito setting failed: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    uncached((StatusCode::FOUND, [(header::LOCATION, "/immaculate-grid/")]).into_response())
}

pub(crate) async fn leaderboard(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(id) = user.id else {
        return uncached(login::redirect_to_login(&uri));
    };
    let day = game_day();
    let Ok(rankings) = rankings(&state.pool, day, id, true).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(active_board) = board(&state.pool, day).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut can_view = false;
    if let Some(board) = active_board {
        let Ok(guesses) = guesses(&state.pool, board.id, id).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        can_view = solved(&guesses).len() == CELLS;
    }
    render(
        &state,
        &user,
        &uri,
        "immaculate_grid/leaderboard.html",
        json!({
            "day":day.to_string(), "today_leaders": rankings.today, "week_leaders": rankings.week,
            "week_days": rankings.days, "all_time_leaders": rankings.all_time, "can_view_boards": can_view,
            "career_total_leaders": rankings.career_total, "career_average_leaders": rankings.career_average,
            "infinite_leaders": match practice::rankings(&state.pool, id).await {
                Ok(leaders) => leaders,
                Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            },
        }),
        StatusCode::OK,
    )
}

pub(crate) async fn player_board(
    State(state): State<AppState>,
    Path(player_key): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    player_board_on(&state, &player_key, &uri, &headers, game_day()).await
}

async fn player_board_on(
    state: &AppState,
    player_key: &str,
    uri: &Uri,
    headers: &HeaderMap,
    today: NaiveDate,
) -> Response {
    let Ok(user) = session::user(&state.pool, headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(viewer) = user.id else {
        return uncached(login::redirect_to_login(uri));
    };
    let filter = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == "day")
        .last();
    let day = filter.map_or_else(|| Ok(today), |(_, day)| day.parse::<NaiveDate>());
    let Ok(day) = day else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !(week_start(today)..=today).contains(&day) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let board = match current_board(state, day).await {
        Ok(Some(board)) => board,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if day == today {
        let Ok(viewer_guesses) = guesses(&state.pool, board.id, viewer).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        if solved(&viewer_guesses).len() != CELLS {
            return uncached(
                (
                    StatusCode::FORBIDDEN,
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    "Finish all nine squares on today's board to view other players' boards.",
                )
                    .into_response(),
            );
        }
    }
    let row = match sqlx::query(PLAYER)
        .bind(board.id as i64)
        .bind(player_key)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let Ok(play) = serde_json::from_str::<Vec<Guess>>(row.get("guesses")) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if play.is_empty() {
        return uncached(
            (
                StatusCode::FOUND,
                [(header::LOCATION, "/immaculate-grid/leaderboard/")],
            )
                .into_response(),
        );
    }
    let Ok(player) = row.try_get::<i64, _>("id") else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut data = scoring::grid(&board, &play, false);
    let Ok(name) = player_name(&row, player) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    data["player_name"] = json!(name);
    data["read_only"] = json!(true);
    data["own_board"] = json!(viewer == player);
    if viewer != player {
        data["miss_names"] = Value::Null;
    }
    render(
        state,
        &user,
        uri,
        "immaculate_grid/player_board.html",
        data,
        StatusCode::OK,
    )
}

fn like(value: &str) -> String {
    value
        .replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_")
}

async fn search_names(pool: &AnyPool, query: &str) -> Result<Vec<Value>, ApiError> {
    let words: Vec<_> = query.split_whitespace().collect();
    let mut sql = format!("SELECT * FROM ({PERSON}) p WHERE 1=1");
    for index in 0..words.len() {
        sql.push_str(&format!(
            " AND LOWER(p.name) LIKE LOWER(${}) ESCAPE '!'",
            index + 1
        ));
    }
    sql.push_str(&format!(
        " ORDER BY CASE WHEN LOWER(p.name) = LOWER(${}) THEN 0
        WHEN LOWER(p.name) LIKE LOWER(${}) ESCAPE '!' THEN 1 ELSE 2 END, LOWER(p.name), p.id",
        words.len() + 1,
        words.len() + 2
    ));
    let mut statement = sqlx::query(AssertSqlSafe(sql));
    for word in words {
        statement = statement.bind(format!("%{}%", like(word)));
    }
    let mut rows = statement
        .bind(query)
        .bind(format!("{}%", like(query)))
        .fetch(pool);
    let mut people = HashSet::new();
    let mut results = Vec::new();
    while let Some(row) = rows.next().await {
        let row = row?;
        let id = row.try_get("id")?;
        let person = person_key(id, row.try_get("alias_group")?);
        if people.insert(person.clone()) {
            results.push(
                json!({"id":id, "person":person, "name":row.try_get::<&str,_>("name")?,
                "school":row.try_get::<&str,_>("school")?}),
            );
        }
        if results.len() == 12 {
            break;
        }
    }
    Ok(results)
}

pub(crate) async fn search(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if !user.is_authenticated {
        return uncached(login::redirect_to_login(&uri));
    }
    let query: String = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == "q")
        .last()
        .map(|(_, value)| value.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect();
    let results = if query.chars().count() < 2 {
        Vec::new()
    } else {
        match search_names(&state.pool, &query).await {
            Ok(results) => results,
            Err(error) => {
                eprintln!("Grid search failed: {error:?}");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    };
    uncached(Json(json!({"results":results})).into_response())
}

async fn pick_guess(
    pool: &AnyPool,
    board: &Board,
    guesses: &[Guess],
    debater: Option<i64>,
    cell: usize,
    attempts: usize,
) -> Result<Result<Guess, &'static str>, ApiError> {
    let Some(debater) = debater else {
        if let Some(issue) =
            scoring::guess_issue(guesses, attempts, cell, &HashSet::new(), &HashSet::new())
        {
            return Ok(Err(issue));
        }
        let choice = answer_profiles(pool, board, cell)
            .await?
            .into_iter()
            .min_by_key(|profile| (profile.score, profile.id));
        return Ok(choice
            .map(|profile| Guess {
                cell,
                person: profile.person,
                debater_id: Some(profile.id),
                name: profile.name,
                score: Some(0),
            })
            .ok_or("There is no available answer to reveal for that square."));
    };
    let candidate = sqlx::query(AssertSqlSafe(format!("{PERSON} AND d.id = $1")))
        .bind(debater)
        .fetch_optional(pool)
        .await?;
    let Some(candidate) = candidate else {
        return Ok(Err(
            "Choose a square and select a debater from the search results.",
        ));
    };
    let group = candidate.try_get::<Option<i64>, _>("alias_group")?;
    let profiles = if let Some(group) = group {
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(id AS BIGINT) FROM core_debater WHERE alias_group_id = $1",
        )
        .bind(group)
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect()
    } else {
        HashSet::from([debater])
    };
    let mut people = HashSet::from([person_key(debater, group)]);
    for id in &profiles {
        people.insert(person_key(*id, None));
        if let Some(person) = board.aliases.get(id) {
            people.insert(person.clone());
        }
    }
    if let Some(issue) = scoring::guess_issue(guesses, attempts, cell, &people, &profiles) {
        return Ok(Err(issue));
    }
    let person = board.person(debater, group);
    let score = board.answers[cell].get(&person).copied();
    Ok(Ok(Guess {
        cell,
        person,
        debater_id: Some(debater),
        score,
        name: candidate.try_get("name")?,
    }))
}

fn submitted_debater(give_up: &str, debater: &str) -> Result<Option<i64>, std::num::ParseIntError> {
    if give_up == "1" {
        Ok(None)
    } else {
        debater.parse().map(Some)
    }
}

async fn write_guess(
    pool: &AnyPool,
    board: u128,
    user: i64,
    existing: Option<String>,
    guesses: Vec<Guess>,
) -> Result<bool, ApiError> {
    let sqlite = pool.connect_options().database_url.scheme() == "sqlite";
    // Django's SQLite JSONField equality compares the serialized text.
    let document = if sqlite {
        crate::django_json::encode(&guesses)?
    } else {
        serde_json::to_string(&guesses)?
    };
    let value = if sqlite {
        "$3"
    } else {
        "CAST(CAST($3 AS TEXT) AS JSONB)"
    };
    let sql = if existing.is_some() {
        format!("UPDATE core_immaculategridplay SET guesses = {value}
            WHERE board_id = $1 AND user_id = $2 AND CAST(guesses AS TEXT) = $4
            AND EXISTS (SELECT 1 FROM core_immaculategridboard b WHERE b.id = $1 AND b.replaced_at IS NULL)")
    } else {
        format!("INSERT INTO core_immaculategridplay (board_id, user_id, guesses)
            SELECT $1, $2, {value} FROM core_immaculategridboard b WHERE b.id = $1 AND b.replaced_at IS NULL
            ON CONFLICT (board_id, user_id) DO NOTHING")
    };
    let query = sqlx::query(AssertSqlSafe(sql))
        .bind(board as i64)
        .bind(user)
        .bind(document);
    let query = if let Some(old) = existing {
        query.bind(old)
    } else {
        query
    };
    Ok(query.execute(pool).await?.rows_affected() == 1)
}

fn redirect_with_message(
    path: &'static str,
    message: Option<&str>,
    headers: &HeaderMap,
    secret: &[u8],
    secure: bool,
) -> Response {
    let mut response = uncached((StatusCode::FOUND, [(header::LOCATION, path)]).into_response());
    if let Some(message) = message {
        flash::push(&mut response, headers, secret, 20, message, secure);
    }
    response
}

pub(crate) async fn guess(State(state): State<AppState>, request: Request) -> Response {
    let Ok(user) = session::user(&state.pool, request.headers(), state.secret.as_deref()).await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(user_id) = user.id else {
        return uncached(login::redirect_to_login(request.uri()));
    };
    let Some(origin) = state.origin(request.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(secret) = state.secret.as_deref() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let (parts, body) = request.into_parts();
    let form = match login::parse_form(&parts.headers, body, 128 * 1024).await {
        Ok(fields) => fields,
        Err(status) => return status.into_response(),
    };
    let field = |name| form.get(name).map(String::as_str).unwrap_or_default();
    if !login::csrf_valid(
        &parts.headers,
        form.get("csrfmiddlewaretoken").map(String::as_str),
        &origin,
    ) {
        return login::csrf_failure();
    }
    let redirect = |message| {
        redirect_with_message(
            "/immaculate-grid/",
            message,
            &parts.headers,
            secret,
            origin.starts_with("https://"),
        )
    };
    let day = game_day();
    let (Ok(input_day), Ok(id), Ok(cell), Ok(attempts), Ok(debater)) = (
        field("day").parse::<NaiveDate>(),
        field("board").parse::<u128>(),
        field("cell").parse::<usize>(),
        field("attempts").parse::<usize>(),
        submitted_debater(field("give_up"), field("debater")),
    ) else {
        return redirect(Some(
            "Choose a square and select a debater from the search results.",
        ));
    };
    if cell >= CELLS || id == 0 {
        return redirect(Some(
            "Choose a square and select a debater from the search results.",
        ));
    }
    if day != input_day {
        return redirect(Some("A new daily grid is ready."));
    }
    let board = match current_board(&state, day).await {
        Ok(Some(board)) if board.id == id => board,
        Ok(_) => {
            return redirect(Some(
                "This grid has changed. Choose a square on the latest board.",
            ));
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let Ok(existing) = sqlx::query_scalar::<_, String>(PLAY)
        .bind(id as i64)
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut guesses = match existing
        .as_deref()
        .map(serde_json::from_str::<Vec<Guess>>)
        .transpose()
    {
        Ok(play) => play.unwrap_or_default(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    match pick_guess(&state.pool, &board, &guesses, debater, cell, attempts).await {
        Ok(Ok(guess)) => guesses.push(guess),
        Ok(Err(issue)) => return redirect(Some(issue)),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    if day != game_day() {
        return redirect(Some("A new daily grid is ready."));
    }
    match write_guess(&state.pool, board.id, user_id, existing, guesses).await {
        Ok(true) => redirect(None),
        Ok(false) => redirect(Some("Your grid was updated. Choose a square to continue.")),
        Err(error) => {
            eprintln!("Daily grid update failed: {error:?}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

struct AnswerProfile {
    id: i64,
    person: String,
    current_identity: String,
    name: String,
    school: String,
    score: i64,
}

async fn answer_profiles(
    pool: &AnyPool,
    board: &Board,
    cell: usize,
) -> Result<Vec<AnswerProfile>, ApiError> {
    let scores = &board.answers[cell];
    let mut ids: Vec<_> = board
        .aliases
        .iter()
        .filter(|(_, person)| scores.contains_key(*person))
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    let mut profiles = Vec::new();
    for ids in ids.chunks(200) {
        let params = (1..=ids.len())
            .map(|index| format!("${index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut query = sqlx::query(AssertSqlSafe(format!(
            "{PERSON} AND d.id IN ({params}) ORDER BY d.id"
        )));
        for id in ids {
            query = query.bind(*id);
        }
        for row in query.fetch_all(pool).await? {
            let id: i64 = row.try_get("id")?;
            let person = board.aliases[&id].clone();
            profiles.push(AnswerProfile {
                id,
                score: scores[&person],
                person,
                current_identity: person_key(id, row.try_get("alias_group")?),
                name: row.try_get("name")?,
                school: row.try_get("school")?,
            });
        }
    }
    Ok(profiles)
}

async fn reveal(
    pool: &AnyPool,
    board: &Board,
    guesses: &[Guess],
    cell: usize,
) -> Result<Value, ApiError> {
    let best = board.answers[cell].values().copied().max();
    let mut viewed = HashSet::new();
    let mut options: Vec<_> = answer_profiles(pool, board, cell).await?
        .into_iter().filter(|profile| viewed.insert(profile.current_identity.clone())).map(|profile| {
            json!({"name":profile.name, "school":profile.school, "score":profile.score, "tier":scoring::tier(profile.score, best)})
        }).collect();
    options.sort_by(|a, b| {
        b["score"].as_i64().cmp(&a["score"].as_i64()).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
                .cmp(&b["name"].as_str().unwrap_or_default().to_lowercase())
        })
    });
    let clues = [
        &board.rows[cell / scoring::WIDTH],
        &board.columns[cell % scoring::WIDTH],
    ];
    let guesses: Vec<_> = guesses
        .iter()
        .filter(|guess| guess.cell == cell && guess.score.is_none())
        .collect();
    let approximate = board.clue_memberships.is_empty() && !guesses.is_empty();
    let thresholds = clues.map(|clue| near_miss::threshold(&clue.key));
    let needed: Vec<_> = thresholds
        .iter()
        .zip(clues)
        .filter_map(|(threshold, clue)| {
            let (topic, _) = threshold.as_ref()?;
            (approximate
                || guesses.iter().any(|guess| {
                    !board
                        .clue_memberships
                        .get(&clue.key)
                        .is_some_and(|people| people.contains(&guess.person))
                }))
            .then_some((*topic).to_owned())
        })
        .collect();
    let catalog = if approximate || !needed.is_empty() {
        let mut conn = pool.acquire().await?;
        Some(catalog::load(&mut conn, board.date, &needed).await?)
    } else {
        None
    };
    let misses: Vec<_> = guesses
        .iter()
        .map(|guess| {
            let current = catalog
                .as_ref()
                .and_then(|catalog| guess.debater_id.and_then(|id| catalog.aliases.get(&id)))
                .unwrap_or(&guess.person);
            let matches = clues.map(|clue| {
                if approximate {
                    catalog
                        .as_ref()
                        .and_then(|catalog| catalog.clues.get(&clue.key))
                        .map(|category| category.people.contains(current))
                } else {
                    board
                        .clue_memberships
                        .get(&clue.key)
                        .map(|people| people.contains(&guess.person))
                }
            });
            let mut miss = json!({"name":guess.name, "matches":matches});
            if let Some(catalog) = &catalog
                && !needed.is_empty()
            {
                let details = std::array::from_fn::<_, 2, _>(|index| {
                    (matches[index] == Some(false))
                        .then(|| near_miss::explain(&catalog.progress, thresholds[index], current))
                        .flatten()
                });
                if details.iter().any(Option::is_some) {
                    miss["details"] = json!(details);
                }
            }
            miss
        })
        .collect();
    Ok(
        json!({"answers":options, "misses":misses, "clues":clues.map(|clue| &clue.label), "approximate":approximate}),
    )
}

fn json_error(status: StatusCode, error: &str) -> Response {
    uncached((status, Json(json!({"error":error}))).into_response())
}

pub(crate) async fn answers(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(user_id) = user.id else {
        return uncached(login::redirect_to_login(&uri));
    };
    let fields = login::form_values(uri.query().unwrap_or_default().as_bytes());
    let field = |name| fields.get(name).map(String::as_str).unwrap_or_default();
    let (Ok(day), Ok(id), Ok(cell)) = (
        field("day").parse::<NaiveDate>(),
        field("board").parse::<u128>(),
        field("cell").parse::<usize>(),
    ) else {
        return json_error(StatusCode::BAD_REQUEST, "Choose a grid and a square.");
    };
    if id == 0 || cell >= CELLS {
        return json_error(StatusCode::BAD_REQUEST, "Choose a grid and a square.");
    }
    let infinite = field("mode") == "infinite";
    let (board, guesses) = if infinite {
        let Some(secret) = state.secret.as_deref() else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let stored = match session::StoredSession::read(&state.pool, &headers, secret).await {
            Ok(Some(stored)) => stored,
            Ok(None) => return json_error(StatusCode::NOT_FOUND, "This grid is unavailable."),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        match practice::play(&stored) {
            Some(play) if play.board.id == id && play.board.date == day => {
                (play.board, play.guesses)
            }
            _ => return json_error(StatusCode::NOT_FOUND, "This grid is unavailable."),
        }
    } else {
        let board = match board(&state.pool, day).await {
            Ok(Some(board)) if board.id == id => board,
            Ok(_) => return json_error(StatusCode::NOT_FOUND, "This grid is unavailable."),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        let Ok(guesses) = guesses(&state.pool, board.id, user_id).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        (board, guesses)
    };
    if solved(&guesses).len() != CELLS {
        return json_error(
            StatusCode::FORBIDDEN,
            "Finish all nine squares to view valid answers.",
        );
    }
    match clues_visible(&state.pool, &board).await {
        Ok(true) => {}
        Ok(false) => {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "This grid is unavailable.");
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    match reveal(&state.pool, &board, &guesses, cell).await {
        Ok(data) => uncached(Json(data).into_response()),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use scoring::Clue;

    #[test]
    fn grid_resets_at_midnight_standard_time_even_in_summer() {
        let before = "2026-07-09T04:59:00Z".parse::<DateTime<Utc>>().unwrap();
        let after = "2026-07-09T05:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            game_day_at(before),
            NaiveDate::from_ymd_opt(2026, 7, 8).unwrap()
        );
        assert_eq!(
            game_day_at(after),
            NaiveDate::from_ymd_opt(2026, 7, 9).unwrap()
        );
    }

    #[tokio::test]
    async fn past_player_boards_require_login_and_hide_guess_history_from_other_players() {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::migrations::migrate(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos) VALUES
            (1,'owner','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE),
            (2,'observer','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let state = AppState::new(pool.clone(), 2026).with_session_secret("grid-fixture".into());
        let today = "2026-11-18".parse().unwrap();
        let dates = ["2026-11-15", "2026-11-16", "2026-11-17", "2026-11-19"];
        let clues = |axis: &str| {
            (0..3)
                .map(|index| Clue {
                    key: format!("{axis}-{index}"),
                    label: format!("{axis} clue {index}"),
                    subject: None,
                })
                .collect()
        };
        for date in dates {
            let mut connection = pool.acquire().await.unwrap();
            let board = save_daily_board(
                &mut connection,
                Board {
                    id: 0,
                    date: date.parse().unwrap(),
                    rows: clues("Row"),
                    columns: clues("Column"),
                    answers: vec![HashMap::from([("d1".into(), 60)]); CELLS],
                    aliases: HashMap::new(),
                    clue_memberships: HashMap::new(),
                },
            )
            .await
            .unwrap();
            drop(connection);
            assert!(
                write_guess(
                    &pool,
                    board.id,
                    1,
                    None,
                    vec![
                        Guess {
                            cell: 0,
                            person: "d1".into(),
                            debater_id: None,
                            name: format!("Correct answer for {date}"),
                            score: Some(60),
                        },
                        Guess {
                            cell: 1,
                            person: "d2".into(),
                            debater_id: None,
                            name: "Missed guess".into(),
                            score: None,
                        },
                    ],
                )
                .await
                .unwrap()
            );
        }

        let signed_in = async |id| {
            let key = session::create(
                &pool,
                &HeaderMap::new(),
                state.secret.as_deref().unwrap(),
                id,
                "fixture",
                false,
                "django.contrib.auth.backends.ModelBackend",
            )
            .await
            .unwrap();
            let mut headers = HeaderMap::new();
            headers.insert(header::COOKIE, format!("sessionid={key}").parse().unwrap());
            headers
        };
        let board_for = async |date: &str, headers: &HeaderMap| {
            let uri = format!("/immaculate-grid/leaderboard/1/?day={date}")
                .parse::<Uri>()
                .unwrap();
            player_board_on(&state, "1", &uri, headers, today).await
        };
        let anonymous = board_for(dates[2], &HeaderMap::new()).await;
        assert_eq!(anonymous.status(), StatusCode::FOUND);
        assert_eq!(
            anonymous.headers()[header::LOCATION],
            "/auth/login?next=/immaculate-grid/leaderboard/1/%3Fday%3D2026-11-17"
        );
        let observer = signed_in(2).await;
        for date in &dates[1..3] {
            let response = board_for(date, &observer).await;
            assert_eq!(response.status(), StatusCode::OK, "{date}");
            assert_eq!(response.headers()[header::VARY], "Cookie");
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body = std::str::from_utf8(&bytes).unwrap();
            assert!(body.contains(&format!("Correct answer for {date}")));
            assert!(body.contains("Best square 60 · Worst square 60"));
            assert!(!body.contains("Missed guess"));
            assert!(!body.contains("Guess history"));
        }
        for date in [dates[0], dates[3], "2026-02-30"] {
            assert_eq!(
                board_for(date, &observer).await.status(),
                StatusCode::NOT_FOUND,
                "{date}"
            );
        }
        let owner = signed_in(1).await;
        let own = board_for(dates[2], &owner).await;
        assert_eq!(own.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(own.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = std::str::from_utf8(&bytes).unwrap();
        assert!(body.contains("Missed guess"));
        assert!(body.contains("Guess history"));
    }

    #[tokio::test]
    async fn replacement_daily_board_preserves_prior_guesses_and_rejects_stale_writes() {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::migrations::migrate(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos) VALUES
            (1,'player','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE),
            (2,'second-player','fixture','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let day = "2026-10-09".parse().unwrap();
        let draft = |prefix: &str| Board {
            id: 0,
            date: day,
            rows: (0..3)
                .map(|index| Clue {
                    key: format!("row-{index}"),
                    label: format!("{prefix} row {index}"),
                    subject: None,
                })
                .collect(),
            columns: (0..3)
                .map(|index| Clue {
                    key: format!("column-{index}"),
                    label: format!("{prefix} column {index}"),
                    subject: None,
                })
                .collect(),
            answers: vec![HashMap::from([("d42".into(), 60)]); CELLS],
            aliases: HashMap::from([(42, "d42".into())]),
            clue_memberships: HashMap::new(),
        };
        let mut tx = pool.begin().await.unwrap();
        let previous = save_daily_board(&mut tx, draft("Original")).await.unwrap();
        tx.commit().await.unwrap();
        let guess = |cell| Guess {
            cell,
            person: "d42".into(),
            debater_id: Some(42),
            name: "Fixture Answer".into(),
            score: Some(60),
        };
        assert!(
            write_guess(&pool, previous.id, 1, None, vec![guess(0)])
                .await
                .unwrap()
        );
        let original = sqlx::query_scalar::<_, String>(PLAY)
            .bind(previous.id as i64)
            .bind(1_i64)
            .fetch_one(&pool)
            .await
            .unwrap();

        let mut tx = pool.begin().await.unwrap();
        let replacement = save_daily_board(&mut tx, draft("Replacement"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_ne!(previous.id, replacement.id);
        let state = AppState::new(pool.clone(), 2026);
        let active = current_board(&state, day).await.unwrap().unwrap();
        assert_eq!(active.id, replacement.id);
        assert_eq!(active.rows[0].label, "Replacement row 0");
        assert!(guesses(&pool, replacement.id, 1).await.unwrap().is_empty());
        assert!(
            !write_guess(
                &pool,
                previous.id,
                1,
                Some(original.clone()),
                vec![guess(0), guess(1)]
            )
            .await
            .unwrap()
        );
        assert!(
            !write_guess(&pool, previous.id, 2, None, vec![guess(0)])
                .await
                .unwrap()
        );
        assert!(
            write_guess(&pool, replacement.id, 2, None, vec![guess(0)])
                .await
                .unwrap()
        );
        let saved = sqlx::query_scalar::<_, String>(PLAY)
            .bind(previous.id as i64)
            .bind(1_i64)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(saved, original);
    }

    #[tokio::test]
    async fn giving_up_uses_a_frozen_lowest_score_without_adding_a_guess_or_penalty() {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE core_school (id BIGINT, name TEXT)",
            "CREATE TABLE core_debater (id BIGINT, alias_group_id BIGINT, school_id BIGINT, first_name TEXT, last_name TEXT, temporary BOOLEAN, synthetic BOOLEAN)",
            "INSERT INTO core_debater VALUES (1, NULL, NULL, 'Rare', 'Answer', FALSE, FALSE), (2, NULL, NULL, 'Common', 'Answer', FALSE, FALSE), (3, NULL, NULL, 'Unavailable', 'Answer', TRUE, FALSE)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        let board = Board {
            id: 1,
            date: game_day(),
            rows: Vec::new(),
            columns: Vec::new(),
            answers: vec![
                [("d1".into(), 60), ("d2".into(), 20), ("d3".into(), 1)]
                    .into_iter()
                    .collect(),
            ],
            aliases: [(1, "d1".into()), (2, "d2".into()), (3, "d3".into())]
                .into_iter()
                .collect(),
            clue_memberships: Default::default(),
        };
        let item = pick_guess(&pool, &board, &[], None, 0, 0)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(item.name, "Common Answer");
        assert_eq!(item.score, Some(0));
        let guesses = [item];
        assert_eq!(breakdown(&guesses).attempts, 0);
        assert_eq!(breakdown(&guesses).score, 0);
        assert!(solved(&guesses).contains_key(&0));
        assert!(
            pick_guess(&pool, &board, &guesses, None, 0, 1)
                .await
                .unwrap()
                .is_err()
        );
    }

    #[tokio::test]
    async fn saved_daily_preview_defers_answer_maps_until_a_square_has_a_score() {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::migrations::migrate(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos)
            VALUES (1,'Viewer','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let day: NaiveDate = "2026-11-18".parse().unwrap();
        let clues = |axis: &str| {
            (0..3).map(|index| json!({"key":format!("{axis}-{index}"),"label":format!("{axis} clue {index}")})).collect::<Vec<_>>()
        };
        let answers = json!(vec![json!({"d1":24,"d2":10}); CELLS]).to_string();
        let aliases = json!({"1":"d1","2":"d2"}).to_string();
        let memberships = json!({"Row-0":["d1","d2"],"Column-0":["d1"]}).to_string();
        let id: i64 = sqlx::query_scalar("INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships)
            VALUES ($1,$2,$3,$4,$5,$6) RETURNING CAST(id AS BIGINT)")
            .bind(day.to_string()).bind(json!(clues("Row")).to_string()).bind(json!(clues("Column")).to_string())
            .bind(&answers).bind(&aliases).bind(&memberships).fetch_one(&pool).await.unwrap();

        let state = AppState::new(pool.clone(), 2026);
        for _ in 0..2 {
            let (preview, guesses) = stored_daily_view(&pool, day, 1).await.unwrap().unwrap();
            assert_eq!(preview.id, id as u128);
            assert_eq!(preview.rows[0].label, "Row clue 0");
            assert!(preview.answers.iter().all(HashMap::is_empty));
            assert!(preview.aliases.is_empty());
            assert!(preview.clue_memberships.is_empty());
            assert!(guesses.is_empty());
            let page = daily_data(&state, day, 1).await.unwrap().unwrap();
            assert_eq!(page["board_id"], id.to_string());
            assert_eq!(page["solved"], 0);
        }
        let misses = json!([{"cell":0,"person":"d3","name":"Wrong answer","score":null}]);
        sqlx::query(
            "INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,1,$2)",
        )
        .bind(id)
        .bind(misses.to_string())
        .execute(&pool)
        .await
        .unwrap();
        let (preview, guesses) = stored_daily_view(&pool, day, 1).await.unwrap().unwrap();
        assert!(preview.answers.iter().all(HashMap::is_empty));
        assert_eq!(guesses.len(), 1);
        let correct =
            json!([misses[0],{"cell":0,"person":"d1","name":"Correct answer","score":24}]);
        sqlx::query(
            "UPDATE core_immaculategridplay SET guesses=$1 WHERE board_id=$2 AND user_id=1",
        )
        .bind(correct.to_string())
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
        let page = daily_data(&state, day, 1).await.unwrap().unwrap();
        assert_eq!(page["solved"], 1);
        assert_eq!(page["rows"][0]["cells"][0]["answer"]["tier"]["key"], "rare");
        let stored: (String, String, String) = sqlx::query_as(
            "SELECT answers,aliases,clue_memberships FROM core_immaculategridboard WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(stored, (answers, aliases, memberships));
        let generation_writes: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM core_sitesetting WHERE key='immaculate_grid_generation'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(generation_writes, 0);
    }

    #[tokio::test]
    async fn daily_preview_and_leaderboards_rank_only_the_eligible_games() {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::migrations::migrate(&pool).await.unwrap();
        for (id, name) in [
            (1_i64, "Viewer"),
            (2, "Leader A"),
            (3, "Leader B"),
            (4, "Leader C"),
            (5, "Leader D"),
        ] {
            sqlx::query("INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
                is_active,is_staff,is_superuser,can_view_private_videos)
                VALUES ($1,$2,'','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE)")
                .bind(id).bind(name).execute(&pool).await.unwrap();
        }
        let day: NaiveDate = "2026-11-18".parse().unwrap();
        let daily_board = async |offset: i64, replaced: bool| {
            let date = day - chrono::Duration::days(offset);
            let clues: Vec<_> = (0..3)
                .map(|index| json!({"key":format!("clue-{index}"),"label":"Fixture Clue"}))
                .collect();
            sqlx::query_scalar::<_, i64>("INSERT INTO core_immaculategridboard (date,rows,columns,answers,aliases,clue_memberships,replaced_at)
                VALUES ($1,$2,$2,$3,'{}','{}',$4) RETURNING CAST(id AS BIGINT)")
                .bind(date.to_string()).bind(json!(clues).to_string()).bind(json!(vec![json!({});9]).to_string())
                .bind(replaced.then_some("2026-11-18 12:00:00")).fetch_one(&pool).await.unwrap()
        };
        let play = async |board: i64, user: i64, scores: Vec<Option<i64>>| {
            let guesses: Vec<_> = scores.into_iter().enumerate().map(|(index,score)| json!({
                "cell":index % 9,"person":format!("d{index}"),"name":"Fixture Answer","score":score
            })).collect();
            sqlx::query(
                "INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)",
            )
            .bind(board)
            .bind(user)
            .bind(json!(guesses).to_string())
            .execute(&pool)
            .await
            .unwrap();
        };
        let today = daily_board(0, false).await;
        let monday = daily_board(2, false).await;
        let tuesday = daily_board(1, false).await;
        let prior_week = daily_board(3, false).await;
        let archived_today = daily_board(0, true).await;
        let tomorrow = daily_board(-1, false).await;
        for user in 2_i64..=5 {
            play(today, user, vec![Some(48 + user)]).await;
        }
        play(tuesday, 5, vec![None]).await;
        play(monday, 1, vec![Some(70)]).await;
        play(prior_week, 1, vec![Some(500)]).await;
        play(archived_today, 1, vec![Some(500); 9]).await;
        play(tomorrow, 1, vec![Some(500); 9]).await;
        let mut viewer_scores = vec![Some(13), Some(7)];
        viewer_scores.resize(10, None);
        play(today, 1, viewer_scores).await;
        for index in 0..11 {
            let board = daily_board(index + 14, false).await;
            let mut scores = vec![Some(100 - index); 9];
            if index == 0 {
                scores.push(None);
            }
            play(board, 1, scores).await;
        }

        let state = AppState::new(pool.clone(), 2026);
        let daily = daily_data(&state, day, 1).await.unwrap().unwrap();
        let scores = |rows: &[Value]| {
            rows.iter()
                .map(|row| row["score"].as_i64().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            scores(daily["today_leaders"].as_array().unwrap()),
            [53, 52, 51]
        );
        assert_eq!(daily["week_leaders"][0]["score"], 52);
        let ranks = rankings(&pool, day, 1, true).await.unwrap();
        assert_eq!(ranks.days, ["2026-11-16", "2026-11-17", "2026-11-18"]);
        assert_eq!(scores(&ranks.today), [53, 52, 51, 50, -20]);
        let viewer = ranks.today.last().unwrap();
        assert_eq!(viewer["rank"], 5);
        assert_eq!(viewer["is_viewer"], true);
        assert_eq!(viewer["attempts"], 10);
        assert_eq!(viewer["penalty"], 40);
        assert_eq!(viewer["best"], 13);
        assert_eq!(viewer["worst"], 7);
        assert_eq!(scores(&ranks.week[..2]), [52, 51]);
        let leader = &ranks.week[0]["daily_scores"];
        assert_eq!(leader[0], json!(["2026-11-16", null]));
        assert_eq!(leader[1], json!(["2026-11-17", null]));
        assert_eq!(leader[2][0], "2026-11-18");
        assert_eq!(leader[2][1]["score"], 52);
        let player = ranks.week.iter().find(|row| row["id"] == 5).unwrap();
        assert_eq!(player["score"], 48);
        assert_eq!(player["daily_scores"][1][1]["score"], -5);
        let expected: Vec<_> = std::iter::once(895)
            .chain((1..10).map(|day| 900 - 9 * day))
            .collect();
        assert_eq!(scores(&ranks.all_time), expected);
        assert!(ranks.all_time.iter().all(|row| row["is_viewer"] == true));
    }

    #[tokio::test]
    async fn career_scores_span_daily_history_and_exclude_incognito_and_replacements() {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE core_user (id BIGINT, username TEXT, first_name TEXT, last_name TEXT, grid_incognito_key TEXT)",
            "INSERT INTO core_user VALUES (1, 'One', '', '', NULL), (2, 'Two', '', '', NULL), (3, 'Hidden', '', '', 'secret')",
            "CREATE TABLE core_immaculategridboard (id BIGINT, date TEXT, replaced_at TEXT)",
            "INSERT INTO core_immaculategridboard VALUES (1, '2026-10-01', NULL), (2, '2026-11-18', NULL), (3, '2026-11-19', NULL), (4, '2026-11-17', 'replaced')",
            "CREATE TABLE core_immaculategridplay (board_id BIGINT, user_id BIGINT, guesses TEXT)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        for (board, user, score) in [
            (1, 1, 70),
            (2, 1, 81),
            (2, 2, 80),
            (2, 3, 900),
            (3, 2, 900),
            (4, 2, 900),
        ] {
            let guesses =
                json!([{"cell":0,"person":"d1","name":"Answer","score":score}]).to_string();
            sqlx::query("INSERT INTO core_immaculategridplay VALUES ($1,$2,$3)")
                .bind(board)
                .bind(user)
                .bind(guesses)
                .execute(&pool)
                .await
                .unwrap();
        }
        let scores = rankings(&pool, "2026-11-18".parse().unwrap(), 1, true)
            .await
            .unwrap();
        assert_eq!(scores.career_total.len(), 2);
        assert_eq!(scores.career_total[0]["score"], 151);
        assert_eq!(scores.career_total[0]["games"], 2);
        assert_eq!(scores.career_average[0]["id"], 2);
        assert_eq!(scores.career_average[1]["score"], 75.5);
        let response = render(
            &AppState::new(pool, 2026),
            &session::User::default(),
            &"/immaculate-grid/leaderboard/".parse().unwrap(),
            "immaculate_grid/leaderboard.html",
            json!({"career_total_leaders":scores.career_total, "career_average_leaders":scores.career_average,
                "today_leaders": [], "week_leaders": [], "week_days": [], "infinite_leaders": [], "all_time_leaders": []}),
            StatusCode::OK,
        );
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(html.contains("75.50"));
    }

    #[test]
    fn leaderboard_ties_follow_unicode_case_folding() {
        let mut rows = [
            json!({"name":"Gross","id":2,"score":50}),
            json!({"name":"Groß","id":1,"score":50}),
        ];
        rank(&mut rows, 2);
        assert_eq!(rows[0]["id"], 1);
        assert_eq!(rows[1]["id"], 2);
        assert_eq!(rows[0]["rank"], rows[1]["rank"]);
    }
}
