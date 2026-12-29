mod changes;

use std::{cmp::Reverse, collections::HashMap};

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use minijinja::context;
use serde::Serialize;
use sqlx::{AnyConnection, AssertSqlSafe, Row, any::AnyRow};

use crate::{ApiError, AppState, affiliations, autocomplete, flash, login, session, web};

const PAGE_SIZE: usize = 20;
const SELECTED: &str = "(d.id IN ($1,$2) OR d.alias_group_id IN (
    SELECT alias_group_id FROM core_debater WHERE id IN ($1,$2)
))";

const LIST: &str = "
    SELECT CAST(d.id AS BIGINT) AS id, TRIM(d.first_name || ' ' || d.last_name) AS name,
        LOWER(d.first_name) AS first, LOWER(d.last_name) AS last,
        d.first_season, d.latest_season, CAST(d.alias_group_id AS BIGINT) AS alias_id, g.label AS alias_label,
        CAST(d.school_id AS BIGINT) AS school_id, s.name AS school_name,
        CASE WHEN s.temporary OR s.synthetic THEN 1 ELSE 0 END AS school_temporary,
        CASE WHEN d.recovered THEN 1 ELSE 0 END AS recovered
    FROM core_debater d LEFT JOIN core_school s ON s.id=d.school_id
    LEFT JOIN core_debateraliasgroup g ON g.id=d.alias_group_id
    WHERE NOT d.temporary AND NOT d.synthetic
      AND LOWER(TRIM(TRIM(d.first_name) || ' ' || TRIM(d.last_name))) <> 'not recorded'
";

#[derive(Serialize)]
struct School {
    name: String,
    temporary: bool,
}

#[derive(Serialize)]
struct Debater {
    id: i64,
    name: String,
    first_season: Option<String>,
    latest_season: Option<String>,
    school: Option<School>,
    recovered: bool,
    #[serde(skip)]
    school_id: Option<i64>,
    #[serde(skip)]
    alias_id: Option<i64>,
    #[serde(skip)]
    alias_label: Option<String>,
    tournaments: usize,
}

impl Debater {
    fn read(row: &AnyRow) -> Result<Self, sqlx::Error> {
        let school = row.try_get::<Option<String>, _>("school_name")?;
        let temporary = row.try_get::<i32, _>("school_temporary")? == 1;
        Ok(Self {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            first_season: row.try_get("first_season")?,
            latest_season: row.try_get("latest_season")?,
            school_id: row.try_get("school_id")?,
            alias_id: row.try_get("alias_id")?,
            alias_label: row.try_get("alias_label")?,
            tournaments: 0,
            school: school.map(|name| School { name, temporary }),
            recovered: row.try_get::<i32, _>("recovered")? == 1,
        })
    }

    fn seasons(&self) -> impl Iterator<Item = i32> + '_ {
        [&self.first_season, &self.latest_season]
            .into_iter()
            .filter_map(|value| value.as_ref()?.trim().parse().ok())
    }

    fn linked(&self, other: &Self) -> bool {
        self.alias_id.is_some() && self.alias_id == other.alias_id
    }

    fn label(&self) -> String {
        let school = self.school.as_ref().map_or_else(
            || "None".to_owned(),
            |school| {
                format!(
                    "{}{}",
                    school.name,
                    if school.temporary { " (New)" } else { "" }
                )
            },
        );
        format!("{} ({school})", self.name)
    }
}

#[derive(Serialize)]
struct Suggestion<'a> {
    debater_one: &'a Debater,
    debater_two: &'a Debater,
    season_gap: Option<u32>,
}

fn suggestions<'a>(people: &'a [(String, String, Debater)]) -> Vec<Suggestion<'a>> {
    let mut groups = Vec::<Vec<&Debater>>::new();
    let mut positions = HashMap::new();
    for (first, last, debater) in people {
        let offset = *positions.entry((first, last)).or_insert_with(|| {
            let offset = groups.len();
            groups.push(Vec::new());
            offset
        });
        groups[offset].push(debater);
    }
    let mut suggestions = Vec::new();
    for group in groups {
        for (index, first) in group.iter().enumerate() {
            for second in &group[index + 1..] {
                if first.school_id == second.school_id
                    || (first.alias_id.is_some() && first.alias_id == second.alias_id)
                {
                    continue;
                }
                let gap = first
                    .seasons()
                    .flat_map(|a| second.seasons().map(move |b| a.abs_diff(b)))
                    .min();
                if gap.is_some_and(|gap| gap > 3) {
                    continue;
                }
                suggestions.push(Suggestion {
                    debater_one: first,
                    debater_two: second,
                    season_gap: gap,
                });
            }
        }
    }
    suggestions.sort_by_key(|pair| {
        (
            pair.debater_one.recovered || pair.debater_two.recovered,
            pair.season_gap.unwrap_or(u32::MAX),
            Reverse(pair.debater_one.id),
        )
    });
    suggestions.truncate(200);
    suggestions
}

