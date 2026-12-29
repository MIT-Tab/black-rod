pub(crate) mod archive;
mod catalog;
pub(crate) mod duel;
mod generate;
mod history;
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
        CAST(aliases AS TEXT) AS aliases, CAST(clue_memberships AS TEXT) AS memberships,
        CAST(score_explanations AS TEXT) AS explanations
    FROM core_immaculategridboard WHERE CAST(date AS TEXT) = $1 AND replaced_at IS NULL
";
const PLAY: &str = "
    SELECT CAST(guesses AS TEXT) FROM core_immaculategridplay WHERE board_id = $1 AND user_id = $2
";
// The grid needs this week's players plus only the viewer's older plays.
// Keep the ranges disjoint so the older lookup can use the user_id index.
const RANKINGS: &str = "
    SELECT CAST(p.date AS TEXT) AS day, CAST(p.user_id AS BIGINT) AS id, p.archive_reason,
           CAST(p.guesses AS TEXT) AS guesses, u.username, u.first_name, u.last_name, u.grid_incognito_key
    FROM (
        SELECT b.date, p.user_id, p.guesses, b.archive_reason
        FROM core_immaculategridplay p JOIN core_immaculategridboard b ON b.id = p.board_id
        WHERE CAST(b.date AS TEXT) BETWEEN $1 AND $2 AND b.replaced_at IS NULL
          AND (b.archive_reason IS NOT NULL) = $4
        UNION ALL
        SELECT b.date, p.user_id, p.guesses, b.archive_reason
        FROM core_immaculategridplay p JOIN core_immaculategridboard b ON b.id = p.board_id
        WHERE p.user_id = $3 AND CAST(b.date AS TEXT) < $1 AND b.replaced_at IS NULL
          AND (b.archive_reason IS NOT NULL) = $4
    ) p
    JOIN core_user u ON u.id = p.user_id
";
// The ten best daily games, with every game that ties the tenth.
const ALL_TIME: &str = "
    SELECT CAST(b.date AS TEXT) AS day, CAST(p.user_id AS BIGINT) AS id, b.archive_reason,
           CAST(p.guesses AS TEXT) AS guesses, u.username, u.first_name, u.last_name, u.grid_incognito_key
    FROM core_immaculategridplay p JOIN core_immaculategridboard b ON b.id = p.board_id
    JOIN core_user u ON u.id = p.user_id
    WHERE p.finished AND CAST(b.date AS TEXT) <= $1 AND b.replaced_at IS NULL
      AND (b.archive_reason IS NOT NULL) = $2 AND p.score >= COALESCE(
        (SELECT p.score FROM core_immaculategridplay p JOIN core_immaculategridboard b ON b.id = p.board_id
         WHERE p.finished AND CAST(b.date AS TEXT) <= $1 AND b.replaced_at IS NULL
           AND (b.archive_reason IS NOT NULL) = $2
         ORDER BY p.score DESC LIMIT 1 OFFSET 9),
        (SELECT MIN(score) FROM core_immaculategridplay WHERE finished))
";
// A game with no guesses yet has no score.
const CAREER: &str = "
    SELECT CAST(u.id AS BIGINT) AS id, CAST(SUM(p.score) AS BIGINT) AS total, COUNT(*) AS games,
           u.username, u.first_name, u.last_name, u.grid_incognito_key
    FROM core_immaculategridplay p JOIN core_immaculategridboard b ON b.id = p.board_id
    JOIN core_user u ON u.id = p.user_id
    WHERE p.score IS NOT NULL AND CAST(b.date AS TEXT) <= $1 AND b.replaced_at IS NULL
      AND (b.archive_reason IS NOT NULL) = $2 AND u.grid_incognito_key IS NULL
    GROUP BY u.id
