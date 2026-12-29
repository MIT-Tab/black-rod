//! An invitation identifies a pair of players and immutable rules. Each rematch
//! adds a new board and two independent plays under the same invitation.
mod store;

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::{NaiveDate, Utc};
use serde_json::{Value, json};
use sqlx::{AnyPool, Row, any::AnyRow};
use uuid::Uuid;

use crate::{ApiError, AppState, flash, login, session};

use super::{
    Board, CELLS, Guess, clues_visible, game_day, pick_guess, practice, redirect_with_message,
    render, scoring, uncached,
};

const LOBBY: &str = "/immaculate-grid/infinite/1v1/";
const COUNTDOWN_MS: i64 = 4000;
const CHANGED: &str = "The round has changed. Check the current board.";
type Fields = HashMap<String, String>;

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn field<'a>(fields: &'a Fields, key: &str) -> &'a str {
    fields.get(key).map(|v| v.trim()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rules {
    Race,
    Points(Option<i64>),
    Penalty { points: i64, seconds: i64 },
}

impl Rules {
    fn parse(fields: &Fields) -> Result<Self, &'static str> {
        match field(fields, "mode") {
            "race" => Ok(Self::Race),
            "points" => match field(fields, "time_limit_seconds") {
                "" => Ok(Self::Points(None)),
                value => match value.parse() {
                    Ok(seconds @ 30..=3600) => Ok(Self::Points(Some(seconds))),
                    _ => Err("Choose a time limit from 30 to 3600 seconds or leave it blank."),
                },
            },
            "penalty" => {
                let Ok(points @ 1..=100) = field(fields, "penalty_points").parse() else {
                    return Err("Choose a penalty from 1 to 100 points.");
                };
                let Ok(seconds @ 1..=600) = field(fields, "penalty_interval_seconds").parse()
                else {
                    return Err("Choose an interval from 1 to 600 seconds.");
                };
                Ok(Self::Penalty { points, seconds })
            }
            _ => Err("Choose a 1v1 mode."),
        }
    }

    fn from_row(row: &AnyRow) -> Result<Self, ApiError> {
        Ok(match row.try_get::<&str, _>("mode")? {
            "race" => Self::Race,
            "points" => Self::Points(row.try_get("time_limit_seconds")?),
            "penalty" => Self::Penalty {
                points: row.try_get("penalty_points")?,
                seconds: row.try_get("penalty_interval_seconds")?,
            },
            _ => return Err(ApiError::Serialization),
        })
    }

    fn settings(self) -> String {
        match self {
            Self::Race => String::new(),
            Self::Points(None) => "No time limit".into(),
            Self::Points(Some(s)) => format!("{}:{:02}", s / 60, s % 60),
            Self::Penalty { points, seconds } => {
                let unit = if points == 1 { "pt" } else { "pts" };
                format!("−{points} {unit} every {seconds}s")
            }
        }
    }

    fn label(self) -> String {
        match self {
            Self::Race => "First to finish".into(),
            Self::Points(Some(_)) => format!("Most points · {} limit", self.settings()),
            Self::Points(None) => "Most points · No time limit".into(),
            Self::Penalty { .. } => format!("Time penalty · {}", self.settings()),
        }
    }

    fn penalty(self, elapsed_ms: i64) -> i64 {
        match self {
            Self::Penalty { points, seconds } => elapsed_ms.max(0) / (seconds * 1000) * points,
            _ => 0,
        }
    }
}

struct Player {
    moves: i64,
    solved: i64,
    score: i64,
    locked: Option<i64>,
}

struct Room {
    code: String,
    rules: Rules,
    host: i64,
    guest: Option<i64>,
    ready: Option<i64>,
    round: i64,
    starts: Option<i64>,
    ends: Option<i64>,
    me: Player,
    opponent: Player,
}

impl Room {
    fn participant(&self, user: i64) -> bool {
        user == self.host || self.guest == Some(user)
    }

    fn opponent_id(&self, user: i64) -> Option<i64> {
        if self.host == user {
            self.guest
        } else {
            Some(self.host)
        }
    }

