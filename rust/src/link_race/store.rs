use serde_json::{Value, json};
use sqlx::{Any, AnyPool, Executor, Row};
use uuid::Uuid;

use super::{
    Fields, Graph,
    game::{Game, Room},
    now_ms,
};
use crate::{ApiError, immaculate::player_name};

pub(super) async fn create(pool: &AnyPool, host: i64, game: &Game) -> Result<String, ApiError> {
    let code = Uuid::new_v4().simple().to_string();
    let sql = if pool.connect_options().database_url.scheme() == "sqlite" {
        "INSERT INTO core_linkrace (code, host_id, updated_ms, game) VALUES ($1,$2,$3,$4)"
    } else {
        "INSERT INTO core_linkrace (code, host_id, updated_ms, game) VALUES ($1,$2,$3,CAST($4 AS JSONB))"
    };
    sqlx::query(sql)
        .bind(&code)
        .bind(host)
        .bind(now_ms())
        .bind(serde_json::to_string(game)?)
        .execute(pool)
        .await?;
    Ok(code)
}

pub(super) async fn load<'a>(
    db: impl Executor<'a, Database = Any>,
    code: &str,
) -> Result<Room, ApiError> {
    let (host, guest, game) = sqlx::query_as::<_, (i64, Option<i64>, String)>(
        "SELECT host_id, guest_id, CAST(game AS TEXT) FROM core_linkrace WHERE code=$1",
    )
    .bind(code)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound("Race not found."))?;
    Ok(Room {
        host,
        guest,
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
                u.username,u.first_name,u.last_name,u.grid_incognito_key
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
        let mut item = json!({"code":row.try_get::<&str,_>(0)?, "solo":game.solo,
            "opponent":opponent, "clicks":game.clicks(seat)});
        if let Some(run) = &game.run {
            if game.phase(now_ms()) != "countdown" {
                item["start"] = graph.summary(super::Page::Debater(run.course.start));
                item["goal"] = graph.summary(super::Page::Debater(run.course.goal));
            }
            if let Some(finish) = &run.finish {
                item["outcome"] = json!(if game.solo {
                    if finish.conceded {
                        "Gave up"
                    } else {
                        "Finished"
                    }
                } else if finish.winner == seat {
                    "Won"
                } else {
                    "Lost"
                });
            }
        }
        recent.push(item);
    }
    Ok(recent)
}
