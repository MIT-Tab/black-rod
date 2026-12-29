use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    extract::{OriginalUri, Path, Request, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::NaiveDate;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{AnyConnection, AnyPool, AssertSqlSafe, Row, any::AnyRow};

use crate::{
    AppState, flash, login,
    session::{self, StoredSession},
    standings,
};

use super::{
    Board, Guess, add_guesses, catalog, clues_visible, game_day, generate, history::PersonalBests,
    redirect_with_message, render, scoring, submitted_move, uncached,
};

const SESSION_KEY: &str = "immaculate_grid_practice";
const URL: &str = "/immaculate-grid/infinite/";

#[derive(Serialize, Deserialize)]
pub(super) struct Play {
    pub(super) board: Board,
    pub(super) guesses: Vec<Guess>,
}

pub(super) fn play(stored: &StoredSession) -> Option<Play> {
    let data = stored.values.get(SESSION_KEY)?;
    let play = serde_json::from_str::<Play>(data.get()).ok()?;
    play.board.valid_shape().then_some(play)
}

fn seed() -> Result<u128, ring::error::Unspecified> {
    let mut bytes = [0_u8; 16];
    SystemRandom::new().fill(&mut bytes)?;
    bytes[6] = (bytes[6] & 0xf) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(u128::from_be_bytes(bytes))
}

/// A prepared board can be this old. Some staff edits do not announce a results change.
const PREPARED_LIFETIME: Duration = Duration::from_secs(300);

struct Prepared {
    day: NaiveDate,
    results: uuid::Uuid,
    since: Instant,
    board: Board,
}

/// One unplayed board, built after the last one was handed out so the next
/// player does not wait for it.
pub(crate) struct NextBoard {
    enabled: bool,
    slot: Mutex<Option<Prepared>>,
    preparing: Arc<tokio::sync::Mutex<()>>,
    /// Held by the one player who waits for the board being prepared.
    waiting: tokio::sync::Mutex<()>,
    /// Players building their own board.
    building: AtomicUsize,
}

struct Building<'a>(&'a AtomicUsize);

impl<'a> Building<'a> {
    fn start(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::AcqRel);
        Self(count)
    }
}

impl Drop for Building<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl NextBoard {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            slot: Mutex::default(),
            preparing: Arc::default(),
            waiting: tokio::sync::Mutex::default(),
            building: AtomicUsize::new(0),
        }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Prepared>> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Removes the board, so no two players are given the same one.
    fn take(&self, day: NaiveDate, results: uuid::Uuid) -> Option<Board> {
        self.slot()
            .take()
            .filter(|next| {
                next.day == day
                    && next.results == results
                    && next.since.elapsed() < PREPARED_LIFETIME
            })
            .map(|next| next.board)
    }
}

pub(super) async fn generate(
    state: &AppState,
    day: NaiveDate,
) -> Result<Option<Board>, crate::ApiError> {
    let results = if state.next_board.enabled {
        standings::generation(state).await
    } else {
        None
    };
    let Some(results) = results else {
        return build(state, day).await;
    };
    let board = match prepared(state, day, results).await? {
        Some(board) => Some(board),
        None => {
            let _building = Building::start(&state.next_board.building);
            build(state, day).await?
        }
    };
    prepare(state, day, results);
    Ok(board)
}

async fn prepared(
    state: &AppState,
    day: NaiveDate,
    results: uuid::Uuid,
) -> Result<Option<Board>, crate::ApiError> {
    let next = &state.next_board;
    let mut board = next.take(day, results);
    if board.is_none()
        && next.preparing.try_lock().is_err()
        && let Ok(_first) = next.waiting.try_lock()
    {
        drop(next.preparing.lock().await);
        board = next.take(day, results);
    }
    // Someone may have been hidden from the grid since it was built.
    if let Some(board) = board
        && clues_visible(&state.pool, &board).await?
    {
        return Ok(Some(board));
    }
    Ok(None)
}

/// Builds the next board in the background. Skipped while players are building
/// their own, so a rush never costs more builds than it has players.
fn prepare(state: &AppState, day: NaiveDate, results: uuid::Uuid) {
    if state.next_board.building.load(Ordering::Acquire) > 0 {
        return;
    }
    let Ok(preparing) = state.next_board.preparing.clone().try_lock_owned() else {
        return;
    };
    let state = state.clone();
    tokio::spawn(async move {
        let since = Instant::now();
        match build(&state, day).await {
            Ok(Some(board)) => {
                *state.next_board.slot() = Some(Prepared {
                    day,
                    results,
                    since,
                    board,
                });
            }
            Ok(None) => {}
            Err(error) => eprintln!("Could not prepare the next practice board: {error:?}"),
        }
        drop(preparing);
    });
}