async fn selected(conn: &mut AnyConnection, one: i64, two: i64) -> Result<Vec<Debater>, ApiError> {
    let sql = format!("{LIST} AND {SELECTED} ORDER BY d.id");
    Ok(sqlx::query(AssertSqlSafe(sql))
        .bind(one)
        .bind(two)
        .fetch_all(conn)
        .await?
        .iter()
        .map(Debater::read)
        .collect::<Result<_, _>>()?)
}

fn profile_number(q: &str) -> Option<i64> {
    let text = q
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    let id = text
        .rsplit_once("/core/debaters/")
        .map_or(q.trim_start_matches('#'), |(_, id)| id);
    id.parse::<i64>().ok().filter(|id| *id > 0)
}

async fn search(
    conn: &mut AnyConnection,
    q: &str,
    current: Option<&Debater>,
    page: usize,
) -> Result<Vec<Debater>, ApiError> {
    let mut sql = LIST.to_owned();
    let mut args = Vec::new();
    let number = profile_number(q);
    if number.is_some() {
        sql.push_str(" AND d.id=$1");
    } else if q.is_empty() {
        let Some(person) = current else {
            return Ok(Vec::new());
        };
        sql.push_str(" AND LOWER(TRIM(d.first_name || ' ' || d.last_name))=LOWER($1)");
        args.push(person.name.clone());
    } else {
        for word in q.split_whitespace() {
            args.push(autocomplete::quote_pattern(word));
            sql.push_str(&format!(
                " AND LOWER(d.first_name || ' ' || d.last_name || ' ' || COALESCE(s.name,'')) LIKE LOWER(${}) ESCAPE '!'",
                args.len()
            ));
        }
    }
    if let Some(person) = current {
        sql.push_str(&format!(" AND d.id<>{}", person.id));
        if let Some(group) = person.alias_id {
            sql.push_str(&format!(
                " AND (d.alias_group_id IS NULL OR d.alias_group_id<>{group})"
            ));
        }
    }
    let skip = (page - 1).saturating_mul(PAGE_SIZE).min(i64::MAX as usize);
    sql.push_str(&format!(" ORDER BY d.recovered, LOWER(d.last_name), LOWER(d.first_name), COALESCE(d.latest_season,'') DESC, d.id LIMIT {} OFFSET {skip}", PAGE_SIZE+1));
    let mut query = sqlx::query(AssertSqlSafe(sql));
    if let Some(id) = number {
        query = query.bind(id);
    } else {
        for value in args {
            query = query.bind(value);
        }
    }
    Ok(query
        .fetch_all(conn)
        .await?
        .iter()
        .map(Debater::read)
        .collect::<Result<_, _>>()?)
}

