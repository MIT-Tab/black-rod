use axum::{
    extract::{OriginalUri, Path, Request, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{AnyConnection, AnyPool, Row};
use tokio_stream::StreamExt;

use crate::{
    AppState, flash, login,
    session::{self, StoredSession},
};

use super::{
    Board, CELLS, Guess, catalog, clues_visible, game_day, generate, pick_guess,
    redirect_with_message, render, scoring, submitted_debater, uncached,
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

async fn generate(state: &AppState) -> Result<Option<Board>, crate::ApiError> {
    let id = seed().map_err(|_| crate::ApiError::Serialization)?;
    let day = game_day();
    let mut conn = state.pool.acquire().await?;
    let catalog = catalog::load(&mut conn, day, &[]).await?;
    drop(conn);
    tokio::task::spawn_blocking(move || generate::build(day, catalog, &[], Some(id)))
        .await
        .map_err(|_| crate::ApiError::Serialization)
}

pub(crate) async fn page(State(state): State<AppState>, request: Request) -> Response {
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
    let mut data = json!({"day":game_day().to_string(), "infinite":true});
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
        match generate(&state).await {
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
    let messages = flash::messages(&parts.headers, secret);
    let Ok((csrf, token)) = login::csrf_tokens(&parts.headers) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    data["csrf"] = json!(token);
    data["messages"] = json!(messages);
    data["practice_post_failed"] = json!(post);
    let mut response = render(
        &state,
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
    let (Ok(day), Ok(board_id), Ok(cell), Ok(attempts), Ok(debater)) = (
        field("day").parse(),
        field("board").parse::<u128>(),
        field("cell").parse::<usize>(),
        field("attempts").parse::<usize>(),
        submitted_debater(field("give_up"), field("debater")),
    ) else {
        return redirect(Some(
            "Choose a square and select a debater from the search results.",
        ));
    };
    if cell >= CELLS || board_id == 0 {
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
    match pick_guess(
        &state.pool,
        &current.board,
        &current.guesses,
        debater,
        cell,
        attempts,
    )
    .await
    {
        Ok(Ok(guess)) => current.guesses.push(guess),
        Ok(Err(issue)) => return redirect(Some(issue)),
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
    let sql = if conn.backend_name() == "SQLite" {
        "INSERT INTO core_immaculategridinfiniteplay (share_key, user_id, board, guesses, completed_at)
         VALUES ($1, $2, $3, $4, CURRENT_TIMESTAMP) ON CONFLICT (share_key) DO NOTHING"
    } else {
        "INSERT INTO core_immaculategridinfiniteplay (share_key, user_id, board, guesses, completed_at)
         VALUES ($1, $2, CAST($3 AS JSONB), CAST($4 AS JSONB), CURRENT_TIMESTAMP) ON CONFLICT (share_key) DO NOTHING"
    };
    sqlx::query(sql)
        .bind(format!("{:032x}", play.board.id))
        .bind(user)
        .bind(serde_json::to_string(&play.board)?)
        .bind(serde_json::to_string(&play.guesses)?)
        .execute(conn)
        .await?;
    Ok(())
}

pub(super) async fn rankings(pool: &AnyPool, viewer: i64) -> Result<Vec<Value>, crate::ApiError> {
    let mut rows = sqlx::query(
        "SELECT CAST(p.user_id AS BIGINT) AS id, p.share_key,
        CAST(p.guesses AS TEXT) AS guesses, SUBSTR(CAST(p.completed_at AS TEXT), 1, 10) AS day,
        u.username, u.first_name, u.last_name, u.grid_incognito_key
        FROM core_immaculategridinfiniteplay p JOIN core_user u ON u.id = p.user_id",
    )
    .fetch(pool);
    let mut leaders = Vec::new();
    while let Some(row) = rows.next().await {
        let row = row?;
        let guesses: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
        let score = scoring::breakdown(&guesses);
        if !score.finished {
            continue;
        }
        let id = row.try_get("id")?;
        let name = super::player_name(&row, id)?;
        let mut entry = serde_json::to_value(score).map_err(|_| crate::ApiError::Serialization)?;
        entry["id"] = json!(id);
        entry["name"] = json!(name);
        entry["share_key"] = json!(row.try_get::<&str, _>("share_key")?);
        entry["day"] = json!(row.try_get::<&str, _>("day")?);
        leaders.push(entry);
        super::rank(&mut leaders, viewer);
        leaders.truncate(10);
    }
    Ok(leaders)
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
    let row = sqlx::query("SELECT CAST(p.user_id AS BIGINT) AS id, CAST(p.board AS TEXT) AS board,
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
mod tests {
    use super::*;
    use sqlx::any::{AnyPoolOptions, install_default_drivers};

    #[tokio::test]
    async fn completed_games_survive_sessions_and_share_only_public_results() {
        install_default_drivers();
        let pool = AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE core_user (id BIGINT, username TEXT, first_name TEXT, last_name TEXT, grid_incognito_key TEXT)",
            "INSERT INTO core_user VALUES (1, 'Private player', '', '', 'hidden')",
            "CREATE TABLE core_immaculategridinfiniteplay (id INTEGER PRIMARY KEY, share_key TEXT UNIQUE, user_id BIGINT, board TEXT, guesses TEXT, completed_at TEXT)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        let board = Board {
            id: u128::MAX,
            date: game_day(),
            rows: (0..3)
                .map(|i| super::super::scoring::Clue {
                    key: i.to_string(),
                    label: i.to_string(),
                    subject: None,
                })
                .collect(),
            columns: (0..3)
                .map(|i| super::super::scoring::Clue {
                    key: i.to_string(),
                    label: i.to_string(),
                    subject: None,
                })
                .collect(),
            answers: vec![Default::default(); 9],
            aliases: Default::default(),
            clue_memberships: Default::default(),
        };
        let mut play = Play {
            board,
            guesses: Vec::new(),
        };
        let mut conn = pool.acquire().await.unwrap();
        save(&mut conn, &play, 1).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM core_immaculategridinfiniteplay")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!(count, 0);
        play.guesses = (0..9)
            .map(|cell| Guess {
                cell,
                person: format!("d{cell}"),
                debater_id: None,
                name: format!("Answer {cell}"),
                score: Some(70),
            })
            .collect();
        play.guesses.push(Guess {
            cell: 0,
            person: "miss".into(),
            debater_id: None,
            name: "Private incorrect guess".into(),
            score: None,
        });
        save(&mut conn, &play, 1).await.unwrap();
        save(&mut conn, &play, 1).await.unwrap();
        drop(conn);
        let leaders = rankings(&pool, 1).await.unwrap();
        assert_eq!(leaders.len(), 1);
        assert_eq!(leaders[0]["score"], 625);
        assert_eq!(leaders[0]["name"], "Incognito");
        let response = result(
            State(AppState::new(pool, 2026)),
            Path(format!("{:032x}", u128::MAX)),
            OriginalUri("/immaculate-grid/infinite/results/test/".parse().unwrap()),
            HeaderMap::new(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(html.contains("625 total points"));
        assert!(html.contains("Incognito"));
        assert!(!html.contains("Private player"));
        assert!(!html.contains("Private incorrect guess"));
        assert!(!html.contains("data-review-cell"));
    }
}
