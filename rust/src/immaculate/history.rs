//! Personal leaderboard entries and read-only access to the owner's saved games.
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use axum::{
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde_json::{Value, json};
use sqlx::{AnyPool, Row};

use super::{Board, Guess, assign_places, clues_visible, duel, game_time, render, scoring};
use crate::{ApiError, AppState, session};

pub(super) fn squares(guesses: &[Guess]) -> Value {
    let solved = scoring::solved(guesses);
    json!(
        (0..scoring::CELLS)
            .map(|i| solved.get(&i).and_then(|guess| guess.score))
            .collect::<Vec<_>>()
    )
}

// SQLite stores UTC without an offset. PostgreSQL includes the session offset.
pub(super) fn completed_at(timestamp: &str) -> Result<DateTime<Utc>, ApiError> {
    DateTime::parse_from_str(timestamp, "%Y-%m-%d %H:%M:%S%.f%#z")
        .map(|time| time.to_utc())
        .or_else(|_| {
            NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%d %H:%M:%S%.f").map(|t| t.and_utc())
        })
        .map_err(|_| ApiError::InvalidStoredDate)
}

pub(super) fn completion(entry: &mut Value, at: DateTime<Utc>) {
    let local = game_time(at);
    entry["completed_day"] = json!(local.date_naive());
    entry["clock"] = json!(local.format("%-I:%M %p EST").to_string());
}

// Keep different plays on the same day, including equal scores in the same second.
type Place = (Reverse<i64>, String, Option<i64>);

pub(super) struct PersonalBests {
    full: bool,
    entries: BTreeMap<Place, Value>,
}

impl PersonalBests {
    pub(super) fn new(full: bool) -> Self {
        Self {
            full,
            entries: BTreeMap::new(),
        }
    }

    pub(super) fn consider(
        &mut self,
        when: &str,
        infinite_id: Option<i64>,
        score: scoring::Score,
        guesses: &[Guess],
        archive_reason: Option<&str>,
    ) {
        if !score.finished {
            return;
        }
        // Game pages need only the record and the score it beat.
        let limit = if self.full { 10 } else { 2 };
        let key = (Reverse(score.score), when.to_owned(), infinite_id);
        if self.entries.len() == limit
            && self
                .entries
                .keys()
                .next_back()
                .is_some_and(|last| &key >= last)
        {
            return;
        }
        let mut entry = json!({"score":score.score, "day":when});
        if let Some(id) = infinite_id {
            entry["infinite_id"] = json!(id);
        }
        if self.full {
            entry["board_key"] = json!("me");
            entry["attempts"] = json!(score.attempts);
            entry["penalty"] = json!(score.penalty);
            entry["squares"] = squares(guesses);
            entry["archive_reason"] = json!(archive_reason);
        }
        self.entries.insert(key, entry);
        if self.entries.len() > limit {
            self.entries.pop_last();
        }
    }

    pub(super) fn rows(self) -> Result<Vec<Value>, ApiError> {
        let mut rows: Vec<_> = self.entries.into_values().collect();
        if !self.full {
            return Ok(rows);
        }
        for row in &mut rows {
            if row["infinite_id"].is_number() {
                let at = completed_at(row["day"].as_str().ok_or(ApiError::InvalidStoredDate)?)?;
                completion(row, at);
            }
        }
        assign_places(&mut rows);
        Ok(rows)
    }
}

pub(super) struct Saved {
    pub board: Board,
    pub guesses: Vec<Guess>,
    pub finished_at: DateTime<Utc>,
    pub query: String,
    pub section: String,
    pub archive_reason: Option<String>,
    pub duel: Option<Value>,
}

// Both the page and the answer key must use the same owner and completion checks.
// The current practice session and public share links are independent of this path.
pub(super) async fn load(
    pool: &AnyPool,
    user: i64,
    fields: &HashMap<String, String>,
) -> Result<Option<Saved>, ApiError> {
    if let Some(value) = fields.get("infinite") {
        let Ok(id) = value.parse::<i64>() else {
            return Ok(None);
        };
        let Some(row) = sqlx::query(
            "SELECT CAST(board AS TEXT) AS board, CAST(guesses AS TEXT) AS guesses,
                    CAST(completed_at AS TEXT) AS completed_at, archive_reason
             FROM core_immaculategridinfiniteplay WHERE id=$1 AND user_id=$2",
        )
        .bind(id)
        .bind(user)
        .fetch_optional(pool)
        .await?
        else {
            return Ok(None);
        };
        let board: Board = serde_json::from_str(row.try_get("board")?)?;
        let guesses: Vec<Guess> = serde_json::from_str(row.try_get("guesses")?)?;
        if !board.valid_shape() || !scoring::breakdown(&guesses).finished {
            return Ok(None);
        }
        return Ok(Some(Saved {
            board,
            guesses,
            finished_at: completed_at(row.try_get("completed_at")?)?,
            query: format!("infinite={id}"),
            section: "leaders-infinite-personal".into(),
            archive_reason: row.try_get("archive_reason")?,
            duel: None,
        }));
    }
    if let Some(room) = fields.get("room")
        && let Some(round) = fields.get("round").and_then(|v| v.parse::<i64>().ok())
    {
        return duel::saved(pool, user, room, round).await;
    }
    Ok(None)
}

pub(super) async fn page(
    state: &AppState,
    user: &session::User,
    uri: &Uri,
    fields: &HashMap<String, String>,
) -> Response {
    let Some(id) = user.id else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let saved = match load(&state.pool, id, fields).await {
        Ok(Some(saved))
            if clues_visible(&state.pool, &saved.board)
                .await
                .unwrap_or(false) =>
        {
            saved
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        _ => {
            let section = if fields.contains_key("infinite") {
                "leaders-infinite-personal"
            } else {
                "duel-race-personal"
            };
            return render(
                state,
                user,
                uri,
                "immaculate_grid/player_board.html",
                json!({"personal":true,"unavailable":true,"section":section}),
                StatusCode::NOT_FOUND,
            );
        }
    };
    let mut data = scoring::grid(&saved.board, &saved.guesses, saved.duel.is_none());
    completion(&mut data, saved.finished_at);
    data["personal"] = json!(true);
    data["own_board"] = json!(true);
    data["read_only"] = json!(true);
    data["section"] = json!(saved.section);
    data["archive_reason"] = json!(saved.archive_reason);
    data["saved_query"] = json!(saved.query);
    if let Some(mut round) = saved.duel {
        // A timed round can finish with blank squares. Its stored score already includes time penalties.
        data["duel"] = json!(true);
        data["finished"] = json!(true);
        data["score"] = round["score"].clone();
        data["opponent_name"] = round["opponent_name"].take();
        data["opponent_squares"] = round["squares"].take();
        data["saved_round"] = round;
    }
    render(
        state,
        user,
        uri,
        "immaculate_grid/player_board.html",
        data,
        StatusCode::OK,
    )
}