async fn view(
    state: &AppState,
    query: &str,
    undo: Option<&str>,
    user: i64,
) -> Result<minijinja::Value, ApiError> {
    let fields = login::form_values(query.as_bytes());
    let id = |key| fields.get(key).and_then(|s| s.parse::<i64>().ok());
    let one = id("debater_one");
    let two = id("debater_two");
    let q: String = fields
        .get("q")
        .map_or("", |s| s.trim())
        .chars()
        .take(200)
        .collect();
    let page = fields
        .get("page")
        .and_then(|p| p.parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let mut conn = state.pool.acquire().await?;
    if !fields.contains_key("debater_one") && q.is_empty() {
        let sql = format!("{LIST} AND d.first_name<>'' AND d.last_name<>'' ORDER BY d.id DESC");
        let rows = sqlx::query(AssertSqlSafe(sql))
            .fetch_all(&mut *conn)
            .await?;
        let people = rows
            .iter()
            .map(|row| {
                Ok((
                    row.try_get("first")?,
                    row.try_get("last")?,
                    Debater::read(row)?,
                ))
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?;
        return Ok(context! {suggestions => suggestions(&people)});
    }
    let mut group = match one {
        Some(id) => selected(&mut conn, id, two.unwrap_or(id)).await?,
        None => Vec::new(),
    };
    let first = group.iter().find(|p| Some(p.id) == one);
    if fields.contains_key("debater_one") && first.is_none() {
        return Ok(context! {error => "That profile is unavailable. Search for another debater."});
    }
    let mut results = if two.is_none() {
        search(&mut conn, &q, first, page).await?
    } else {
        Vec::new()
    };
    let more = results.len() > PAGE_SIZE;
    results.truncate(PAGE_SIZE);
    let ids: Vec<_> = group.iter().chain(&results).map(|p| p.id).collect();
    let events = affiliations::appearances(&mut conn, &ids).await?;
    let mut tally = affiliations::Tally::default();
    for p in &group {
        if let (Some(id), Some(school)) = (p.school_id, &p.school)
            && !school.temporary
        {
            tally.add(
                id,
                &school.name,
                p.latest_season
                    .as_deref()
                    .or(p.first_season.as_deref())
                    .unwrap_or_default(),
                events.get(&p.id),
            );
        }
    }
    for person in group.iter_mut().chain(&mut results) {
        person.tournaments = events.get(&person.id).map_or(0, |t| t.len());
    }
    let first = group.iter().find(|p| Some(p.id) == one);
    let second = group.iter().find(|p| Some(p.id) == two);
    let mut linked = Vec::new();
    let mut adding = Vec::new();
    let mut error = None;
    if let Some(person) = first {
        for p in &group {
            if p.id != person.id {
                if person.linked(p) {
                    linked.push(p);
                } else {
                    adding.push(p);
                }
            }
        }
        if fields.contains_key("debater_two") {
            error = match second {
                None => Some("That profile is unavailable."),
                Some(other) if other.id == person.id => Some("Choose a different profile to link."),
                Some(other) if person.linked(other) => Some("These profiles are already linked."),
                _ => None,
            };
        }
    }
    let undo = undo.filter(|token| {
        state
            .secret
            .as_deref()
            .is_some_and(|secret| one.is_some_and(|id| changes::available(token, secret, user, id)))
    });
    let revision = changes::revision(&group)?;
    Ok(context! {
        first, linked, adding, second, error, q, results, more, page, undo,
        revision, primary => tally.primary(), total => group.len(),
    })
}

async fn page(state: &AppState, request: Request) -> Result<Response, ApiError> {
    let (parts, body) = request.into_parts();
    let user = match super::require(state, &parts.uri, &parts.headers).await {
        Ok(user) => user,
        Err(response) => return Ok(*response),
    };
    let origin = state.origin(&parts.headers);
    let secure = origin
        .as_ref()
        .is_some_and(|origin| origin.starts_with("https://"));
    if parts.method == Method::POST {
        let form = match login::parse_form(&parts.headers, body, 2_621_440).await {
            Ok(fields) => fields,
            Err(status) => return Ok(status.into_response()),
        };
        let Some(origin) = origin else {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        };
        if !login::csrf_valid(
            &parts.headers,
            form.get("csrfmiddlewaretoken").map(String::as_str),
            &origin,
        ) {
            return Ok(login::csrf_failure());
        }
        let (Some(secret), Some(user_id)) = (state.secret.as_deref(), user.id) else {
            return Ok(StatusCode::FORBIDDEN.into_response());
        };
        let mut response = StatusCode::FOUND.into_response();
        let (profile, level, message) = match changes::save(state, secret, user_id, &form).await? {
            Ok(saved) => {
                let age = if saved.undo.is_empty() {
                    0
                } else {
                    changes::MAX_AGE
                };
                login::set_cookie(
                    &mut response,
                    changes::COOKIE,
                    &saved.undo,
                    Some(age),
                    secure,
                    true,
                );
                (Some(saved.profile), 25, saved.message)
            }
            Err(error) => (
                form.get("debater_one").and_then(|s| s.parse().ok()),
                40,
                error.to_owned(),
            ),
        };
        let mut location = parts.uri.path().to_owned();
        if let Some(id) = profile {
            location.push_str(&format!("?debater_one={id}"));
        }
        response
            .headers_mut()
            .insert(header::LOCATION, location.parse().unwrap());
        flash::push(
            &mut response,
            &parts.headers,
            secret,
            level,
            &message,
            secure,
        );
        return Ok(response);
    }
    let data = view(
        state,
        parts.uri.query().unwrap_or_default(),
        session::cookie(&parts.headers, changes::COOKIE),
        user.id.unwrap_or_default(),
    )
    .await?;
    let Ok((csrf, token)) = login::csrf_tokens(&parts.headers) else {
        return Ok(StatusCode::INTERNAL_SERVER_ERROR.into_response());
    };
    let messages = state
        .secret
        .as_deref()
        .map(|secret| flash::alerts(&parts.headers, secret))
        .unwrap_or_default();
    let common = web::base_context(state, &user, &parts.uri);
    let bindings = context! {csrf=>token,messages=>&messages,..data};
    let html = match web::render(
        "admin/debater_alias_suggestions.html",
        context! {..bindings,..common},
    ) {
        Ok(html) => html,
        Err(error) => {
            eprintln!("Debater link template failed: {error}");
            return Ok(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    let mut response = (
        [
            (header::VARY, "Cookie"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        Html(html),
    )
        .into_response();
    login::set_csrf_cookie(&mut response, &csrf, secure);
    if !messages.is_empty() {
        flash::clear(&mut response, secure);
    }
    Ok(response)
}

pub(crate) async fn endpoint(State(state): State<AppState>, request: Request) -> Response {
    page(&state, request).await.unwrap_or_else(|error| {
        eprintln!("Debater alias suggestions failed: {error:?}");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}
