use sqlx::{Any, AnyPool, AssertSqlSafe, Executor, Row};

use super::{ApiError, Board, COUNTDOWN_MS, Guess, Player, Room, Rules, Value, json, now_ms};
use crate::immaculate::{player_name, scoring};

pub(super) async fn create(
    pool: &AnyPool,
    code: &str,
    host: i64,
    rules: Rules,
) -> Result<(), ApiError> {
    let (mode, limit, points, interval) = match rules {
        Rules::Race => ("race", None, None, None),
        Rules::Points(limit) => ("points", limit, None, None),
        Rules::Penalty { points, seconds } => ("penalty", None, Some(points), Some(seconds)),
    };
    sqlx::query("INSERT INTO core_immaculategridduelseries
        (invite_code, host_id, mode, time_limit_seconds, penalty_points, penalty_interval_seconds, created_ms)
        VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(code).bind(host).bind(mode).bind(limit).bind(points).bind(interval).bind(now_ms())
        .execute(pool).await?;
    Ok(())
}

// Keep the frequent status request independent of the size of a board or guess history.
const ROOM: &str = "SELECT s.host_id, s.guest_id, s.mode, s.time_limit_seconds, s.penalty_points,
    s.penalty_interval_seconds, s.ready_id, s.round_number, g.starts_ms, g.ends_ms,
    a.moves, a.solved, a.score, a.locked_ms,
    b.moves AS other_moves, b.solved AS other_solved, b.score AS other_score, b.locked_ms AS other_locked
    FROM core_immaculategridduelseries s
    LEFT JOIN core_immaculategridduelgame g USING(invite_code,round_number)
    LEFT JOIN core_immaculategridduelplay a ON a.invite_code=s.invite_code
        AND a.round_number=s.round_number AND a.user_id=$2
    LEFT JOIN core_immaculategridduelplay b ON b.invite_code=s.invite_code
        AND b.round_number=s.round_number AND b.user_id=CASE WHEN s.host_id=$2 THEN s.guest_id ELSE s.host_id END
    WHERE s.invite_code=$1";

pub(super) async fn load<'a>(
    executor: impl Executor<'a, Database = Any>,
    code: &str,
    user: i64,
) -> Result<Option<Room>, ApiError> {
    let Some(row) = sqlx::query(ROOM)
        .bind(code)
        .bind(user)
        .fetch_optional(executor)
        .await?
    else {
        return Ok(None);
    };
    let host = row.try_get("host_id")?;
    let round = row.try_get("round_number")?;
    let me = Player {
        moves: row.try_get::<Option<i64>, _>("moves")?.unwrap_or_default(),
        solved: row.try_get::<Option<i64>, _>("solved")?.unwrap_or_default(),
        score: row.try_get::<Option<i64>, _>("score")?.unwrap_or_default(),
        locked: row.try_get("locked_ms")?,
    };
    let opponent = Player {
        moves: row
            .try_get::<Option<i64>, _>("other_moves")?
            .unwrap_or_default(),
        solved: row
            .try_get::<Option<i64>, _>("other_solved")?
            .unwrap_or_default(),
        score: row
            .try_get::<Option<i64>, _>("other_score")?
            .unwrap_or_default(),
        locked: row.try_get("other_locked")?,
    };
    Ok(Some(Room {
        code: code.into(),
        rules: Rules::from_row(&row)?,
        host,
        guest: row.try_get("guest_id")?,
        ready: row.try_get("ready_id")?,
        round,
        starts: row.try_get("starts_ms")?,
        ends: row.try_get("ends_ms")?,
        me,
        opponent,
    }))
}