async fn build(state: &AppState, day: NaiveDate) -> Result<Option<Board>, crate::ApiError> {
    let id = seed().map_err(|_| crate::ApiError::Serialization)?;
    let mut conn = state.pool.acquire().await?;
    let catalog = catalog::load(&mut conn, day, &[]).await?;
    drop(conn);
    tokio::task::spawn_blocking(move || generate::build(day, catalog, &[], Some(id)))
        .await
        .map_err(|_| crate::ApiError::Serialization)
}

pub(crate) async fn page(State(state): State<AppState>, request: Request) -> Response {
    page_on(&state, request, game_day()).await
}

async fn page_on(state: &AppState, request: Request, day: NaiveDate) -> Response {
    let headers = request.headers();
    let Ok(user) = session::user(&state.pool, headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if !user.is_authenticated {
        return uncached(login::redirect_to_login(request.uri()));
    }
    let Some(secret) = state.secret.as_deref() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(Some(mut stored)) = StoredSession::read(&state.pool, headers, secret).await else {
        return uncached(login::redirect_to_login(request.uri()));
    };
    let Some(origin) = state.origin(headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let secure = origin.starts_with("https://");
    if let Some(current) = play(&stored)
        && scoring::breakdown(&current.guesses).finished
        && clues_visible(&state.pool, &current.board)
            .await
            .unwrap_or(false)
    {
        let Ok(mut conn) = state.pool.acquire().await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        if save(&mut conn, &current, user.id.unwrap()).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }
    let post = request.method() == Method::POST;
    let (parts, body) = request.into_parts();
    let mut status = StatusCode::OK;
    let mut data = json!({"day":day.to_string(), "infinite":true});
    if post {
        let fields = match login::parse_form(&parts.headers, body, 128 * 1024).await {
            Ok(fields) => fields,
            Err(status) => return status.into_response(),
        };
        if !login::csrf_valid(
            &parts.headers,
            fields.get("csrfmiddlewaretoken").map(String::as_str),
            &origin,
        ) {
            return login::csrf_failure();
        }
        match generate(state, day).await {
            Ok(Some(board)) if clues_visible(&state.pool, &board).await.unwrap_or(false) => {
                let Ok(value) = serde_json::value::to_raw_value(&Play {
                    board,
                    guesses: Vec::new(),
                }) else {
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                };
                stored.values.insert(SESSION_KEY.to_owned(), value);
                match stored.refresh(&state.pool, secret).await {
                    Ok(Some(session)) => {
                        let mut response =
                            redirect_with_message(URL, None, &parts.headers, secret, secure);
                        session.set_cookie(&mut response, secure);
                        return response;
                    }
                    Ok(None) => {
                        return redirect_with_message(
                            URL,
                            Some("This grid has changed. Choose a square on the current board."),
                            &parts.headers,
                            secret,
                            secure,
                        );
                    }
                    Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                }
            }
            Ok(_) => status = StatusCode::SERVICE_UNAVAILABLE,
            Err(error) => {
                eprintln!("Practice board generation failed: {error:?}");
                status = StatusCode::INTERNAL_SERVER_ERROR;
            }
        }
    } else if let Some(play) = play(&stored)
        && clues_visible(&state.pool, &play.board)
            .await
            .unwrap_or(false)
    {
        data = scoring::grid(&play.board, &play.guesses, true);
        if scoring::breakdown(&play.guesses).finished {
            let url = format!(
                "{origin}/immaculate-grid/infinite/results/{:032x}/",
                play.board.id
            );
            data["share_url"] = json!(url);
            data["share_results"] = json!(format!(
                "{}\n{url}",
                data["share_results"].as_str().unwrap_or_default()
            ));
        }
    }
    if super::archive::refresh(state, day).await.is_err()
        || personal_summary(&state.pool, user.id.unwrap(), &mut data)
            .await
            .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let messages = flash::messages(&parts.headers, secret);
    let Ok((csrf, token)) = login::csrf_tokens(&parts.headers) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    data["csrf"] = json!(token);
    data["messages"] = json!(messages);
    data["practice_post_failed"] = json!(post);
    let mut response = render(
        state,
        &user,
        &parts.uri,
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

pub(crate) async fn guess(State(state): State<AppState>, request: Request) -> Response {
    let Ok(user) = session::user(&state.pool, request.headers(), state.secret.as_deref()).await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if !user.is_authenticated {
        return uncached(login::redirect_to_login(request.uri()));
    }
    let Some(secret) = state.secret.as_deref() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(origin) = state.origin(request.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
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
            URL,
            message,
            &parts.headers,
            secret,
            origin.starts_with("https://"),
        )
    };
    let (Ok(day), Ok(board_id), Ok(attempts), Some((cell, debater))) = (
        field("day").parse(),
        field("board").parse::<u128>(),
        field("attempts").parse::<usize>(),
        submitted_move(field("give_up"), field("cell"), field("debater")),
    ) else {
        return redirect(Some(
            "Choose a square and select a debater from the search results.",
        ));
    };
    if board_id == 0 {
        return redirect(Some(
            "Choose a square and select a debater from the search results.",
        ));
    }
    let changed = "This grid has changed. Choose a square on the current board.";
    let Ok(Some(mut stored)) = StoredSession::read(&state.pool, &parts.headers, secret).await
    else {
        return redirect(Some(changed));
    };
    let Some(mut current) = play(&stored) else {
        return redirect(Some(changed));
    };
    if current.board.id != board_id
        || current.board.date != day
        || !clues_visible(&state.pool, &current.board)
            .await
            .unwrap_or(false)
    {
        return redirect(Some(changed));
    }
    match add_guesses(
        &state.pool,
        &current.board,
        &mut current.guesses,
        debater,
        cell,
        attempts,
    )
    .await
    {
        Ok(None) => {}
        Ok(issue) => return redirect(issue),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    let Ok(value) = serde_json::value::to_raw_value(&current) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    stored.values.insert(SESSION_KEY.to_owned(), value);
    let Ok(mut transaction) = state.pool.begin().await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    match stored.refresh_on(&mut transaction, secret).await {
        Ok(Some(session)) => {
            if save(&mut transaction, &current, user.id.unwrap())
                .await
                .is_err()
                || transaction.commit().await.is_err()
            {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            let mut response = redirect(None);
            session.set_cookie(&mut response, origin.starts_with("https://"));
            response
        }
        Ok(None) => redirect(Some("Your grid was updated. Choose a square to continue.")),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn save(conn: &mut AnyConnection, play: &Play, user: i64) -> Result<(), crate::ApiError> {
    if !scoring::breakdown(&play.guesses).finished {
        return Ok(());
    }
    let archive = play.board.archive_entry()?;
    let sql = if conn.backend_name() == "SQLite" {
        "INSERT INTO core_immaculategridinfiniteplay (share_key, user_id, board, guesses, completed_at, archive_reason, archive_clues)
         VALUES ($1, $2, $3, $4, CURRENT_TIMESTAMP, $5, $6) ON CONFLICT (share_key) DO NOTHING"
    } else {
        "INSERT INTO core_immaculategridinfiniteplay (share_key, user_id, board, guesses, completed_at, archive_reason, archive_clues)
         VALUES ($1, $2, CAST($3 AS JSONB), CAST($4 AS JSONB), CURRENT_TIMESTAMP, $5, $6) ON CONFLICT (share_key) DO NOTHING"
    };
    sqlx::query(sql)
        .bind(format!("{:032x}", play.board.id))
        .bind(user)
        .bind(serde_json::to_string(&play.board)?)
        .bind(serde_json::to_string(&play.guesses)?)
        .bind(archive.reason)
        .bind(archive.clues)
        .execute(conn)
        .await?;
    Ok(())
}

fn consider_games(personal: &mut PersonalBests, rows: &[AnyRow]) -> Result<(), crate::ApiError> {
    for row in rows {
        let guesses: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
        personal.consider(
            row.try_get("completed_at")?,
            Some(row.try_get("play_id")?),
            scoring::breakdown(&guesses),
            &guesses,
            row.try_get("archive_reason")?,
        );
    }
    Ok(())
}

async fn personal_summary(
    pool: &AnyPool,
    viewer: i64,
    data: &mut Value,
) -> Result<(), crate::ApiError> {
    let mut personal = PersonalBests::new(false);
    consider_games(
        &mut personal,
        &best_games(pool, 2, Some(viewer), false).await?,
    )?;
    let mut saved_id = None;
    if data["finished"] == true
        && let Some(board) = data["board_id"]
            .as_str()
            .and_then(|value| value.parse::<u128>().ok())
        && let Some((id, reason)) = sqlx::query_as::<_, (i64, Option<String>)>(
            "SELECT CAST(id AS BIGINT), archive_reason
             FROM core_immaculategridinfiniteplay WHERE share_key=$1 AND user_id=$2",
        )
        .bind(format!("{board:032x}"))
        .bind(viewer)
        .fetch_optional(pool)
        .await?
    {
        data["archive_reason"] = json!(reason);
        saved_id = Some(id);
    }
    let scores = personal.rows()?;
    if let Some(best) = scores.first() {
        data["personal_best"] = best.clone();
        if data["archive_reason"].is_null() && data["score"] == best["score"] && saved_id.is_some()
        {
            // A second device might have tied this board since it was finished.
            if scores
                .get(1)
                .is_some_and(|other| other["score"] == best["score"])
            {
                data["tied_best"] = json!(true);
            } else if best["infinite_id"].as_i64() == saved_id {
                data["previous_best"] = json!(scores.get(1));
            }
        }
    }
    Ok(())
}

pub(super) struct Rankings {
    pub leaders: Vec<Value>,
    pub personal: Vec<Value>,
}

/// The best finished games overall or for one player, with every game that ties the last.
async fn best_games(
    pool: &AnyPool,
    count: usize,
    player: Option<i64>,
    archived: bool,
) -> Result<Vec<AnyRow>, sqlx::Error> {
    let games = if player.is_some() {
        "FROM core_immaculategridinfiniteplay p WHERE p.finished AND p.user_id = $1"
    } else {
        "FROM core_immaculategridinfiniteplay p WHERE p.finished"
    };
    let scope = if archived { "IS NOT NULL" } else { "IS NULL" };
    let games = format!("{games} AND p.archive_reason {scope}");
    let last = count - 1;
    let sql = format!(
        "SELECT CAST(p.user_id AS BIGINT) AS id, p.share_key, CAST(p.id AS BIGINT) AS play_id, p.archive_reason,
        CAST(p.guesses AS TEXT) AS guesses, CAST(p.completed_at AS TEXT) AS completed_at,
        u.username, u.first_name, u.last_name, u.grid_incognito_key
        FROM (SELECT p.* {games} AND p.score >= COALESCE(
            (SELECT p.score {games} ORDER BY p.score DESC LIMIT 1 OFFSET {last}),
            (SELECT MIN(p.score) {games}))) p
        JOIN core_user u ON u.id = p.user_id ORDER BY p.id"
    );
    let mut query = sqlx::query(AssertSqlSafe(sql));
    if let Some(player) = player {
        query = query.bind(player);
    }
    query.fetch_all(pool).await
}

pub(super) async fn rankings(
    pool: &AnyPool,
    viewer: i64,
    archived: bool,
) -> Result<Rankings, crate::ApiError> {
    let mut leaders = Vec::new();
    for row in best_games(pool, 10, None, archived).await? {
        let guesses: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
        let id = row.try_get("id")?;
        let completed: &str = row.try_get("completed_at")?;
        let mut entry = serde_json::to_value(scoring::breakdown(&guesses))
            .map_err(|_| crate::ApiError::Serialization)?;
        entry["id"] = json!(id);
        entry["name"] = json!(super::player_name(&row, id)?);
        entry["share_key"] = json!(row.try_get::<&str, _>("share_key")?);
        entry["day"] = json!(completed.get(..10));
        entry["archive_reason"] = json!(row.try_get::<Option<&str>, _>("archive_reason")?);
        leaders.push(entry);
    }
    super::rank(&mut leaders, viewer);
    leaders.truncate(10);
    let mut personal = PersonalBests::new(true);
    consider_games(
        &mut personal,
        &best_games(pool, 10, Some(viewer), archived).await?,
    )?;
    Ok(Rankings {
        leaders,
        personal: personal.rows()?,
    })
}

pub(crate) async fn result(
    State(state): State<AppState>,
    Path(key): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if super::archive::refresh(&state, game_day()).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let row = sqlx::query("SELECT CAST(p.user_id AS BIGINT) AS id, CAST(p.board AS TEXT) AS board, p.archive_reason,
        CAST(p.guesses AS TEXT) AS guesses, u.username, u.first_name, u.last_name, u.grid_incognito_key
        FROM core_immaculategridinfiniteplay p JOIN core_user u ON u.id = p.user_id WHERE p.share_key = $1")
        .bind(key).fetch_optional(&state.pool).await;
    let row = match row {
        Ok(Some(row)) => row,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let (Ok(board), Ok(guesses)) = (
        serde_json::from_str::<Board>(row.get("board")),
        serde_json::from_str::<Vec<Guess>>(row.get("guesses")),
    ) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if !board.valid_shape()
        || !scoring::breakdown(&guesses).finished
        || !clues_visible(&state.pool, &board).await.unwrap_or(false)
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(name) = super::player_name(&row, row.get("id")) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut data = scoring::grid(&board, &guesses, true);
    data["player_name"] = json!(name);
    data["archive_reason"] = json!(row.get::<Option<&str>, _>("archive_reason"));
    data["read_only"] = json!(true);
    data["own_board"] = json!(false);
    data["miss_names"] = Value::Null;
    render(
        &state,
        &user,
        &uri,
        "immaculate_grid/player_board.html",
        data,
        StatusCode::OK,
    )
}

#[cfg(test)]
mod tests;
