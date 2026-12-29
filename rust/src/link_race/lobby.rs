use chrono::NaiveDate;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    DUEL, Fields, INFINITE, LOBBY, Mode,
    Page::Debater,
    graph::{self, Course},
    scores, selected, store,
};
use crate::{ApiError, AppState, immaculate::game_day};

// A practice link can reveal its shortest path on demand. Don't let a player
// open today's assigned endpoints in either direction before finishing.
pub(super) async fn protected_daily(
    state: &AppState,
    id: i64,
    course: Course,
) -> Result<bool, ApiError> {
    let day = game_day().to_string();
    let Some(daily) = store::daily_course(&state.pool, &day).await? else {
        return Ok(false);
    };
    if daily != course && !(course.start == daily.goal && course.goal == daily.start) {
        return Ok(false);
    }
    Ok(store::daily_play(&state.pool, id, &day)
        .await?
        .is_none_or(|(_, game)| game.phase(super::now_ms()) != "finished"))
}

pub(super) async fn lobby_data(
    state: &AppState,
    id: i64,
    path: &str,
    query: &Fields,
) -> Result<Value, ApiError> {
    let graph = graph::cached(state).await?;
    let day = game_day();
    let key = day.to_string();
    let shared = query.contains_key("from") || query.contains_key("to");
    let preview = shared || query.contains_key("shuffle");
    let category = match path {
        DUEL => "1v1",
        INFINITE => "infinite",
        _ if preview => "infinite",
        _ => "daily",
    };
    let mode = Mode::parse(query).unwrap_or_default();
    let mut data = json!({"category":category,"section":category,"mode":mode,
        "recent":store::recent(&state.pool,id,&graph).await?});
    if category == "daily" {
        data["day"] = json!(day);
        data["date"] = json!(day.format("%A, %B %-d").to_string());
        data["streak"] = json!(scores::streak(&state.pool, id, day).await?);
        data["board"] =
            scores::board(&state.pool, id, category, Mode::Time, "today", day, 0..5).await?;
        if let Some((code, game)) = store::daily_play(&state.pool, id, &key).await? {
            let run = game.run.as_ref().ok_or(ApiError::Serialization)?;
            data["attempt"] = json!({"url":format!("{LOBBY}{code}/"),"links":game.clicks(0),
                "done":run.finish.is_some(),"elapsed":run.elapsed(0).map(scores::duration),
                "start":graph.summary(Debater(run.course.start)),"goal":graph.summary(Debater(run.course.goal))});
        } else {
            data["available"] = json!(match store::daily_course(&state.pool, &key).await? {
                Some(course) => graph.shortest(course).is_some(),
                None => graph.course(("ranked", day)).is_some(),
            });
        }
    } else if category == "infinite" && preview {
        data["preview"] = json!(true);
        let course = if shared {
            selected(&graph, query)
        } else {
            graph.course(Uuid::new_v4())
        };
        if let Some(course) = course {
            if protected_daily(state, id, course).await? {
                data["protected"] = json!(true);
            } else {
                data["label"] = json!(if shared {
                    "Shared race"
                } else {
                    "Practice race"
                });
                data["course"] = json!(course);
                data["start"] = graph.summary(Debater(course.start));
                data["goal"] = graph.summary(Debater(course.goal));
            }
        }
    } else {
        data["available"] = json!(graph.course(day).is_some());
    }
    Ok(data)
}

pub(super) async fn leaderboard(
    state: &AppState,
    viewer: i64,
    query: &Fields,
) -> Result<Value, ApiError> {
    let today = game_day();
    let (category, play) = match query.get("category").map(String::as_str) {
        Some("infinite") => ("infinite", INFINITE),
        Some("1v1") => ("1v1", DUEL),
        _ => ("daily", LOBBY),
    };
    let period = match query.get("period").map(String::as_str) {
        Some(p @ ("week" | "mine" | "all" | "today")) => p,
        _ if category == "daily" => "today",
        _ => "all",
    };
    let day = if period == "today" {
        query
            .get("day")
            .and_then(|d| d.parse::<NaiveDate>().ok())
            .filter(|d| *d <= today)
            .unwrap_or(today)
    } else {
        today
    };
    let mode = Mode::parse(query).unwrap_or_default();
    let page = query
        .get("page")
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(1);
    let start = i64::from(page.saturating_sub(1)) * 10;
    let board = scores::board(
        &state.pool,
        viewer,
        category,
        mode,
        period,
        day,
        start..start + 10,
    )
    .await?;
    let incognito = sqlx::query_scalar::<_, Option<String>>(
        "SELECT grid_incognito_key FROM core_user WHERE id=$1",
    )
    .bind(viewer)
    .fetch_one(&state.pool)
    .await?
    .is_some();
    Ok(
        json!({"section":"leaders","category":category,"play_url":play,"board":board,"mode":mode,
        "period":period,"day":day,"today":today,"date":day.format("%b %-d, %Y").to_string(),
        "incognito":incognito}),
    )
}
