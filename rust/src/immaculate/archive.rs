//! A failed saved-board rule is permanent. Otherwise keep only the six keys
//! needed to recheck today's data, so ranking never has to load full games.
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use chrono::NaiveDate;
use serde::Deserialize;
use sqlx::{AnyConnection, Row};
use tokio::sync::Mutex;
use tokio_stream::StreamExt;

use super::{Board, catalog, generate, scoring::Clue};
use crate::{ApiError, AppState, standings};

pub(super) struct Entry {
    pub(super) reason: Option<&'static str>,
    pub(super) clues: Option<String>,
}

fn classify(
    rows: &[Clue],
    columns: &[Clue],
    answers: &[HashMap<String, i64>],
    memberships: &HashMap<String, HashSet<String>>,
) -> Result<Entry, serde_json::Error> {
    let reason = generate::archive_reason(rows, columns, answers, memberships);
    let clues = if reason.is_none() {
        let keys: Vec<_> = rows.iter().chain(columns).map(|clue| &clue.key).collect();
        Some(serde_json::to_string(&keys)?)
    } else {
        None
    };
    Ok(Entry { reason, clues })
}

impl Board {
    pub(super) fn archive_entry(&self) -> Result<Entry, serde_json::Error> {
        classify(
            &self.rows,
            &self.columns,
            &self.answers,
            &self.clue_memberships,
        )
    }
}

// Ignore score explanations and alias maps, which have changed formats over
// time. Early boards didn't always record whole-clue memberships.
#[derive(Deserialize)]
struct Snapshot {
    rows: Vec<Clue>,
    columns: Vec<Clue>,
    answers: Vec<HashMap<String, i64>>,
    #[serde(default)]
    clue_memberships: HashMap<String, HashSet<String>>,
}

fn saved(snapshot: Result<Snapshot, serde_json::Error>) -> Result<Entry, sqlx::Error> {
    let Ok(board) = snapshot else {
        return Ok(Entry {
            reason: Some("Incomplete board"),
            clues: None,
        });
    };
    classify(
        &board.rows,
        &board.columns,
        &board.answers,
        &board.clue_memberships,
    )
    .map_err(|e| sqlx::Error::Encode(Box::new(e)))
}

/// Re-run from a migration when the saved-board rules change. Skip replaced
/// Daily boards, which are excluded from both scoreboards.
pub(crate) async fn backfill(conn: &mut AnyConnection) -> Result<(), sqlx::Error> {
    let mut changes = Vec::new();
    let mut rows = sqlx::query(
        "SELECT CAST(id AS BIGINT) AS id, CAST(rows AS TEXT) AS rows, CAST(columns AS TEXT) AS columns,
            CAST(answers AS TEXT) AS answers, CAST(clue_memberships AS TEXT) AS members
         FROM core_immaculategridboard WHERE replaced_at IS NULL"
    ).fetch(&mut *conn);
    while let Some(row) = rows.next().await {
        let row = row?;
        let cols = (
            row.try_get("rows")?,
            row.try_get("columns")?,
            row.try_get("answers")?,
            row.try_get("members")?,
        );
        let snapshot = || {
            Ok(Snapshot {
                rows: serde_json::from_str(cols.0)?,
                columns: serde_json::from_str(cols.1)?,
                answers: serde_json::from_str(cols.2)?,
                clue_memberships: serde_json::from_str(cols.3)?,
            })
        };
        changes.push((row.try_get::<i64, _>("id")?, saved(snapshot())?));
    }
    drop(rows);
    for (id, entry) in changes {
        sqlx::query(
            "UPDATE core_immaculategridboard SET archive_reason=$1, archive_clues=$2 WHERE id=$3",
        )
        .bind(entry.reason)
        .bind(entry.clues)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    }

    let mut changes = Vec::new();
    let mut rows = sqlx::query(
        "SELECT CAST(id AS BIGINT) AS id, CAST(NULL AS TEXT) AS room, CAST(board AS TEXT) AS board
         FROM core_immaculategridinfiniteplay
         UNION ALL
         SELECT round_number, invite_code, CAST(board AS TEXT) FROM core_immaculategridduelgame",
    )
    .fetch(&mut *conn);
    while let Some(row) = rows.next().await {
        let row = row?;
        changes.push((
            row.try_get::<i64, _>("id")?,
            row.try_get::<Option<String>, _>("room")?,
            saved(serde_json::from_str(row.try_get("board")?))?,
        ));
    }
    drop(rows);
    for (id, room, entry) in changes {
        if let Some(room) = room {
            sqlx::query(
                "UPDATE core_immaculategridduelgame SET archive_reason=$1, archive_clues=$2
                     WHERE round_number=$3 AND invite_code=$4",
            )
            .bind(entry.reason)
            .bind(entry.clues)
            .bind(id)
            .bind(room)
            .execute(&mut *conn)
            .await?;
        } else {
            sqlx::query("UPDATE core_immaculategridinfiniteplay SET archive_reason=$1, archive_clues=$2 WHERE id=$3")
                .bind(entry.reason).bind(entry.clues).bind(id).execute(&mut *conn).await?;
        }
    }
    Ok(())
}

