//! Race through APDA Results using only connections on the current page.
mod game;
mod graph;
mod store;

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use game::{Game, Room, UNAVAILABLE};
pub(crate) use graph::Graph;
use graph::{Course, Page, Page::Debater};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    ApiError, AppState, flash,
    immaculate::{game_day, redirect_with_message, render, uncached},
    login, session,
};

pub(crate) const LOBBY: &str = "/games/link-race/";
type Fields = HashMap<String, String>;

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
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
    match error {
        ApiError::NotFound(message) => uncached((StatusCode::NOT_FOUND, message).into_response()),
        _ => {
            eprintln!("Link Race failed: {error:?}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn selected(graph: &Graph, fields: &Fields) -> Option<Course> {
    let course = Course {
        start: fields.get("from")?.parse().ok()?,
        goal: fields.get("to")?.parse().ok()?,
    };
    graph.shortest(course).map(|_| course)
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
    let url = |code: &str| format!("{LOBBY}{code}/");
    let redirect =
        |path: &str, message| redirect_with_message(path, message, headers, secret, secure);
    if parts.method == Method::POST {
        let fields = match login::parse_form(headers, body, 8192).await {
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
        let graph = graph::cached(state).await?;
        if let Some(code) = code {
            let message = store::play(&state.pool, code, id, &fields, &graph).await?;
            // JS replaces the board directly from the POST response. Keep
            // redirect-after-POST for ordinary forms and stale move notices.
            if message.is_some() || !fields.contains_key("inline") {
                return Ok(redirect(&url(code), message));
            }
        } else {
            let mut game = Game::default();
            match fields.get("action").map(String::as_str) {
                Some("invite") => {
                    if graph.course(game_day()).is_none() {
                        return Ok(redirect(LOBBY, Some(UNAVAILABLE)));
                    }
                }
                Some(action @ ("solo" | "random")) => {
                    let course = if action == "random" {
                        graph.course(Uuid::new_v4())
                    } else {
                        selected(&graph, &fields)
                    };
                    let Some(course) = course else {
                        return Ok(redirect(LOBBY, Some(UNAVAILABLE)));
                    };
                    game.solo = true;
                    game.start(course, now_ms());
                }
                _ => return Ok(StatusCode::BAD_REQUEST.into_response()),
            }
            let code = store::create(&state.pool, id, &game).await?;
            return Ok(redirect(&url(&code), None));
        }
    }

    let (template, mut data) = if let Some(code) = code {
        let room = store::load(&state.pool, code).await?;
        let seat = room.seat(id);
        let poll = parts.method == Method::GET && parts.uri.query() == Some("state=1");
        if seat.is_none() && (!room.can_join() || poll) {
            return Err(ApiError::NotFound("This race is private."));
        }
        if poll {
            return Ok(uncached(
                Json(room.snapshot(seat.unwrap(), now_ms())).into_response(),
            ));
        }
        let mut data = room_data(state, &room, seat, &origin).await?;
        data["url"] = json!(url(code));
        data["invite"] = json!(format!("{origin}{}", url(code)));
        ("link_race/room.html", data)
    } else {
        let graph = graph::cached(state).await?;
        let query = login::form_values(parts.uri.query().unwrap_or_default().as_bytes());
        let day = game_day();
        let shared = query.contains_key("from") || query.contains_key("to");
        let daily = !shared && !query.contains_key("shuffle");
        let (label, course) = if shared {
            ("Shared race".to_string(), selected(&graph, &query))
        } else if query.contains_key("shuffle") {
            ("Random race".to_string(), graph.course(Uuid::new_v4()))
        } else {
            (
                format!("Today’s race · {}", day.format("%b %-d")),
                graph.course(day),
            )
        };
        let mut data = json!({"label":label, "daily":daily, "recent":store::recent(&state.pool, id, &graph).await?});
        if let Some(course) = course {
            data["course"] = json!(course);
            data["start"] = graph.summary(Debater(course.start));
            data["goal"] = graph.summary(Debater(course.goal));
        }
        ("link_race/lobby.html", data)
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

async fn room_data(
    state: &AppState,
    room: &Room,
    seat: Option<usize>,
    origin: &str,
) -> Result<Value, ApiError> {
    let game = &room.game;
    let other = if seat == Some(0) {
        room.guest
    } else {
        Some(room.host)
    };
    let opponent = match other {
        Some(id) => Some(store::name(&state.pool, id).await?),
        None => None,
    };
    let mut data = json!({"opponent":opponent, "member":seat.is_some(), "solo":game.solo});
    let Some(me) = seat else { return Ok(data) };
    let now = now_ms();
    data["live"] = room.snapshot(me, now);
    let Some(run) = &game.run else {
        return Ok(data);
    };
    if game.phase(now) == "countdown" {
        return Ok(data);
    }
    let graph = graph::cached(state).await?;
    let course = run.course;
    let current = *run.paths[me].last().ok_or(ApiError::Serialization)?;
    let path = |pages: &[Page]| pages.iter().map(|&p| graph.summary(p)).collect::<Vec<_>>();
    data["goal"] = graph.summary(Debater(course.goal));
    data["start"] = graph.summary(Debater(course.start));
    data["path"] = json!(path(&run.paths[me]));
    if let Some(finish) = &run.finish {
        data["won"] = json!(finish.winner == me);
        data["conceded"] = json!(finish.conceded);
        data["score"] = json!(format!("{} – {}", game.wins[me], game.wins[1 - me]));
        data["other_path"] = json!(path(&run.paths[1 - me]));
        let ms = finish.at_ms - run.start_ms;
        data["elapsed"] = json!(format!(
            "{}:{:02}.{:02}",
            ms / 60000,
            ms / 1000 % 60,
            ms / 10 % 100
        ));
        if let Some(shortest) = graph.shortest(course) {
            data["minimum"] = json!(shortest.len() - 1);
            data["optimal"] =
                json!(!finish.conceded && shortest.len() == run.paths[finish.winner].len());
            if !run.paths.contains(&shortest) {
                data["shortest"] = json!(path(&shortest));
            }
            data["challenge"] = json!(format!(
                "{origin}{LOBBY}?from={}&to={}",
                course.start, course.goal
            ));
        }
    } else {
        data["current"] = graph.record(current);
        if let Some(back) = run.back(me).filter(|p| graph.links(current).contains(p)) {
            data["back"] = graph.summary(back);
        }
        data["unavailable"] =
            json!(graph.links(current).is_empty() || graph.links(Debater(course.goal)).is_empty());
    }
    Ok(data)
}