";
const PLAYER: &str = "
    SELECT CAST(p.user_id AS BIGINT) AS id, CAST(p.guesses AS TEXT) AS guesses, b.archive_reason,
           u.username, u.first_name, u.last_name, u.grid_incognito_key
    FROM core_immaculategridplay p JOIN core_user u ON p.user_id = u.id
    JOIN core_immaculategridboard b ON b.id = p.board_id
    WHERE p.board_id = $1 AND CASE WHEN $2 = 'me' THEN p.user_id = $3
        ELSE COALESCE(u.grid_incognito_key, CAST(u.id AS TEXT)) = $2 END
";
const PERSON: &str = "
    SELECT CAST(d.id AS BIGINT) AS id, CAST(d.alias_group_id AS BIGINT) AS alias_group,
        TRIM(d.first_name || ' ' || d.last_name) AS name, COALESCE(s.name, '') AS school,
        CAST(CASE WHEN d.recovered THEN 1 ELSE 0 END AS BIGINT) AS recovered
    FROM core_debater d LEFT JOIN core_school s ON s.id = d.school_id
    WHERE NOT d.temporary AND NOT d.synthetic
";

pub(super) fn game_day() -> NaiveDate {
    game_day_at(Utc::now())
}

fn game_time(now: DateTime<Utc>) -> DateTime<FixedOffset> {
    now.with_timezone(&FixedOffset::west_opt(5 * 3600).unwrap())
}

pub(super) fn game_day_at(now: DateTime<Utc>) -> NaiveDate {
    game_time(now).date_naive()
}

pub(super) fn week_start(day: NaiveDate) -> NaiveDate {
    day - Days::new(u64::from(day.weekday().num_days_from_monday()))
}

pub(super) fn uncached(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("max-age=0, no-cache, no-store, must-revalidate, private"),
    );
    response
}

