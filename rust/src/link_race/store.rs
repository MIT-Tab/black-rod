use chrono::NaiveDate;
use serde_json::{Value, json};
use sqlx::{Any, AnyConnection, AnyPool, Executor, Row};
use uuid::Uuid;

use super::{
    Fields, Graph,
    game::{Game, Room},
    graph::Course,
    now_ms, scores,
};
use crate::{ApiError, immaculate::player_name};

async fn insert(
    db: &mut AnyConnection,
    host: i64,
    game: &Game,
    day: Option<&str>,
) -> Result<String, ApiError> {
    let code = Uuid::new_v4().simple().to_string();
    let sql = if db.backend_name() == "SQLite" {
        "INSERT INTO core_linkrace (code, host_id, updated_ms, game, daily_day) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (host_id,daily_day) DO NOTHING"
    } else {
        "INSERT INTO core_linkrace (code, host_id, updated_ms, game, daily_day) VALUES ($1,$2,$3,CAST($4 AS JSONB),$5)
         ON CONFLICT (host_id,daily_day) DO NOTHING"
    };
    let saved = sqlx::query(sql)
        .bind(&code)
        .bind(host)
        .bind(now_ms())
        .bind(serde_json::to_string(game)?)
        .bind(day)
        .execute(&mut *db)
        .await?;
    if saved.rows_affected() == 0 {
        return Ok(sqlx::query_scalar(
            "SELECT code FROM core_linkrace WHERE host_id=$1 AND daily_day=$2",
        )
        .bind(host)
        .bind(day)
        .fetch_one(&mut *db)
        .await?);
    }
    Ok(code)
}

pub(super) async fn create(pool: &AnyPool, host: i64, game: &Game) -> Result<String, ApiError> {
    insert(&mut *pool.acquire().await?, host, game, None).await
}

pub(super) async fn daily_play(
    pool: &AnyPool,
    user: i64,
    day: &str,
) -> Result<Option<(String, Game)>, ApiError> {
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT code, CAST(game AS TEXT) FROM core_linkrace WHERE host_id=$1 AND daily_day=$2",
    )
    .bind(user)
    .bind(day)
    .fetch_optional(pool)
    .await?;
    row.map(|(code, game)| Ok((code, serde_json::from_str(&game)?)))
        .transpose()
}

pub(super) async fn daily_course(pool: &AnyPool, day: &str) -> Result<Option<Course>, ApiError> {
    let row = sqlx::query_as::<_, (i64, i64)>(
        "SELECT start_id,goal_id FROM core_linkracedaily WHERE day=$1",
    )
    .bind(day)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(start, goal)| Course { start, goal }))
}

// Pin the first assigned course for everyone and the first run for each
// player. A second start, including a simultaneous tab, resumes the same clock.
pub(super) async fn start_daily(
    pool: &AnyPool,
    host: i64,
    graph: &Graph,
    day: NaiveDate,
) -> Result<Option<String>, ApiError> {
    let key = day.to_string();
    if let Some((code, _)) = daily_play(pool, host, &key).await? {
        return Ok(Some(code));
    }
    let mut course = daily_course(pool, &key).await?;
    if course.is_none()
        && let Some(candidate) = graph.course(("ranked", day))
    {
        sqlx::query(
            "INSERT INTO core_linkracedaily(day,start_id,goal_id)
             VALUES($1,$2,$3) ON CONFLICT(day) DO NOTHING",
        )
        .bind(&key)
        .bind(candidate.start)
        .bind(candidate.goal)
        .execute(pool)
        .await?;
        course = daily_course(pool, &key).await?;
    }
    let Some(course) = course.filter(|&c| graph.shortest(c).is_some()) else {
        return Ok(None);
    };
    let mut game = Game {
        solo: true,
        ranked: true,
        ..Game::default()
    };
    game.start(course, now_ms());
    Ok(Some(
        insert(&mut *pool.acquire().await?, host, &game, Some(&key)).await?,
    ))
}

pub(super) async fn load<'a>(
    db: impl Executor<'a, Database = Any>,
    code: &str,
) -> Result<Room, ApiError> {
    let (host, guest, game, daily_day) = sqlx::query_as::<
        _,
        (i64, Option<i64>, String, Option<String>),
    >(
        "SELECT host_id, guest_id, CAST(game AS TEXT), daily_day FROM core_linkrace WHERE code=$1",
    )
    .bind(code)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound("Race not found."))?;
    Ok(Room {
        host,
        guest,
        daily_day,
        game: serde_json::from_str(&game)?,
    })
}