    fn phase(&self, now: i64) -> &'static str {
        match self.starts {
            None => "waiting",
            Some(start) if now < start => "countdown",
            _ if self.ends.is_some_and(|end| now >= end) => "finished",
            _ => "playing",
        }
    }

    // Locking a score is irreversible, even if the opponent is still playing.
    fn can_review(&self, now: i64) -> bool {
        self.phase(now) == "finished" || self.me.locked.is_some()
    }

    fn summary(&self, player: &Player, now: i64) -> Value {
        let end = player
            .locked
            .unwrap_or_else(|| self.ends.unwrap_or(now).min(now));
        let elapsed = (end - self.starts.unwrap_or(end)).max(0);
        let penalty = self.rules.penalty(elapsed);
        // A locked score already includes its final time penalty.
        let score = player.score - if player.locked.is_none() { penalty } else { 0 };
        json!({"solved":player.solved, "score":score, "penalty":penalty,
               "elapsed":duration(elapsed), "locked":player.locked.is_some()})
    }

    fn snapshot(&self, user: i64, now: i64) -> Value {
        let phase = self.phase(now);
        let ready = self.ready == Some(user);
        let other_ready = self.ready.is_some() && !ready;
        // Reload only for transitions that change controls or our own board.
        // Opponent moves must never interrupt an open guess dialog.
        let version = format!(
            "{}-{phase}-{}-{ready}-{other_ready}-{}-{}",
            self.round,
            self.guest.is_some(),
            self.me.moves,
            self.me.locked.is_some()
        );
        json!({
            "phase":phase, "round":self.round, "version":version, "now":now,
            "starts":self.starts, "ends":self.ends, "ready":ready, "other_ready":other_ready,
            "other_moves":self.opponent.moves,
            "me":self.summary(&self.me, now), "opponent":self.summary(&self.opponent, now),
        })
    }
}

