//! Only server-assigned, completed races produce scores. A private challenge
//! can use any pair, so it must never enter these rankings.
use chrono::{DateTime, NaiveDate};
use serde_json::{Value, json};
use sqlx::{AnyConnection, AnyPool, Row};

use super::{
    LOBBY,
    game::{Game, Mode, Room},
};
use crate::{
    ApiError,
    immaculate::{game_day_at, player_name, week_start},
};

pub(super) fn duration(ms: i64) -> String {
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1_000 % 60, ms % 1_000)
}

pub(super) async fn save(db: &mut AnyConnection, code: &str, room: &Room) -> Result<(), ApiError> {
    let game = &room.game;
    let run = game.run.as_ref().ok_or(ApiError::Serialization)?;
    let end = run.finish.as_ref().ok_or(ApiError::Serialization)?;
    if end.conceded {
        return Ok(());
    }
    let player = if end.winner == 0 {
        room.host
    } else {
        room.guest.ok_or(ApiError::Serialization)?
    };
    let elapsed = run.elapsed(end.winner).ok_or(ApiError::Serialization)?;
    let date =
        game_day_at(DateTime::from_timestamp_millis(end.at_ms).ok_or(ApiError::InvalidStoredDate)?);
    let day = room.daily_day.clone().unwrap_or_else(|| date.to_string());
    let mode = if room.daily_day.is_some() {
        "both"
    } else {
        game.mode.key()
    };
    // A rematch reuses the same invitation. Keep the winning round available
    // to its two players without exposing room codes on anybody else's board.
    let duel = (!game.solo)
        .then(|| serde_json::to_string(game))
        .transpose()?;
    sqlx::query(
        "INSERT INTO core_linkraceresult
            (code,round_number,player_id,category,mode,day,elapsed_ms,links,duel)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(code)
    .bind(game.round as i64)
    .bind(player)
    .bind(room.category())
    .bind(mode)
    .bind(day)
    .bind(elapsed)
    .bind(game.clicks(end.winner) as i64)
    .bind(duel)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn archived(pool: &AnyPool, code: &str, round: i64) -> Result<Game, ApiError> {
    let raw: String = sqlx::query_scalar(
        "SELECT duel FROM core_linkraceresult
         WHERE code=$1 AND round_number=$2 AND duel IS NOT NULL",
    )
    .bind(code)
    .bind(round)
    .fetch_optional(pool)
    .await?
    .ok_or(ApiError::NotFound("Round not found."))?;
    Ok(serde_json::from_str(&raw)?)
}

// Rank finishes, including repeated runs by the same player. Keep the viewer's
// best on the first page even when it falls below the displayed scores.
const RANKINGS: &str = "
WITH scores AS (
    SELECT code, round_number, player_id, day, elapsed_ms, links,
        CASE WHEN $1='time' THEN elapsed_ms ELSE links END AS primary_score,
        CASE WHEN $1='time' THEN 0 ELSE elapsed_ms END AS secondary_score
    FROM core_linkraceresult
    WHERE category=$2 AND mode IN ('both',$1) AND day BETWEEN $3 AND $4
        AND ($5=0 OR player_id=$6)
), ranked AS (
    SELECT *, RANK() OVER (ORDER BY primary_score,secondary_score) AS place,
        ROW_NUMBER() OVER (ORDER BY primary_score,secondary_score,player_id,day,code,round_number) AS slot,
        COUNT(*) OVER () AS total
    FROM scores
), paged AS (
    SELECT *, MIN(CASE WHEN player_id=$6 THEN slot END) OVER () AS own_best,
        CASE WHEN $7 < total THEN $7 ELSE 0 END AS skipped
    FROM ranked
)
SELECT r.player_id,r.code,r.round_number,r.day,r.elapsed_ms,r.links,r.place,r.total,r.skipped,r.slot,
    u.username,u.first_name,u.last_name,u.grid_incognito_key
FROM paged r JOIN core_user u ON u.id=r.player_id
WHERE (r.slot > r.skipped AND r.slot <= r.skipped + $8)
   OR ($5=0 AND r.skipped=0 AND r.slot=r.own_best)
ORDER BY r.slot";

pub(super) async fn board(
    pool: &AnyPool,
    viewer: i64,
    category: &str,
    mode: Mode,
    period: &str,
    day: NaiveDate,
    slots: std::ops::Range<i64>,
) -> Result<Value, ApiError> {
    let first = match period {
        "today" => day.to_string(),
        "week" => week_start(day).to_string(),
        _ => "".to_owned(),
    };
    let personal = period == "mine";
    let limit = slots.end - slots.start;
    let rows = sqlx::query(RANKINGS)
        .bind(mode.key())
        .bind(category)
        .bind(first)
        .bind(day.to_string())
        .bind(i64::from(personal))
        .bind(viewer)
        .bind(slots.start)
        .bind(limit)
        .fetch_all(pool)
        .await?;
    let mut entries = Vec::new();
    let mut total = 0_i64;
    let mut skipped = 0_i64;
    let mut own = Value::Null;
    for row in rows {
        let player: i64 = row.try_get("player_id")?;
        let date: NaiveDate = row
            .try_get::<&str, _>("day")?
            .parse()
            .map_err(|_| ApiError::InvalidStoredDate)?;
        total = row.try_get("total")?;
        skipped = row.try_get("skipped")?;
        let mut entry = json!({
            "rank":row.try_get::<i64,_>("place")?, "name":player_name(&row,player)?,
            "day":date.format("%b %-d, %Y").to_string(),
            "elapsed":duration(row.try_get("elapsed_ms")?), "links":row.try_get::<i64,_>("links")?,
            "me":player==viewer, "pinned":row.try_get::<i64,_>("slot")? > skipped + limit
        });
        if player == viewer {
            let code: &str = row.try_get("code")?;
            let round: i64 = row.try_get("round_number")?;
            entry["url"] = json!(if category == "1v1" {
                format!("{LOBBY}{code}/?round={round}")
            } else {
                format!("{LOBBY}{code}/")
            });
            if own.is_null() {
                own = entry.clone();
            }
        }
        entries.push(entry);
    }
    let page = skipped / limit + 1;
    Ok(json!({
        "entries":entries,"total":total,"own":own,"personal":personal,"label":mode.label(),"mode":mode,
        "first":skipped+1, "last":(skipped+limit).min(total),
        "previous":(skipped>0).then_some(page-1), "next":(skipped+limit<total).then_some(page+1)
    }))
}

pub(super) async fn streak(
    pool: &AnyPool,
    player: i64,
    today: NaiveDate,
) -> Result<usize, ApiError> {
    let dates = sqlx::query_scalar::<_, String>(
        "SELECT day FROM core_linkraceresult
         WHERE player_id=$1 AND category='daily' ORDER BY day DESC",
    )
    .bind(player)
    .fetch_all(pool)
    .await?;
    let mut expected = Some(today);
    let mut days = 0;
    for value in dates {
        let date: NaiveDate = value.parse().map_err(|_| ApiError::InvalidStoredDate)?;
        if days == 0 && Some(date) == today.pred_opt() {
            expected = Some(date);
        }
        if Some(date) != expected {
            break;
        }
        days += 1;
        expected = date.pred_opt();
    }
    Ok(days)
}