pub(super) async fn play(
    pool: &AnyPool,
    code: &str,
    user: i64,
    fields: &Fields,
    graph: &Graph,
) -> Result<Option<&'static str>, ApiError> {
    // Read and validate inside the same lock that saves the move. Two tabs
    // cannot take the guest seat or reach the finish at the same time.
    let sqlite = pool.connect_options().database_url.scheme() == "sqlite";
    let mut tx = if sqlite {
        pool.begin_with("BEGIN IMMEDIATE").await?
    } else {
        let mut tx = pool.begin().await?;
        sqlx::query("SELECT code FROM core_linkrace WHERE code=$1 FOR UPDATE")
            .bind(code)
            .fetch_optional(&mut *tx)
            .await?;
        tx
    };
    let mut room = load(&mut *tx, code).await?;
    if room.seat(user).is_none() && !room.can_join() {
        return Err(ApiError::NotFound("This race is private."));
    }
    let now = now_ms();
    let was_playing = room.game.phase(now) == "playing";
    if let Err(message) = room.apply(user, fields, graph, now) {
        return Ok(Some(message));
    }
    let sql = if sqlite {
        "UPDATE core_linkrace SET guest_id=$1,updated_ms=$2,game=$3 WHERE code=$4"
    } else {
        "UPDATE core_linkrace SET guest_id=$1,updated_ms=$2,game=CAST($3 AS JSONB) WHERE code=$4"
    };
    sqlx::query(sql)
        .bind(room.guest)
        .bind(now)
        .bind(serde_json::to_string(&room.game)?)
        .bind(code)
        .execute(&mut *tx)
        .await?;
    if was_playing && room.game.ranked && room.game.phase(now) == "finished" {
        scores::save(&mut tx, code, &room).await?;
    }
    tx.commit().await?;
    Ok(None)
}

pub(super) async fn name(pool: &AnyPool, id: i64) -> Result<String, ApiError> {
    let row = sqlx::query(
        "SELECT username,first_name,last_name,grid_incognito_key FROM core_user WHERE id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    Ok(player_name(&row, id)?)
}

pub(super) async fn recent(
    pool: &AnyPool,
    user: i64,
    graph: &Graph,
) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT r.code, r.host_id, CAST(r.game AS TEXT), CAST(u.id AS BIGINT),
                u.username,u.first_name,u.last_name,u.grid_incognito_key,r.daily_day
         FROM core_linkrace r LEFT JOIN core_user u ON u.id=CASE WHEN r.host_id=$1 THEN r.guest_id ELSE r.host_id END
         WHERE r.host_id=$1 OR r.guest_id=$1 ORDER BY r.updated_ms DESC LIMIT 8"
    ).bind(user).fetch_all(pool).await?;
    let mut recent = vec![];
    for row in rows {
        let game: Game = serde_json::from_str(row.try_get(2)?)?;
        let seat = usize::from(row.try_get::<i64, _>(1)? != user);
        let opponent = row
            .try_get::<Option<i64>, _>(3)?
            .map(|id| player_name(&row, id))
            .transpose()?;
        let mut item = json!({
            "code":row.try_get::<&str,_>(0)?,
            "solo":game.solo,
            "opponent":opponent,
            "mode":game.mode.label(),
            "daily":row.try_get::<Option<&str>,_>("daily_day")?,
            "ranked":game.ranked,
        });
        if let Some(run) = &game.run
            && game.phase(now_ms()) != "countdown"
        {
            item["start"] = graph.summary(super::Page::Debater(run.course.start));
            item["goal"] = graph.summary(super::Page::Debater(run.course.goal));
            if let Some(finish) = &run.finish {
                let outcome = match (game.solo, finish.conceded, finish.winner == seat) {
                    (true, true, _) => "Gave up",
                    (true, false, _) => "Finished",
                    (false, _, true) => "Won",
                    (false, _, false) => "Lost",
                };
                let n = game.clicks(seat);
                let unit = if game.ranked { "link" } else { "click" };
                let count = format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
                let elapsed = run.elapsed(seat).map(scores::duration);
                item["result"] = json!(match (game.mode, elapsed) {
                    (super::Mode::Time, Some(time)) if game.ranked =>
                        format!("{outcome} · {time} · {count}"),
                    (super::Mode::Links, Some(time)) => format!("{outcome} · {count} · {time}"),
                    _ => format!("{outcome} · {count}"),
                });
            } else if game.arrived(seat) {
                item["result"] = json!("Waiting for opponent");
            }
        }
        recent.push(item);
    }
    Ok(recent)
}