pub(super) fn render(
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
            eprintln!("Game template {template} failed: {error}");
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
        explanations: serde_json::from_str(row.try_get("explanations")?)?,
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

pub(super) fn player_name(row: &sqlx::any::AnyRow, id: i64) -> Result<String, sqlx::Error> {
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

fn board_key(row: &sqlx::any::AnyRow, id: i64) -> Result<String, sqlx::Error> {
    Ok(row
        .try_get::<Option<String>, _>("grid_incognito_key")?
        .unwrap_or_else(|| id.to_string()))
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
    assign_places(rows);
    for row in rows {
        row["is_viewer"] = json!(row["id"].as_i64() == Some(viewer));
    }
}

fn assign_places(rows: &mut [Value]) {
    let mut last = None;
    let mut place = 0;
    for (position, row) in rows.iter_mut().enumerate() {
        let score = row["score"].as_f64();
        if score != last {
            place = position + 1;
            last = score;
        }
        row["rank"] = json!(place);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RankingView {
    Preview,
    Current,
    Archived,
}

struct Rankings {
    today: Vec<Value>,
    week: Vec<Value>,
    days: Vec<String>,
    all_time: Vec<Value>,
    personal: Vec<Value>,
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
    view: RankingView,
) -> Result<Rankings, ApiError> {
    let archived = view == RankingView::Archived;
    let all_time = view != RankingView::Preview;
    let start = week_start(day);
    let dates: Vec<_> = (0..=day.weekday().num_days_from_monday())
        .map(|offset| (start + Days::new(u64::from(offset))).to_string())
        .collect();
    let monday = start.to_string();
    let end = day.to_string();
    let mut rows = sqlx::query(RANKINGS)
        .bind(&monday)
        .bind(&end)
        .bind(viewer)
        .bind(archived)
        .fetch(pool);
    let mut result = Rankings {
        today: Vec::new(),
        week: Vec::new(),
        days: dates,
        all_time: Vec::new(),
        personal: Vec::new(),
        career_total: Vec::new(),
        career_average: Vec::new(),
    };
    let mut weekly = BTreeMap::<i64, WeeklyPlayer>::new();
    let mut personal = history::PersonalBests::new(all_time);
    while let Some(row) = rows.next().await {
        let row = row?;
        let play: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
        if play.is_empty() {
            continue;
        }
        let id = row.try_get::<i64, _>("id")?;
        let date: &str = row.try_get("day")?;
        let score = breakdown(&play);
        let reason = row.try_get::<Option<&str>, _>("archive_reason")?;
        if id == viewer {
            personal.consider(date, None, score, &play, reason);
        }
        if date < monday.as_str() {
            continue;
        }
        let name = player_name(&row, id)?;
        let board_key = board_key(&row, id)?;
        if date == end {
            let mut item = score_row(id, &name, &board_key, date, score);
            item["archive_reason"] = json!(reason);
            result.today.push(item);
        }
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
    result.personal = personal.rows()?;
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
    if all_time {
        for row in sqlx::query(ALL_TIME)
            .bind(&end)
            .bind(archived)
            .fetch_all(pool)
            .await?
        {
            let id = row.try_get("id")?;
            let play: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
            let mut entry = score_row(
                id,
                &player_name(&row, id)?,
                &board_key(&row, id)?,
                row.try_get("day")?,
                breakdown(&play),
            );
            entry["archive_reason"] = json!(row.try_get::<Option<&str>, _>("archive_reason")?);
            result.all_time.push(entry);
        }
        rank(&mut result.all_time, viewer);
        result.all_time.truncate(10);
        for row in sqlx::query(CAREER)
            .bind(&end)
            .bind(archived)
            .fetch_all(pool)
            .await?
        {
            let id = row.try_get("id")?;
            let name = player_name(&row, id)?;
            let (total, games): (i64, i64) = (row.try_get("total")?, row.try_get("games")?);
            result
                .career_total
                .push(json!({"id":id, "name":name, "score":total, "games":games}));
            result.career_average.push(
                json!({"id":id, "name":name, "score":total as f64 / games as f64, "games":games}),
            );
        }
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
    let archive = next.archive_entry()?;
    sqlx::query(
        "UPDATE core_immaculategridboard SET replaced_at = CURRENT_TIMESTAMP
        WHERE CAST(date AS TEXT) = $1 AND replaced_at IS NULL",
    )
    .bind(&date)
    .execute(&mut *conn)
    .await?;
    let json_sql = if conn.backend_name() == "SQLite" {
        "INSERT INTO core_immaculategridboard (date, rows, columns, answers, aliases, clue_memberships, score_explanations, archive_clues, archive_reason)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING CAST(id AS BIGINT)"
    } else {
        "INSERT INTO core_immaculategridboard (date, rows, columns, answers, aliases, clue_memberships, score_explanations, archive_clues, archive_reason)
         VALUES (CAST(CAST($1 AS TEXT) AS DATE), CAST(CAST($2 AS TEXT) AS JSONB),
            CAST(CAST($3 AS TEXT) AS JSONB), CAST(CAST($4 AS TEXT) AS JSONB), CAST(CAST($5 AS TEXT) AS JSONB),
            CAST(CAST($6 AS TEXT) AS JSONB),
            CAST(CAST($7 AS TEXT) AS JSONB), $8, $9) RETURNING CAST(id AS BIGINT)"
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
        .bind(serde_json::to_string(&next.explanations)?)
        .bind(archive.clues)
        .bind(archive.reason)
        .fetch_one(conn)
        .await?;
    next.id = id as u128;
    Ok(next)
}

async fn stored_daily_view(
    pool: &AnyPool,
    day: NaiveDate,
    user: i64,
) -> Result<Option<(Board, Vec<Guess>, Option<String>)>, ApiError> {
    let mut conn = pool.acquire().await?;
    let answer_shape = if conn.backend_name() == "SQLite" {
        "json_array_length(b.answers) = 9"
    } else {
        "CASE WHEN jsonb_typeof(b.answers) = 'array' THEN jsonb_array_length(b.answers) = 9 ELSE FALSE END"
    };
    let query = format!(
        "SELECT CAST(b.id AS BIGINT) AS id, CAST(b.rows AS TEXT) AS rows,
         CAST(b.columns AS TEXT) AS columns, CAST(p.guesses AS TEXT) AS guesses, b.archive_reason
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
        explanations: Vec::new(),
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
    Ok(board
        .valid_shape()
        .then_some((board, guesses, row.try_get("archive_reason")?)))
}

async fn daily_data(
    state: &AppState,
    day: NaiveDate,
    user: i64,
) -> Result<Option<Value>, ApiError> {
    archive::refresh(state, day).await?;
    let (board, guesses, reason) = match stored_daily_view(&state.pool, day, user).await? {
        Some(view) => view,
        None => {
            let Some(board) = generate_daily(state, day).await? else {
                return Ok(None);
            };
            let guesses = guesses(&state.pool, board.id, user).await?;
            (board, guesses, None)
        }
    };
    let ranks = rankings(&state.pool, day, user, RankingView::Preview).await?;
    let mut result = scoring::grid(&board, &guesses, false);
    result["archive_reason"] = json!(reason);
    result["today_leaders"] = json!(ranks.today.into_iter().take(3).collect::<Vec<_>>());
    result["week_leaders"] = json!(ranks.week.into_iter().take(3).collect::<Vec<_>>());
    result["week_days"] = json!(ranks.days);
    result["personal_best"] = json!(ranks.personal.first());
    // Equal scores sort by earliest date, so today is first only on a new high.
    if result["personal_best"]["day"] == result["day"] {
        result["previous_best"] = json!(ranks.personal.get(1));
    }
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
    let next = if parts.uri.path() == crate::link_race::LEADERS {
        // Return to the selected game, date and ranking, even after a toggle.
        parts.uri.path_and_query().unwrap().as_str()
    } else {
        "/immaculate-grid/"
    };
    uncached((StatusCode::FOUND, [(header::LOCATION, next)]).into_response())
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
    if archive::refresh(&state, day).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let archived = login::form_values(uri.query().unwrap_or_default().as_bytes())
        .get("archived")
        .is_some_and(|value| value == "1");
    let view = if archived {
        RankingView::Archived
    } else {
        RankingView::Current
    };
    let Ok(rankings) = rankings(&state.pool, day, id, view).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(infinite) = practice::rankings(&state.pool, id, archived).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(active_board) = board(&state.pool, day).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let can_view = if let Some(board) = active_board {
        let Ok(guesses) = guesses(&state.pool, board.id, id).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        solved(&guesses).len() == CELLS
    } else {
        false
    };
    render(
        &state,
        &user,
        &uri,
        "immaculate_grid/leaderboard.html",
        json!({
            "archived":archived, "day":day.to_string(), "today_leaders": rankings.today, "week_leaders": rankings.week,
            "week_days": rankings.days, "all_time_leaders": rankings.all_time, "can_view_boards": can_view,
            "personal_best": rankings.personal.first(), "personal_leaders": rankings.personal,
            "career_total_leaders": rankings.career_total, "career_average_leaders": rankings.career_average,
            "duel_leaders": match duel::rankings(&state.pool, id, archived).await {
                Ok(tables) => tables,
                Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            },
            "infinite_leaders": infinite.leaders, "infinite_personal": infinite.personal,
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
    let fields = login::form_values(uri.query().unwrap_or_default().as_bytes());
    if archive::refresh(state, today).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    if player_key == "me" && (fields.contains_key("infinite") || fields.contains_key("room")) {
        return history::page(state, &user, uri, &fields).await;
    }
    let day = fields
        .get("day")
        .map_or_else(|| Ok(today), |day| day.parse::<NaiveDate>());
    let Ok(day) = day else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let personal = player_key == "me";
    let unavailable = || {
        if !personal {
            return StatusCode::NOT_FOUND.into_response();
        }
        render(
            state,
            &user,
            uri,
            "immaculate_grid/player_board.html",
            json!({"personal":true,"unavailable":true,"day":day.to_string()}),
            StatusCode::NOT_FOUND,
        )
    };
    if day > today || (!personal && day < week_start(today)) {
        return unavailable();
    }
    let board = match current_board(state, day).await {
        Ok(Some(board)) => board,
        Ok(None) => return unavailable(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if !personal && day == today {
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
        .bind(viewer)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return unavailable(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let Ok(play) = serde_json::from_str::<Vec<Guess>>(row.get("guesses")) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if personal && !breakdown(&play).finished {
        return unavailable();
    }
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
    data["personal"] = json!(personal);
    data["request_day"] = json!(fields.contains_key("day"));
    data["archive_reason"] = json!(row.get::<Option<&str>, _>("archive_reason"));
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
        WHEN LOWER(p.name) LIKE LOWER(${}) ESCAPE '!' THEN 1 ELSE 2 END, p.recovered, LOWER(p.name), p.id",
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

/// Gives up on a square by revealing its lowest-scoring answer. People in `shown` come last.
async fn give_up(
    pool: &AnyPool,
    board: &Board,
    cell: usize,
    shown: &HashSet<String>,
) -> Result<Result<Guess, &'static str>, ApiError> {
    let choice = answer_profiles(pool, board, cell)
        .await?
        .into_iter()
        .min_by_key(|profile| (shown.contains(&profile.person), profile.score, profile.id));
    Ok(choice
        .map(|profile| Guess {
            cell,
            person: profile.person,
            debater_id: Some(profile.id),
            name: profile.name,
            score: Some(0),
        })
        .ok_or("There is no available answer to reveal for that square."))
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
        return give_up(pool, board, cell, &HashSet::new()).await;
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

/// Adds the submitted guess, or gives up on every open square when `cell` is `None`.
/// If a move is refused, this returns the reason and the caller must not save `guesses`.
async fn add_guesses(
    pool: &AnyPool,
    board: &Board,
    guesses: &mut Vec<Guess>,
    debater: Option<i64>,
    cell: Option<usize>,
    attempts: usize,
) -> Result<Option<&'static str>, ApiError> {
    if let Some(cell) = cell {
        let guess = pick_guess(pool, board, guesses, debater, cell, attempts).await?;
        return Ok(guess.map(|guess| guesses.push(guess)).err());
    }
    if guesses.len() != attempts {
        return Ok(Some("Your grid was updated. Choose a square to continue."));
    }
    let solved = scoring::solved(guesses);
    let open: Vec<_> = (0..CELLS)
        .filter(|cell| !solved.contains_key(cell))
        .collect();
    // One person is often the lowest-scoring answer to several squares.
    let mut shown: HashSet<_> = solved.values().map(|guess| guess.person.clone()).collect();
    for cell in open {
        match give_up(pool, board, cell, &shown).await? {
            Ok(guess) => {
                shown.insert(guess.person.clone());
                guesses.push(guess);
            }
            Err(issue) => return Ok(Some(issue)),
        }
    }
    Ok(None)
}

/// Reads the square and debater from a form. The debater is `None` when giving up, and the square
/// is `None` when giving up on the whole board.
fn submitted_move(
    give_up: &str,
    cell: &str,
    debater: &str,
) -> Option<(Option<usize>, Option<i64>)> {
    let give_up = give_up == "1";
    let cell = match cell {
        "all" if give_up => None,
        cell => Some(cell.parse().ok().filter(|cell| *cell < CELLS)?),
    };
    let debater = if give_up {
        None
    } else {
        Some(debater.parse().ok()?)
    };
    Some((cell, debater))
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

pub(super) fn redirect_with_message(
    path: &str,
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
    let (Ok(input_day), Ok(id), Ok(attempts), Some((cell, debater))) = (
        field("day").parse::<NaiveDate>(),
        field("board").parse::<u128>(),
        field("attempts").parse::<usize>(),
        submitted_move(field("give_up"), field("cell"), field("debater")),
    ) else {
        return redirect(Some(
            "Choose a square and select a debater from the search results.",
        ));
    };
    if id == 0 {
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
    match add_guesses(&state.pool, &board, &mut guesses, debater, cell, attempts).await {
        Ok(None) => {}
        Ok(issue) => return redirect(issue),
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
    let clues = [
        &board.rows[cell / scoring::WIDTH],
        &board.columns[cell % scoring::WIDTH],
    ];
    let chosen = guesses
        .iter()
        .rev()
        .find(|guess| guess.cell == cell && guess.score.is_some_and(|score| score > 0));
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
    let mut profiles = answer_profiles(pool, board, cell).await?;
    let chosen_profile = chosen.and_then(|guess| {
        let index = profiles
            .iter()
            .position(|profile| Some(profile.id) == guess.debater_id)
            .or_else(|| {
                profiles
                    .iter()
                    .position(|profile| profile.person == guess.person)
            })?;
        profiles[..=index].rotate_right(1);
        Some(profiles[0].id)
    });
    let published = board.explanations.get(cell);
    let reconstruct = published.is_none() && !profiles.is_empty();
    let catalog = if approximate || !needed.is_empty() || reconstruct {
        let mut conn = pool.acquire().await?;
        Some(catalog::load(&mut conn, board.date, &needed).await?)
    } else {
        None
    };
    let reconstructed = if reconstruct {
        catalog.as_ref().and_then(|catalog| {
            Some(generate::answer_explanations(
                catalog,
                catalog.clues.get(&clues[0].key)?,
                catalog.clues.get(&clues[1].key)?,
            ))
        })
    } else {
        None
    };
    let mut viewed = HashSet::new();
    let mut options: Vec<_> = profiles
        .into_iter()
        .filter(|profile| viewed.insert(profile.current_identity.clone()))
        .map(|profile| {
            let picked = chosen.filter(|_| Some(profile.id) == chosen_profile);
            let saved = published.and_then(|cell| cell.get(&profile.person));
            let estimate = reconstructed.as_ref().and_then(|cell| {
                let person = catalog.as_ref()?.aliases.get(&profile.id)?;
                cell.get(person)
            });
            let explanation = saved.or(estimate);
            json!({
                "name": picked.map_or(profile.name.as_str(), |guess| guess.name.as_str()),
                "selected": picked.is_some(),
                "school": profile.school,
                "score": profile.score,
                "tier": scoring::tier(profile.score, best),
                "explanation": explanation,
                "recalculated_score": estimate.map(generate::ScoreExplanation::score),
            })
        })
        .collect();
    options.sort_by(|a, b| {
        b["selected"]
            .as_bool()
            .cmp(&a["selected"].as_bool())
            .then_with(|| b["score"].as_i64().cmp(&a["score"].as_i64()))
            .then_with(|| {
                a["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .cmp(&b["name"].as_str().unwrap_or_default().to_lowercase())
            })
    });
    if let Some(guess) = chosen.filter(|_| chosen_profile.is_none()) {
        options.insert(
            0,
            json!({
                "name": guess.name,
                "selected": true,
                "score": guess.score,
                "tier": scoring::tier(guess.score.unwrap_or_default(), best),
                "explanation": published.and_then(|cell| cell.get(&guess.person)),
            }),
        );
    }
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
    let duel = field("mode") == "duel";
    let saved = field("mode") == "saved";
    let (board, guesses) = if saved {
        match history::load(&state.pool, user_id, &fields).await {
            Ok(Some(play)) if play.board.id == id && play.board.date == day => {
                (play.board, play.guesses)
            }
            Ok(_) => return json_error(StatusCode::NOT_FOUND, "This grid is unavailable."),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    } else if duel {
        match duel::review(&state.pool, &fields, user_id, id, day).await {
            Ok(Some(play)) => play,
            Ok(None) => return json_error(StatusCode::NOT_FOUND, "This round is unavailable."),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    } else if infinite {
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
    if !duel && !saved && solved(&guesses).len() != CELLS {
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
mod tests;