struct Checked {
    day: NaiveDate,
    results: Option<uuid::Uuid>,
    last_play: i64,
    since: Instant,
}

#[derive(Default)]
pub(crate) struct Index(Mutex<Option<Checked>>);

impl Index {
    pub(crate) async fn invalidate(&self) {
        *self.0.lock().await = None;
    }
}

/// Coalesce concurrent reads. Use the same results generation as the next
/// practice board, and expire even without a shared cache or after a raw import.
pub(super) async fn refresh(state: &AppState, day: NaiveDate) -> Result<(), ApiError> {
    // Daily and 1v1 boards are saved when dealt. Infinite is saved on
    // completion, potentially days or rule changes after its original draw.
    let (results, last_play) = tokio::join!(
        standings::generation(state),
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(COALESCE(MAX(id), 0) AS BIGINT) FROM core_immaculategridinfiniteplay"
        )
        .fetch_one(&state.pool)
    );
    let last_play = last_play?;
    let mut checked = state.grid_archive.0.lock().await;
    if let Some(previous) = checked.as_ref()
        && previous.day == day
        && previous.results == results
        && previous.last_play == last_play
        && previous.since.elapsed() < state.cache_lifetime
    {
        return Ok(());
    }
    let since = Instant::now();
    let rows = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT archive_clues, archive_reason FROM core_immaculategridboard
           WHERE replaced_at IS NULL AND archive_clues IS NOT NULL
         UNION SELECT archive_clues, archive_reason FROM core_immaculategridinfiniteplay WHERE archive_clues IS NOT NULL
         UNION SELECT archive_clues, archive_reason FROM core_immaculategridduelgame WHERE archive_clues IS NOT NULL"
    ).fetch_all(&state.pool).await?;
    if !rows.is_empty() {
        let layouts = rows
            .iter()
            .map(|(layout, _)| serde_json::from_str(layout))
            .collect::<Result<Vec<_>, _>>()?;
        let mut conn = state.pool.acquire().await?;
        let catalog = catalog::load(&mut conn, day, &[]).await?;
        drop(conn);
        let reasons =
            tokio::task::spawn_blocking(move || generate::current_reasons(&catalog, &layouts))
                .await
                .map_err(|_| ApiError::Serialization)?;
        let changes: Vec<_> = rows
            .into_iter()
            .zip(reasons)
            .filter(|((_, old), new)| old.as_deref() != *new)
            .collect();
        if !changes.is_empty() {
            let mut tx = state.pool.begin().await?;
            for ((layout, _), reason) in changes {
                for sql in [
                    "UPDATE core_immaculategridboard SET archive_reason=$1 WHERE archive_clues=$2 AND replaced_at IS NULL",
                    "UPDATE core_immaculategridinfiniteplay SET archive_reason=$1 WHERE archive_clues=$2",
                    "UPDATE core_immaculategridduelgame SET archive_reason=$1 WHERE archive_clues=$2",
                ] {
                    sqlx::query(sql)
                        .bind(reason)
                        .bind(&layout)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            tx.commit().await?;
        }
    }
    *checked = Some(Checked {
        day,
        results,
        last_play,
        since,
    });
    Ok(())
}