fn duration(ms: i64) -> String {
    format!("{}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}

pub(crate) async fn lobby(State(state): State<AppState>, request: Request) -> Response {
    handle(&state, None, request).await.unwrap_or_else(failure)
}

pub(crate) async fn room(
    State(state): State<AppState>,
    Path(code): Path<String>,
    request: Request,
) -> Response {
    handle(&state, Some(&code), request)
        .await
        .unwrap_or_else(failure)
}

fn failure(error: ApiError) -> Response {
    eprintln!("Immaculate Grid duel failed: {error:?}");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

async fn handle(
    state: &AppState,
    code: Option<&str>,
    request: Request,
) -> Result<Response, ApiError> {
    let (parts, body) = request.into_parts();
    let headers = &parts.headers;
    let user = session::user(&state.pool, headers, state.secret.as_deref()).await?;
    let Some(id) = user.id else {
        return Ok(uncached(login::redirect_to_login(&parts.uri)));
    };
    let Some(origin) = state.origin(headers) else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    let secret = state.secret.as_deref().ok_or(ApiError::Serialization)?;
    let secure = origin.starts_with("https://");
    let mut current = None;
    if let Some(code) = code {
        let Some(room) = store::load(&state.pool, code, id).await? else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        let member = room.participant(id);
        let query = login::form_values(parts.uri.query().unwrap_or_default().as_bytes());
        let poll = field(&query, "state") == "1";
        if !member && (room.guest.is_some() || poll) {
            return Ok(uncached(
                (StatusCode::FORBIDDEN, "This 1v1 room is full or private.").into_response(),
            ));
        }
        if poll && parts.method == Method::GET {
            let now = now_ms();
            let mut live = room.snapshot(id, now);
            // Most polls need only the small room summary. The client can skip
            // an unchanged grid, but only the server decides whether to reveal.
            if matches!(room.phase(now), "playing" | "finished")
                && field(&query, "seen").parse::<i64>() != Ok(room.opponent.moves)
            {
                let other = room.opponent_id(id).ok_or(ApiError::Serialization)?;
                live["opponent"]["squares"] = if room.can_review(now) {
                    let Some((board, guesses)) =
                        store::play(&state.pool, code, room.round, other).await?
                    else {
                        return Ok(uncached(StatusCode::NOT_FOUND.into_response()));
                    };
                    if !clues_visible(&state.pool, &board).await? {
                        return Ok(uncached(StatusCode::NOT_FOUND.into_response()));
                    }
                    scoring::duel_squares(&guesses, Some(&board))
                } else {
                    let guesses = store::opponent_guesses(&state.pool, &room, other).await?;
                    scoring::duel_squares(&guesses, None)
                };
            }
            return Ok(uncached(Json(live).into_response()));
        }
        current = Some(room);
    }
    if parts.method == Method::POST {
        let fields = match login::parse_form(headers, body, 64 * 1024).await {
            Ok(fields) => fields,
            Err(status) => return Ok(status.into_response()),
        };
        if !login::csrf_valid(
            headers,
            fields.get("csrfmiddlewaretoken").map(String::as_str),
            &origin,
        ) {
            return Ok(login::csrf_failure());
        }
        let redirect =
            |url: &str, message| redirect_with_message(url, message, headers, secret, secure);
        if let Some(room) = current {
            let message = action(state, &room, id, &fields, game_day()).await?;
            return Ok(redirect(&format!("{LOBBY}{}/", room.code), message));
        }
        let rules = match Rules::parse(&fields) {
            Ok(rules) => rules,
            Err(message) => return Ok(redirect(LOBBY, Some(message))),
        };
        let code = Uuid::new_v4().simple().to_string();
        store::create(&state.pool, &code, id, rules).await?;
        return Ok(redirect(&format!("{LOBBY}{code}/"), None));
    }

    let (template, mut data) = if let Some(room) = current {
        if room.phase(now_ms()) == "finished" {
            super::archive::refresh(state, game_day()).await?;
        }
        let mut data = room_data(&state.pool, &room, id).await?;
        data["invite_url"] = json!(format!("{origin}{LOBBY}{}/", room.code));
        ("immaculate_grid/duel_room.html", data)
    } else {
        (
            "immaculate_grid/duel_lobby.html",
            json!({"rooms":store::recent(&state.pool, id).await?}),
        )
    };
    let messages = flash::messages(headers, secret);
    let (cookie, csrf) = login::csrf_tokens(headers).map_err(|_| ApiError::Serialization)?;
    data["csrf"] = json!(csrf);
    data["messages"] = json!(messages);
    let mut response = render(state, &user, &parts.uri, template, data, StatusCode::OK);
    login::set_csrf_cookie(&mut response, &cookie, secure);
    if !messages.is_empty() {
        flash::clear(&mut response, secure);
    }
    Ok(response)
}

async fn action(
    state: &AppState,
    room: &Room,
    user: i64,
    fields: &Fields,
    day: NaiveDate,
) -> Result<Option<&'static str>, ApiError> {
    let pool = &state.pool;
    let action = field(fields, "action");
    if !room.participant(user) {
        if action == "join" && store::join(pool, &room.code, user).await? {
            return Ok(None);
        }
        return Ok(Some("This invitation is no longer available."));
    }
    if field(fields, "round").parse::<i64>() != Ok(room.round) {
        return Ok(Some(CHANGED));
    }
    let phase = room.phase(now_ms());
    if matches!(phase, "waiting" | "finished")
        && let Some(other) = room.opponent_id(user)
    {
        match action {
            "cancel" => {
                store::ready(pool, room, user, true).await?;
                return Ok(None);
            }
            "ready" => {
                if room.ready == Some(user)
                    || (room.ready.is_none() && store::ready(pool, room, user, false).await?)
                {
                    return Ok(None);
                }
                // The other player may have clicked at the same time. Recheck
                // before generation, then atomically claim this particular round.
                let Some(current) = store::load(pool, &room.code, user).await? else {
                    return Ok(Some(CHANGED));
                };
                if current.round != room.round || current.ready != Some(other) {
                    return Ok(Some(CHANGED));
                }
                let Some(board) = practice::generate(state, day).await? else {
                    return Ok(Some("A random board is unavailable. Try again."));
                };
                if !clues_visible(pool, &board).await?
                    || !store::start(pool, room, other, &board).await?
                {
                    return Ok(Some(CHANGED));
                }
                return Ok(None);
            }
            _ => {}
        }
    }
    if phase != "playing"
        || room.me.locked.is_some()
        || field(fields, "attempts").parse::<i64>() != Ok(room.me.moves)
    {
        return Ok(Some(CHANGED));
    }
    let Some((board, mut guesses)) = store::play(pool, &room.code, room.round, user).await? else {
        return Ok(Some(CHANGED));
    };
    if field(fields, "board").parse::<u128>() != Ok(board.id)
        || guesses.len() as i64 != room.me.moves
        || !clues_visible(pool, &board).await?
    {
        return Ok(Some(CHANGED));
    }
    let lock = action == "lock";
    if room.rules == Rules::Race && (lock || fields.contains_key("give_up")) {
        return Ok(Some("You must solve all nine squares in a race."));
    }
    if !lock {
        if !action.is_empty() || fields.contains_key("give_up") {
            return Ok(Some(CHANGED));
        }
        let (Ok(cell @ 0..CELLS), Ok(debater)) = (
            field(fields, "cell").parse::<usize>(),
            field(fields, "debater").parse(),
        ) else {
            return Ok(Some("Choose a square and select a debater."));
        };
        match pick_guess(pool, &board, &guesses, Some(debater), cell, guesses.len()).await? {
            Ok(guess) => guesses.push(guess),
            Err(message) => return Ok(Some(message)),
        }
    }
    Ok((!store::apply(pool, room, user, &guesses, lock).await?).then_some(CHANGED))
}

async fn room_data(pool: &AnyPool, room: &Room, user: i64) -> Result<Value, ApiError> {
    let now = now_ms();
    let phase = room.phase(now);
    let member = room.participant(user);
    let opponent = match room.opponent_id(user) {
        Some(id) => Some(store::name(pool, id).await?),
        None => None,
    };
    let url = format!("{LOBBY}{}/", room.code);
    let mut data = json!({
        "member":member, "opponent_name":opponent, "room_url":url, "guess_url":url,
        "code":room.code, "duel":true, "race":room.rules==Rules::Race,
        "has_penalty":matches!(room.rules,Rules::Penalty{..}), "rules":room.rules.label(), "live":room.snapshot(user,now),
    });
    if !member || room.round == 0 {
        return Ok(data);
    }
    if phase == "countdown" {
        return Ok(data);
    }
    let Some((board, guesses)) = store::play(pool, &room.code, room.round, user).await? else {
        return Err(ApiError::Serialization);
    };
    if !clues_visible(pool, &board).await? {
        data["unavailable"] = json!(true);
        return Ok(data);
    }
    if let Value::Object(grid) = scoring::grid(&board, &guesses, true) {
        data.as_object_mut().unwrap().extend(grid);
    }
    let finished = phase == "finished";
    if finished || room.round > 1 {
        data["history"] = store::history(pool, room, user, now).await?;
    }
    data["finished"] = json!(finished);
    let reveal = room.can_review(now);
    data["read_only"] = json!(reveal);
    data["own_board"] = json!(true);
    let other = room.opponent_id(user).ok_or(ApiError::Serialization)?;
    let other_guesses = store::opponent_guesses(pool, room, other).await?;
    data["opponent_squares"] = scoring::duel_squares(&other_guesses, reveal.then_some(&board));
    if finished {
        data["outcome"] = data["history"]["results"][0]["outcome"].clone();
        data["archive_reason"] = data["history"]["results"][0]["archive_reason"].clone();
    }
    Ok(data)
}

pub(super) async fn review(
    pool: &AnyPool,
    fields: &Fields,
    user: i64,
    board_id: u128,
    day: NaiveDate,
) -> Result<Option<(Board, Vec<Guess>)>, ApiError> {
    let code = field(fields, "room");
    let Some(room) = store::load(pool, code, user).await? else {
        return Ok(None);
    };
    if !room.participant(user) || !room.can_review(now_ms()) {
        return Ok(None);
    }
    Ok(store::play(pool, code, room.round, user)
        .await?
        .filter(|(board, _)| board.id == board_id && board.date == day))
}

fn saved_query(code: &str, round: i64) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("room", code)
        .append_pair("round", &round.to_string())
        .finish()
}

fn finish_time(row: &AnyRow) -> Result<chrono::DateTime<Utc>, ApiError> {
    chrono::DateTime::from_timestamp_millis(row.try_get("ends_ms")?)
        .ok_or(ApiError::InvalidStoredDate)
}

// A room may have moved on to a rematch. Check this particular round before
// loading the board, including when the client asks for a single square.
pub(super) async fn saved(
    pool: &AnyPool,
    user: i64,
    code: &str,
    round: i64,
) -> Result<Option<super::history::Saved>, ApiError> {
    let Some(row) = sqlx::query(
        "SELECT p.score,g.ends_ms,g.archive_reason,COALESCE(p.locked_ms,g.ends_ms)-g.starts_ms AS elapsed,
        s.mode,s.time_limit_seconds,s.penalty_points,s.penalty_interval_seconds,
        o.user_id AS opponent_id, CAST(o.guesses AS TEXT) AS opponent_guesses,
        u.username,u.first_name,u.last_name,u.grid_incognito_key
        FROM core_immaculategridduelplay p JOIN core_immaculategridduelgame g USING(invite_code,round_number)
        JOIN core_immaculategridduelseries s ON s.invite_code=g.invite_code
        JOIN core_immaculategridduelplay o ON o.invite_code=g.invite_code AND o.round_number=g.round_number
            AND o.user_id=CASE WHEN s.host_id=p.user_id THEN s.guest_id ELSE s.host_id END
        JOIN core_user u ON u.id=o.user_id
        WHERE p.user_id=$1 AND p.invite_code=$2 AND p.round_number=$3 AND g.ends_ms<=$4
            AND p.moves>0 AND (s.mode<>'race' OR p.solved=9)",
    ).bind(user).bind(code).bind(round).bind(now_ms()).fetch_optional(pool).await? else {
        return Ok(None);
    };
    let Some((board, guesses)) = store::play(pool, code, round, user).await? else {
        return Ok(None);
    };
    let rules = Rules::from_row(&row)?;
    let elapsed = row.try_get("elapsed")?;
    let mode: &str = row.try_get("mode")?;
    let other = super::player_name(&row, row.try_get("opponent_id")?)?;
    let other_guesses: Vec<Guess> = serde_json::from_str(row.try_get("opponent_guesses")?)?;
    let squares = scoring::duel_squares(&other_guesses, Some(&board));
    Ok(Some(super::history::Saved {
        board,
        guesses,
        finished_at: finish_time(&row)?,
        query: saved_query(code, round),
        section: format!("duel-{mode}-personal"),
        archive_reason: row.try_get("archive_reason")?,
        duel: Some(
            json!({"label":rules.label(),"number":round,"score":row.try_get::<i64,_>("score")?,
            "elapsed":duration(elapsed),"time_penalty":rules.penalty(elapsed),
            "opponent_name":other, "squares":squares}),
        ),
    }))
}

async fn top_rounds(
    pool: &AnyPool,
    viewer: i64,
    mode: &str,
    now: i64,
    personal: bool,
    archived: bool,
) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT p.user_id,p.score,p.solved,COALESCE(p.locked_ms,g.ends_ms)-g.starts_ms AS elapsed,
        s.mode,s.time_limit_seconds,s.penalty_points,s.penalty_interval_seconds,g.archive_reason,
        u.username,u.first_name,u.last_name,u.grid_incognito_key,g.ends_ms,g.round_number,g.invite_code,
        CASE WHEN p.user_id=$3 THEN CAST(p.guesses AS TEXT) END AS guesses
        FROM core_immaculategridduelplay p JOIN core_immaculategridduelgame g USING(invite_code,round_number)
        JOIN core_immaculategridduelseries s ON s.invite_code=g.invite_code
        JOIN core_user u ON u.id=p.user_id
        WHERE s.mode=$1 AND g.ends_ms<=$2 AND p.moves>0 AND (s.mode<>'race' OR p.solved=9)
            AND (p.user_id=$3 OR $3 IS NULL) AND (g.archive_reason IS NOT NULL)=$4
        ORDER BY CASE WHEN s.mode='race' THEN COALESCE(p.locked_ms,g.ends_ms)-g.starts_ms ELSE -p.score END,
        g.ends_ms,p.user_id,g.invite_code,g.round_number LIMIT 10",
    )
    .bind(mode)
    .bind(now)
    .bind(personal.then_some(viewer))
    .bind(archived)
    .fetch_all(pool)
    .await?;
    let mut entries = Vec::new();
    let mut previous = None;
    let mut rank = 0;
    for row in rows {
        let id = row.try_get("user_id")?;
        let elapsed: i64 = row.try_get("elapsed")?;
        let score: i64 = row.try_get("score")?;
        let key = if mode == "race" { elapsed } else { score };
        if previous != Some(key) {
            rank = entries.len() + 1;
            previous = Some(key);
        }
        let rules = Rules::from_row(&row)?;
        let mut entry = json!({"rank":rank,"score":score,"elapsed":duration(elapsed),
            "solved":row.try_get::<i64,_>("solved")?, "settings":rules.settings()});
        entry["archive_reason"] = json!(row.try_get::<Option<&str>, _>("archive_reason")?);
        if personal {
            let guesses: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
            super::history::completion(&mut entry, finish_time(&row)?);
            entry["board_key"] = json!("me");
            entry["query"] = json!(saved_query(
                row.try_get("invite_code")?,
                row.try_get("round_number")?
            ));
            entry["squares"] = super::history::squares(&guesses);
        } else {
            entry["name"] = json!(super::player_name(&row, id)?);
            entry["is_viewer"] = json!(id == viewer);
        }
        entries.push(entry);
    }
    Ok(entries)
}

pub(super) async fn rankings(
    pool: &AnyPool,
    viewer: i64,
    archived: bool,
) -> Result<Vec<Value>, ApiError> {
    let mut tables = Vec::new();
    let now = now_ms();
    for (mode, label) in [
        ("race", "First to finish"),
        ("points", "Most points"),
        ("penalty", "Time penalty"),
    ] {
        let entries = top_rounds(pool, viewer, mode, now, false, archived).await?;
        let personal = top_rounds(pool, viewer, mode, now, true, archived).await?;
        tables.push(json!({"label":label,"mode":mode,"entries":entries,
            "personal":personal, "section":format!("duel-{mode}-personal")}));
    }
    Ok(tables)
}

#[cfg(test)]
mod tests;