pub(super) async fn join(pool: &AnyPool, code: &str, user: i64) -> Result<bool, ApiError> {
    Ok(sqlx::query(
        "UPDATE core_immaculategridduelseries SET guest_id=$1,ready_id=$1
        WHERE invite_code=$2 AND guest_id IS NULL AND host_id<>$1 AND round_number=0",
    )
    .bind(user)
    .bind(code)
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
}

pub(super) async fn ready(
    pool: &AnyPool,
    room: &Room,
    user: i64,
    cancel: bool,
) -> Result<bool, ApiError> {
    let sql = if cancel {
        "UPDATE core_immaculategridduelseries SET ready_id=NULL
         WHERE invite_code=$1 AND round_number=$2 AND ready_id=$3"
    } else {
        "UPDATE core_immaculategridduelseries SET ready_id=$3
         WHERE invite_code=$1 AND round_number=$2 AND ready_id IS NULL"
    };
    Ok(sqlx::query(sql)
        .bind(&room.code)
        .bind(room.round)
        .bind(user)
        .execute(pool)
        .await?
        .rows_affected()
        == 1)
}

pub(super) async fn start(
    pool: &AnyPool,
    room: &Room,
    other: i64,
    board: &Board,
) -> Result<bool, ApiError> {
    let encoded = serde_json::to_string(board)?;
    let archive = board.archive_entry()?;
    let mut tx = pool.begin().await?;
    // Conditional on both the round and the other player's outstanding consent.
    // A cancelled request or duplicate accept cannot launch another round.
    if sqlx::query(
        "UPDATE core_immaculategridduelseries SET ready_id=NULL,round_number=round_number+1
        WHERE invite_code=$1 AND round_number=$2 AND ready_id=$3",
    )
    .bind(&room.code)
    .bind(room.round)
    .bind(other)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 1
    {
        return Ok(false);
    }
    let round = room.round + 1;
    let start = now_ms() + COUNTDOWN_MS;
    let end = match room.rules {
        Rules::Points(Some(s)) => Some(start + s * 1000),
        _ => None,
    };
    let board_expr = if tx.backend_name() == "SQLite" {
        "$3"
    } else {
        "CAST($3 AS JSONB)"
    };
    sqlx::query(AssertSqlSafe(format!(
        "INSERT INTO core_immaculategridduelgame
        (invite_code,round_number,board,starts_ms,ends_ms,archive_clues,archive_reason)
        VALUES ($1,$2,{board_expr},$4,$5,$6,$7)"
    )))
    .bind(&room.code)
    .bind(round)
    .bind(encoded)
    .bind(start)
    .bind(end)
    .bind(archive.clues)
    .bind(archive.reason)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO core_immaculategridduelplay (invite_code,round_number,user_id)
        VALUES ($1,$2,$3),($1,$2,$4)",
    )
    .bind(&room.code)
    .bind(round)
    .bind(room.host)
    .bind(room.guest)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

pub(super) async fn play(
    pool: &AnyPool,
    code: &str,
    round: i64,
    user: i64,
) -> Result<Option<(Board, Vec<Guess>)>, ApiError> {
    let row = sqlx::query_as::<_, (String,String)>("SELECT CAST(g.board AS TEXT), CAST(p.guesses AS TEXT)
        FROM core_immaculategridduelgame g JOIN core_immaculategridduelplay p USING(invite_code,round_number)
        WHERE g.invite_code=$1 AND g.round_number=$2 AND p.user_id=$3")
        .bind(code).bind(round).bind(user).fetch_optional(pool).await?;
    let Some((board, guesses)) = row else {
        return Ok(None);
    };
    let board: Board = serde_json::from_str(&board)?;
    if !board.valid_shape() {
        return Err(ApiError::Serialization);
    }
    Ok(Some((board, serde_json::from_str(&guesses)?)))
}

pub(super) async fn opponent_guesses(
    pool: &AnyPool,
    room: &Room,
    other: i64,
) -> Result<Vec<Guess>, ApiError> {
    let data: String = sqlx::query_scalar(
        "SELECT CAST(guesses AS TEXT) FROM core_immaculategridduelplay
        WHERE invite_code=$1 AND round_number=$2 AND user_id=$3",
    )
    .bind(&room.code)
    .bind(room.round)
    .bind(other)
    .fetch_one(pool)
    .await?;
    Ok(serde_json::from_str(&data)?)
}

pub(super) async fn apply(
    pool: &AnyPool,
    room: &Room,
    user: i64,
    guesses: &[Guess],
    lock: bool,
) -> Result<bool, ApiError> {
    let score = scoring::breakdown(guesses);
    let solved = scoring::solved(guesses).len() as i64;
    let encoded = serde_json::to_string(guesses)?;
    // Serialize the final check and write for both players. In particular, only
    // the first ninth answer in a race can be accepted.
    let sqlite = pool.connect_options().database_url.scheme() == "sqlite";
    let mut tx = if sqlite {
        pool.begin_with("BEGIN IMMEDIATE").await?
    } else {
        let mut tx = pool.begin().await?;
        sqlx::query(
            "SELECT invite_code FROM core_immaculategridduelseries WHERE invite_code=$1 FOR UPDATE",
        )
        .bind(&room.code)
        .fetch_one(&mut *tx)
        .await?;
        tx
    };
    let Some(current) = load(&mut *tx, &room.code, user).await? else {
        return Ok(false);
    };
    let now = now_ms();
    if !current.participant(user)
        || current.round != room.round
        || current.phase(now) != "playing"
        || current.me.locked.is_some()
        || current.me.moves != room.me.moves
    {
        return Ok(false);
    }
    if current.rules == Rules::Race && lock {
        return Ok(false);
    }
    let locked = lock || score.finished;
    let penalty = if locked {
        room.rules.penalty(now - current.starts.unwrap())
    } else {
        0
    };
    let expr = if sqlite { "$1" } else { "CAST($1 AS JSONB)" };
    sqlx::query(AssertSqlSafe(format!(
        "UPDATE core_immaculategridduelplay
        SET guesses={expr},moves=$2,solved=$3,score=$4,locked_ms=$5
        WHERE invite_code=$6 AND round_number=$7 AND user_id=$8"
    )))
    .bind(encoded)
    .bind(guesses.len() as i64)
    .bind(solved)
    .bind(score.score - penalty)
    .bind(locked.then_some(now))
    .bind(&room.code)
    .bind(room.round)
    .bind(user)
    .execute(&mut *tx)
    .await?;
    if locked && (room.rules == Rules::Race || current.opponent.locked.is_some()) {
        sqlx::query("UPDATE core_immaculategridduelgame SET ends_ms=$1 WHERE invite_code=$2 AND round_number=$3")
            .bind(now).bind(&room.code).bind(room.round).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(true)
}

pub(super) async fn recent(pool: &AnyPool, user: i64) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query("SELECT s.invite_code, s.mode, s.time_limit_seconds, s.penalty_points,
        s.penalty_interval_seconds, s.round_number, g.ends_ms, CAST(u.id AS BIGINT) AS opponent_id,
        u.username, u.first_name, u.last_name, u.grid_incognito_key
        FROM core_immaculategridduelseries s LEFT JOIN core_immaculategridduelgame g USING(invite_code,round_number)
        LEFT JOIN core_user u ON u.id=CASE WHEN s.host_id=$1 THEN s.guest_id ELSE s.host_id END
        WHERE s.host_id=$1 OR s.guest_id=$1 ORDER BY COALESCE(g.starts_ms,s.created_ms) DESC LIMIT 10")
        .bind(user).fetch_all(pool).await?;
    let mut rooms = Vec::new();
    for row in rows {
        let code: &str = row.try_get("invite_code")?;
        let round: i64 = row.try_get("round_number")?;
        let opponent = row
            .try_get::<Option<i64>, _>("opponent_id")?
            .map(|id| player_name(&row, id))
            .transpose()?;
        let status = if opponent.is_none() {
            "Open invitation"
        } else if round == 0 {
            "Waiting to start"
        } else if row
            .try_get::<Option<i64>, _>("ends_ms")?
            .is_some_and(|end| end <= now_ms())
        {
            "Finished"
        } else {
            "In progress"
        };
        rooms.push(json!({"code":code, "label":Rules::from_row(&row)?.label(), "round":round, "opponent":opponent,"status":status}));
    }
    Ok(rooms)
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

pub(super) async fn history(
    pool: &AnyPool,
    room: &Room,
    user: i64,
    now: i64,
) -> Result<Value, ApiError> {
    let rows = sqlx::query(
        "SELECT g.round_number, a.score, b.score, a.solved, b.solved, g.archive_reason
        FROM core_immaculategridduelgame g
        JOIN core_immaculategridduelplay a USING(invite_code,round_number)
        JOIN core_immaculategridduelplay b USING(invite_code,round_number)
        WHERE g.invite_code=$1 AND a.user_id=$2 AND b.user_id<>$2 AND g.ends_ms<=$3
        ORDER BY g.round_number DESC",
    )
    .bind(&room.code)
    .bind(user)
    .bind(now)
    .fetch_all(pool)
    .await?;
    let mut wins = 0;
    let mut losses = 0;
    let mut results = Vec::new();
    for row in rows {
        let round: i64 = row.try_get("round_number")?;
        let (mine, theirs): (i64, i64) = if room.rules == Rules::Race {
            (row.try_get(3)?, row.try_get(4)?)
        } else {
            (row.try_get(1)?, row.try_get(2)?)
        };
        let outcome = match mine.cmp(&theirs) {
            std::cmp::Ordering::Greater => {
                wins += 1;
                "You won"
            }
            std::cmp::Ordering::Less => {
                losses += 1;
                "You lost"
            }
            std::cmp::Ordering::Equal => "Draw",
        };
        let reason: Option<&str> = row.try_get("archive_reason")?;
        results.push(json!({"round":round,"mine":mine,"theirs":theirs,"outcome":outcome,"archive_reason":reason}));
    }
    Ok(json!({"wins":wins,"losses":losses,"draws":results.len()-wins-losses,"results":results}))
}
