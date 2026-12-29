use std::collections::{BTreeMap, HashSet};

use axum::{
    extract::{OriginalUri, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use chrono::{Datelike, Days, NaiveDate};
use minijinja::context;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{AnyPool, AssertSqlSafe, Row, any::AnyRow};

use crate::{ApiError, AppState, Endpoint, cached_json, login, options, schools::School};

pub(crate) const TOURNAMENT_COLUMNS: &str =
    "CAST(t.id AS BIGINT) AS id, t.name, t.season, CAST(t.date AS TEXT) AS date,
           CAST(t.num_teams AS BIGINT) AS num_teams,
           CAST(t.num_novice_debaters AS BIGINT) AS num_novice_debaters,
           CAST(t.qual_type AS BIGINT) AS qual_type,
           CAST(t.autoqual_bar AS BIGINT) AS autoqual_bar,
           CAST(CASE WHEN t.toty THEN 1 ELSE 0 END AS BIGINT) AS toty,
           CAST(CASE WHEN t.soty THEN 1 ELSE 0 END AS BIGINT) AS soty,
           CAST(CASE WHEN t.qual THEN 1 ELSE 0 END AS BIGINT) AS qual,
           CAST(CASE WHEN t.noty THEN 1 ELSE 0 END AS BIGINT) AS noty,
           CAST(CASE WHEN t.online_qual_points THEN 1 ELSE 0 END AS BIGINT) AS online_points,
           CAST(CASE WHEN t.recovered THEN 1 ELSE 0 END AS BIGINT) AS recovered, t.source_url,
           CAST(s.id AS BIGINT) AS host_id, s.name AS host_name,
           CAST(CASE WHEN s.included_in_oty THEN 1 ELSE 0 END AS BIGINT) AS host_included,
           (SELECT STRING_AGG(CAST(co.id AS TEXT) || ':'
                || CASE WHEN co.included_in_oty THEN '1' ELSE '0' END || ':' || co.name, '\u{1e}')
            FROM core_tournament_co_hosts ch JOIN core_school co ON co.id = ch.school_id
            WHERE ch.tournament_id = t.id AND (t.host_id IS NULL OR co.id <> t.host_id)) AS co_hosts";

const QUERY: &str = "
    SELECT {columns}
    FROM core_tournament t
    LEFT JOIN core_school s ON s.id = t.host_id
    WHERE t.season = $1
    ORDER BY t.date
";

const NOTES: [&str; 2] = [
    "COTY points and qual points describe the same scoring buckets.",
    "Most schools abstain from competing at tournaments they host, but this rarely affects yearlong awards.",
];

const GOOGLE_CALENDAR_URL: &str = "https://calendar.google.com/calendar/u/0/r?cid=75c0a7a61b2f214f797f33a1095dda182d1db609bafcad3ddf1878bf42184656@group.calendar.google.com";
const SCHEDULE_SHEET_2026_URL: &str = "https://docs.google.com/spreadsheets/d/17HIG5h8DuLlQP2J2oR9R-weq4-eMwQyBBlvCtBj9__8/edit?usp=sharing";

pub(crate) const KNOWN_TAGS: [(&str, &str); 10] = [
    ("Open", "open"),
    ("Semi-Open", "semi-open"),
    ("Novice", "novice"),
    ("ProAms", "proams"),
    ("Online", "online"),
    ("Motions", "motions"),
    ("WGM", "wgm"),
    ("BIPOC", "bipoc"),
    ("BP", "bp"),
    ("Nationals", "nationals"),
];

pub(crate) fn season_display(season: i32) -> String {
    format!("{season}-{:02}", (season + 1) % 100)
}

pub(crate) fn requested_season(query: &str, current_season: i32) -> i32 {
    url::form_urlencoded::parse(query.as_bytes())
        .filter(|(name, _)| name == "season")
        .last()
        .and_then(|(_, value)| {
            let season = value.parse::<i32>().ok()?;
            ((crate::FIRST_SCORED_SEASON..=current_season).contains(&season)
                && value == season.to_string())
            .then_some(season)
        })
        .unwrap_or(current_season)
}

pub(crate) fn proxy_url(origin: &str, target: &str) -> String {
    format!("{origin}/llm/?endpoint={target}")
}

#[derive(Serialize)]
pub(crate) struct Tournament {
    pub(crate) id: i64,
    name: String,
    pub(crate) season: String,
    season_display: String,
    pub(crate) date: String,
    display: String,
    num_teams: i64,
    num_novice_debaters: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<School>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    co_hosts: Vec<School>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) recovered: bool,
    #[serde(skip)]
    pub(crate) no_speaker_points: bool,
    #[serde(skip)]
    pub(crate) no_team_points: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    source_url: String,
    url: String,
    api_url: String,
}

#[derive(Serialize)]
struct Oty {
    toty_points: bool,
    soty_points: bool,
    coty_points: bool,
    qual_type: Value,
    autoqual_bar: i64,
    notes: Vec<&'static str>,
}

#[derive(Serialize)]
struct Entry {
    tournament: Tournament,
    otys: Oty,
    #[serde(skip)]
    qual_type: i64,
}

#[derive(Serialize)]
struct Month {
    month: u32,
    display: String,
    year: i32,
    weeks: Vec<Week>,
}

#[derive(Serialize)]
struct Week {
    date: u32,
    one_more: u32,
    tournaments: Vec<Entry>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct TagBadge {
    pub(crate) label: String,
    pub(crate) slug: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ScheduleEntryRecord {
    pub(crate) id: i64,
    pub(crate) season: String,
    pub(crate) start_date: String,
    pub(crate) end_date: String,
    pub(crate) date_label: String,
    pub(crate) name: String,
    pub(crate) entry_kind: String,
    pub(crate) tournament_id: Option<i64>,
    pub(crate) invite_url: String,
    pub(crate) tags: String,
    pub(crate) date_note: String,
    pub(crate) sort_order: i64,
}

#[derive(Clone, Debug)]
struct TournamentSummary {
    id: i64,
    name: String,
    hosts: Vec<String>,
    date: NaiveDate,
    qual_type: i64,
    num_teams: i64,
}

#[derive(Clone, Debug, Serialize)]
struct UnifiedItem {
    name: String,
    start_date: String,
    end_date: String,
    date_label: String,
    primary_url: String,
    primary_external: bool,
    secondary_invite_url: String,
    has_results: bool,
    num_teams: i64,
    is_non_sanctioned: bool,
    date_note: String,
    tags: Vec<TagBadge>,
    tag_slugs: String,
    #[serde(skip)]
    sort_order: i64,
    #[serde(skip)]
    qual_order: (bool, i64),
}

#[derive(Clone, Debug, Serialize)]
struct UnifiedWeek {
    start_date: String,
    end_date: String,
    date_label: String,
    weekend_events: Vec<String>,
    tournaments: Vec<UnifiedItem>,
}

#[derive(Clone, Debug, Serialize)]
struct UnifiedMonth {
    year: i32,
    month: u32,
    display: String,
    weeks: Vec<UnifiedWeek>,
}

#[derive(Clone, Debug, Serialize)]
struct TournamentOption {
    id: i64,
    name: String,
    date: String,
    num_teams: i64,
    linked: bool,
}

/// Some historical IV slots were used for a different tournament. Keep the
/// code for scoring and use the linked event to describe the qualification.
pub(crate) fn qualification_label(code: i64, event: Option<&str>) -> Value {
    if let Some(name) = event.map(str::trim) {
        let last = name.split_whitespace().next_back().unwrap_or_default();
        if matches!(code, 1..=3) && last.eq_ignore_ascii_case("USUDC") {
            return json!("USUDC");
        }
        if matches!(code, 1..=3) && last.eq_ignore_ascii_case("NAUDC") {
            return json!("NAUDC");
        }
        if matches!(code, 1 | 2) && name.contains(' ') && last.eq_ignore_ascii_case("IV") {
            return json!(name);
        }
    }
    let label = match code {
        0 => "Regular (Points)",
        1 => "Brandeis IV",
        2 => "Yale IV",
        3 => "NorthAms",
        4 => "Expansion",
        5 => "Worlds",
        6 => "NAUDC",
        7 => "ProAms",
        8 => "Nationals",
        9 => "Novice",
        10 => "Gender Minority",
        11 => "Online No Points",
        12 => "Online Points",
        13 => "Online Proams Points",
        14 => "Online Gender Minority Points",
        15 => "BIPOC",
        16 => "USUDC",
        _ => return json!(code),
    };
    json!(label)
}

fn otys(name: &str, season: i32, qual_type: i64, autoqual_bar: i64, mut points: [bool; 3]) -> Oty {
    let qual_label = qualification_label(qual_type, Some(name));
    let name = name.to_lowercase();
    let gm = qual_type == 10
        || name.contains("gender minority")
        || name.split_whitespace().any(|s| s == "gm");
    let bipoc = qual_type == 15 || name.contains("bipoc");
    let nationals = qual_type == 8 || name.contains("nationals");
    let expansion = qual_type == 4 || name.contains("bp");
    if expansion || nationals {
        points = [false; 3];
    }
    if gm || bipoc {
        points = [false, false, true];
    }
    let mut notes = Vec::new();
    if matches!(qual_type, 1 | 2 | 3 | 5 | 6 | 16) {
        notes.push(if season < 2026 {
            "BP autoquals award individual qualification and six COTY bonus points per qualified debater."
        } else {
            "BP autoquals award individual qualification and no COTY bonus; qualifying by points or a non-BP autoqual still earns the six-point bonus."
        });
    } else if expansion {
        notes.push(
            "British Parliamentary weekends award autoqual slots, but no TOTY/SOTY/COTY points.",
        );
    }
    if nationals {
        notes.push("Nationals is championship-only: it does not award season points, only a title and autoqual bids.");
    }
    if gm {
        notes.push(if season >= 2025 {
            "Gender Minority invitationals award COTY/qual points only and autoqual finalists."
        } else {
            "Gender Minority invitationals award COTY/qual points only"
        });
    }
    if bipoc {
        notes.push(if season >= 2025 {
            "BIPOC invitationals award COTY/qual points only and autoqual finalists."
        } else {
            "BIPOC invitationals award COTY/qual points only"
        });
    }
    Oty {
        toty_points: points[0],
        soty_points: points[1],
        coty_points: points[2],
        qual_type: qual_label,
        autoqual_bar,
        notes,
    }
}

fn co_hosts(encoded: &str, origin: &str) -> Vec<School> {
    let mut schools: Vec<_> = encoded
        .split('\u{1e}')
        .filter_map(|school| {
            let mut fields = school.splitn(3, ':');
            let id = fields.next()?.parse().ok()?;
            let included = fields.next()? == "1";
            Some(School::new(id, fields.next()?.to_owned(), included, origin))
        })
        .collect();
    schools.sort_by(|a, b| a.name.cmp(&b.name));
    schools
}

impl Tournament {
    pub(crate) fn from_row(row: &AnyRow, origin: &str) -> Result<Self, sqlx::Error> {
        let id = row.try_get::<i64, _>("id")?;
        let name = row.try_get::<String, _>("name")?;
        let season = row.try_get::<String, _>("season")?;
        let host = match row.try_get::<Option<i64>, _>("host_id")? {
            Some(host_id) => Some(School::new(
                host_id,
                row.try_get("host_name")?,
                row.try_get::<i64, _>("host_included")? != 0,
                origin,
            )),
            None => None,
        };
        let co_hosts = row
            .try_get::<Option<&str>, _>("co_hosts")?
            .map_or_else(Vec::new, |encoded| co_hosts(encoded, origin));
        let display = name.split(" (").next().unwrap_or_default().to_owned();
        // A non-scoring speaking award and a team autoqual can coexist.
        // Older recovered events may have no scoring metadata at all.
        let invitational = matches!(row.try_get::<i64, _>("qual_type")?, 1 | 2 | 3 | 5 | 6 | 16)
            && row.try_get::<i64, _>("recovered")? == 0;
        let no_speaker_points = invitational
            && row.try_get::<i64, _>("soty")? == 0
            && row.try_get::<i64, _>("noty")? == 0;
        let no_team_points = invitational
            && row.try_get::<i64, _>("toty")? == 0
            && row.try_get::<i64, _>("qual")? == 0
            && row.try_get::<i64, _>("online_points")? == 0;
        Ok(Self {
            id,
            name,
            season_display: season
                .parse()
                .map(season_display)
                .unwrap_or_else(|_| season.clone()),
            season,
            date: row.try_get("date")?,
            display,
            host,
            co_hosts,
            num_teams: row.try_get("num_teams")?,
            num_novice_debaters: row.try_get("num_novice_debaters")?,
            no_speaker_points,
            no_team_points,
            recovered: row.try_get::<i64, _>("recovered")? != 0,
            source_url: row.try_get("source_url")?,
            url: format!("{origin}/core/tournaments/{id}"),
            api_url: format!("{origin}/api/tournaments/{id}/detail/"),
        })
    }

    pub(crate) fn hosts(&self) -> Vec<&School> {
        self.host.iter().chain(&self.co_hosts).collect()
    }
}

fn entry(row: &AnyRow, origin: &str, season: i32) -> Result<Entry, sqlx::Error> {
    let name: String = row.try_get("name")?;
    let qual_type = row.try_get("qual_type")?;
    let points = [
        row.try_get::<i64, _>("toty")? != 0,
        row.try_get::<i64, _>("soty")? != 0,
        row.try_get::<i64, _>("qual")? != 0,
    ];
    let otys = otys(
        &name,
        season,
        qual_type,
        row.try_get("autoqual_bar")?,
        points,
    );
    let tournament = Tournament::from_row(row, origin)?;
    Ok(Entry {
        tournament,
        otys,
        qual_type,
    })
}

pub(crate) async fn json(
    state: &AppState,
    origin: &str,
    season: i32,
    path: &str,
) -> Result<Vec<u8>, ApiError> {
    let rows = sqlx::query(AssertSqlSafe(
        QUERY.replace("{columns}", TOURNAMENT_COLUMNS),
    ))
    .bind(season.to_string())
    .fetch_all(&state.pool)
    .await?;
    let mut by_date: BTreeMap<NaiveDate, Vec<Entry>> = BTreeMap::new();
    for row in rows {
        let entry = entry(&row, origin, season)?;
        let date = NaiveDate::parse_from_str(&entry.tournament.date, "%Y-%m-%d")
            .map_err(|_| ApiError::InvalidStoredDate)?;
        by_date.entry(date).or_default().push(entry);
    }
    let mut months: BTreeMap<(i32, u32), Month> = BTreeMap::new();
    for (date, mut tournaments) in by_date {
        tournaments.sort_by(|a, b| {
            let key = |entry: &Entry| (matches!(entry.qual_type, 1 | 2), entry.qual_type);
            key(a)
                .cmp(&key(b))
                .then_with(|| a.tournament.name.cmp(&b.tournament.name))
        });
        let month = months
            .entry((date.year(), date.month()))
            .or_insert_with(|| Month {
                month: date.month(),
                year: date.year(),
                display: date.format("%B").to_string(),
                weeks: Vec::new(),
            });
        month.weeks.push(Week {
            date: date.day(),
            one_more: (date + Days::new(1)).day(),
            tournaments,
        });
    }
    Ok(serde_json::to_vec(&json!({
        "season": season.to_string(),
        "season_display": season_display(season),
        "notes": NOTES,
        "months": months.into_values().collect::<Vec<_>>(),
        "links": { "self": proxy_url(origin, path) },
    }))?)
}

pub(crate) async fn schedule(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let season = requested_season(uri.query().unwrap_or_default(), state.current_season);
    cached_json(
        state,
        headers,
        Endpoint::Schedule(season),
        uri.path_and_query().map(|p| p.as_str()).unwrap_or_default(),
    )
    .await
}

pub(crate) async fn schedule_options() -> Response {
    options(
        "Schedule Api",
        "Expose the APDA tournament schedule grouped by month/week.",
    )
}

pub(crate) async fn redirect_schedule(OriginalUri(uri): OriginalUri) -> Response {
    let mut location = String::from("/core/schedules/");
    if let Some(query) = uri.query().filter(|q| !q.is_empty()) {
        location.push('?');
        location.push_str(query);
    }
    (
        StatusCode::MOVED_PERMANENTLY,
        [
            (header::LOCATION, location),
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
        ],
    )
        .into_response()
}

pub(crate) async fn ensure_schedule_table(pool: &AnyPool) -> Result<(), sqlx::Error> {
    let mut conn = pool.acquire().await?;
    let ddl = if crate::bulk::is_postgres(&conn) {
        "CREATE TABLE IF NOT EXISTS core_scheduleentry (
            id BIGSERIAL PRIMARY KEY,
            season VARCHAR(16) NOT NULL,
            start_date VARCHAR(10) NOT NULL,
            end_date VARCHAR(10) NOT NULL DEFAULT '',
            date_label VARCHAR(40) NOT NULL DEFAULT '',
            name VARCHAR(200) NOT NULL,
            entry_kind VARCHAR(24) NOT NULL DEFAULT 'tournament',
            tournament_id BIGINT NULL,
            invite_url VARCHAR(500) NOT NULL DEFAULT '',
            tags VARCHAR(200) NOT NULL DEFAULT '',
            date_note VARCHAR(64) NOT NULL DEFAULT '',
            sort_order INTEGER NOT NULL DEFAULT 0
        )"
    } else {
        "CREATE TABLE IF NOT EXISTS core_scheduleentry (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            season VARCHAR(16) NOT NULL,
            start_date VARCHAR(10) NOT NULL,
            end_date VARCHAR(10) NOT NULL DEFAULT '',
            date_label VARCHAR(40) NOT NULL DEFAULT '',
            name VARCHAR(200) NOT NULL,
            entry_kind VARCHAR(24) NOT NULL DEFAULT 'tournament',
            tournament_id BIGINT NULL,
            invite_url VARCHAR(500) NOT NULL DEFAULT '',
            tags VARCHAR(200) NOT NULL DEFAULT '',
            date_note VARCHAR(64) NOT NULL DEFAULT '',
            sort_order INTEGER NOT NULL DEFAULT 0
        )"
    };
    sqlx::query(ddl).execute(&mut *conn).await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS core_scheduleentry_season_date_idx
         ON core_scheduleentry (season, start_date, sort_order, id)",
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn load_schedule_entries(
    pool: &AnyPool,
    season: &str,
) -> Result<Vec<ScheduleEntryRecord>, sqlx::Error> {
    let result = sqlx::query(
        "SELECT CAST(id AS BIGINT) AS id, season, start_date, end_date, date_label, name,
                entry_kind, CAST(tournament_id AS BIGINT) AS tournament_id, invite_url, tags,
                date_note, CAST(sort_order AS BIGINT) AS sort_order
         FROM core_scheduleentry
         WHERE season = $1
         ORDER BY start_date, sort_order, id",
    )
    .bind(season)
    .fetch_all(pool)
    .await;
    let rows = match result {
        Ok(rows) => rows,
        Err(sqlx::Error::Database(db_err))
            if db_err.message().contains("no such table")
                || db_err.message().contains("does not exist") =>
        {
            return Ok(Vec::new());
        }
        Err(err) => return Err(err),
    };
    rows.into_iter()
        .map(|row| {
            Ok(ScheduleEntryRecord {
                id: row.try_get("id")?,
                season: row.try_get("season")?,
                start_date: row.try_get("start_date")?,
                end_date: row.try_get("end_date")?,
                date_label: row.try_get("date_label")?,
                name: row.try_get("name")?,
                entry_kind: row.try_get("entry_kind")?,
                tournament_id: row.try_get("tournament_id")?,
                invite_url: row.try_get("invite_url")?,
                tags: row.try_get("tags")?,
                date_note: row.try_get("date_note")?,
                sort_order: row.try_get("sort_order")?,
            })
        })
        .collect()
}

async fn load_tournaments(
    pool: &AnyPool,
    season: &str,
) -> Result<Vec<TournamentSummary>, ApiError> {
    let rows = sqlx::query(
        "SELECT CAST(t.id AS BIGINT) AS id, t.name, CAST(t.date AS TEXT) AS date,
                CAST(t.qual_type AS BIGINT) AS qual_type,
                CAST(t.num_teams AS BIGINT) AS num_teams,
                s.name AS host_name,
                (SELECT STRING_AGG(co.name, '\u{1e}') FROM core_tournament_co_hosts ch
                 JOIN core_school co ON co.id = ch.school_id
                 WHERE ch.tournament_id = t.id) AS co_hosts
         FROM core_tournament t
         LEFT JOIN core_school s ON s.id = t.host_id
         WHERE t.season = $1
         ORDER BY t.date, t.id",
    )
    .bind(season)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let name: String = row.try_get("name")?;
        if is_synthetic_tournament(&name) {
            continue;
        }
        let date_str: String = row.try_get("date")?;
        let date = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d")
            .map_err(|_| ApiError::InvalidStoredDate)?;
        let hosts = [
            row.try_get::<Option<&str>, _>("host_name")?,
            row.try_get("co_hosts")?,
        ];
        out.push(TournamentSummary {
            id: row.try_get("id")?,
            name,
            hosts: hosts
                .into_iter()
                .flatten()
                .flat_map(|names| names.split('\u{1e}'))
                .map(str::to_owned)
                .collect(),
            date,
            qual_type: row.try_get("qual_type")?,
            num_teams: row.try_get("num_teams")?,
        });
    }
    Ok(out)
}

fn is_synthetic_tournament(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.starts_with("miscellaneous ")
}

/// Tournaments before 1996-97 are stored under a rough date, often only the half
/// of the season they fell in.
const FIRST_SEASON_WITH_DAYS: i32 = 1996;

pub(crate) fn half_season(date: NaiveDate) -> String {
    let half = if date.month() >= 8 { "Fall" } else { "Spring" };
    format!("{half} {}", date.year())
}

fn format_date_range(start: NaiveDate, end: NaiveDate) -> String {
    let first = start.format("%b %-d");
    if end <= start {
        return first.to_string();
    }
    if start.month() == end.month() && start.year() == end.year() {
        format!("{first}–{}", end.day())
    } else {
        format!("{first} – {}", end.format("%b %-d"))
    }
}

fn parse_tag_badge(raw: &str) -> Option<TagBadge> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let (label, slug) = match lower.as_str() {
        "open" => ("Open", "open"),
        "semi-open" | "semi open" | "semiopen" => ("Semi-Open", "semi-open"),
        "novice" | "nov" => ("Novice", "novice"),
        "proams" | "pro-ams" | "pro ams" | "proam" => ("ProAms", "proams"),
        "online" => ("Online", "online"),
        "motions" | "motion" => ("Motions", "motions"),
        "wgm" | "gm" | "gender minority" => ("WGM", "wgm"),
        "bipoc" => ("BIPOC", "bipoc"),
        "bp" | "expansion" | "iv" => ("BP", "bp"),
        "nationals" | "nats" => ("Nationals", "nationals"),
        _ => {
            return Some(TagBadge {
                label: trimmed.to_owned(),
                slug: "custom".to_owned(),
            });
        }
    };
    Some(TagBadge {
        label: label.to_owned(),
        slug: slug.to_owned(),
    })
}

fn parse_tags(raw: &str) -> Vec<TagBadge> {
    let mut badges = Vec::new();
    let mut seen = HashSet::new();
    for piece in raw.split(',') {
        if let Some(badge) = parse_tag_badge(piece)
            && seen.insert(badge.label.to_ascii_lowercase())
        {
            badges.push(badge);
        }
    }
    badges
}

fn derived_tags_for_tournament(qual_type: i64, name: &str) -> Vec<TagBadge> {
    let mut labels: Vec<&str> = Vec::new();
    match qual_type {
        1..=6 | 16 => labels.push("BP"),
        7 => labels.push("ProAms"),
        8 => labels.push("Nationals"),
        9 => labels.push("Novice"),
        10 => labels.push("WGM"),
        11 | 12 => labels.push("Online"),
        13 => {
            labels.push("Online");
            labels.push("ProAms");
        }
        14 => {
            labels.push("Online");
            labels.push("WGM");
        }
        15 => labels.push("BIPOC"),
        _ => {}
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("bipoc") && !labels.contains(&"BIPOC") {
        labels.push("BIPOC");
    }
    if (lower.contains("gender minority")
        || lower.split_whitespace().any(|w| w == "gm" || w == "wgm"))
        && !labels.contains(&"WGM")
    {
        labels.push("WGM");
    }
    if lower.contains("nationals") && !labels.contains(&"Nationals") {
        labels.push("Nationals");
    }
    labels.into_iter().filter_map(parse_tag_badge).collect()
}

fn normalize_schedule_name(raw: &str) -> String {
    let base = raw
        .split('(')
        .next()
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase();
    let cleaned: String = base
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch.is_whitespace() {
                ch
            } else {
                ' '
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let expanded = match collapsed.as_str() {
        "uva" => "virginia",
        "gw" | "gwu" => "george washington",
        "cmu" => "carnegie mellon",
        "nyu" => "new york",
        "upenn" | "penn" => "pennsylvania",
        "jhu" => "johns hopkins",
        "umd" => "maryland",
        "unc" => "north carolina",
        "uconn" => "connecticut",
        "uchicago" => "chicago",
        "bu" => "boston",
        "wustl" | "washu" => "washington st louis",
        "sju" => "st joseph",
        "wm" | "w m" => "william mary",
        other => other,
    };
    let mut words: Vec<&str> = expanded.split_whitespace().collect();
    while matches!(words.first().copied(), Some("the" | "university" | "of")) {
        words.remove(0);
    }
    while matches!(
        words.last().copied(),
        Some(
            "university"
                | "college"
                | "debate"
                | "union"
                | "society"
                | "invitational"
                | "open"
                | "tournament"
                | "classic"
                | "proams"
                | "novice"
        )
    ) {
        if words.len() <= 1 {
            break;
        }
        words.pop();
    }
    words.join(" ")
}

fn names_match(entry_name: &str, tournament: &TournamentSummary) -> bool {
    let a = normalize_schedule_name(entry_name);
    if a.is_empty() {
        return false;
    }
    std::iter::once(&tournament.name)
        .chain(&tournament.hosts)
        .map(|name| normalize_schedule_name(name))
        .any(|candidate| {
            !candidate.is_empty()
                && (a == candidate
                    || (a.len() >= 4 && candidate.contains(&a))
                    || (candidate.len() >= 4 && a.contains(&candidate)))
        })
}

fn division_match_score(entry: &ScheduleEntryRecord, tournament: &TournamentSummary) -> i32 {
    let lower_tags = entry.tags.to_ascii_lowercase();
    let lower_name = format!("{} {}", entry.name, tournament.name).to_ascii_lowercase();
    let mut score = 0;
    if (lower_tags.contains("novice") || lower_name.contains("novice")) && tournament.qual_type == 9
    {
        score += 3;
    }
    if (lower_tags.contains("proams") || lower_name.contains("proam"))
        && matches!(tournament.qual_type, 7 | 13)
    {
        score += 3;
    }
    if lower_tags.contains("wgm") && matches!(tournament.qual_type, 10 | 14) {
        score += 3;
    }
    if lower_tags.contains("bipoc") && tournament.qual_type == 15 {
        score += 3;
    }
    if lower_tags.contains("nationals") && tournament.qual_type == 8 {
        score += 3;
    }
    if lower_tags.contains("bp") && matches!(tournament.qual_type, 1..=6 | 16) {
        score += 2;
    }
    score
}

fn build_unified_months(
    entries: &[ScheduleEntryRecord],
    tournaments: &[TournamentSummary],
) -> Result<Vec<UnifiedMonth>, ApiError> {
    let by_id: BTreeMap<i64, &TournamentSummary> = tournaments.iter().map(|t| (t.id, t)).collect();
    let mut matched_tournaments: HashSet<i64> = HashSet::new();
    let mut entry_matches: Vec<Option<&TournamentSummary>> = vec![None; entries.len()];

    // Pass 1: explicit tournament_id links.
    for (idx, item) in entries.iter().enumerate() {
        if item.entry_kind == "weekend_event" {
            continue;
        }
        if let Some(tid) = item.tournament_id
            && let Some(&t) = by_id.get(&tid)
        {
            entry_matches[idx] = Some(t);
            matched_tournaments.insert(tid);
        }
    }

    // Pass 2: automatic date (±3 days) + normalized host/name match.
    for (idx, item) in entries.iter().enumerate() {
        if item.entry_kind == "weekend_event" || entry_matches[idx].is_some() {
            continue;
        }
        let Ok(start) = NaiveDate::parse_from_str(&item.start_date, "%Y-%m-%d") else {
            continue;
        };
        let mut best: Option<(i32, i64, &TournamentSummary)> = None;
        for t in tournaments {
            if matched_tournaments.contains(&t.id) {
                continue;
            }
            let delta = (t.date - start).num_days().abs();
            if delta > 3 {
                continue;
            }
            if !names_match(&item.name, t) {
                continue;
            }
            let score = division_match_score(item, t) * 10 - (delta as i32);
            if best.is_none_or(|(best_score, _, _)| score > best_score) {
                best = Some((score, t.id, t));
            }
        }
        if let Some((_, tid, t)) = best {
            entry_matches[idx] = Some(t);
            matched_tournaments.insert(tid);
        }
    }

    struct WeekBucket {
        start: NaiveDate,
        end: NaiveDate,
        custom_label: Option<String>,
        weekend_events: Vec<String>,
        items: Vec<UnifiedItem>,
    }

    let mut months: BTreeMap<(i32, u32), BTreeMap<NaiveDate, WeekBucket>> = BTreeMap::new();

    for (idx, item) in entries.iter().enumerate() {
        let start = NaiveDate::parse_from_str(&item.start_date, "%Y-%m-%d")
            .map_err(|_| ApiError::InvalidStoredDate)?;
        let end = if !item.end_date.trim().is_empty() {
            NaiveDate::parse_from_str(item.end_date.trim(), "%Y-%m-%d")
                .unwrap_or(start + Days::new(1))
        } else {
            start + Days::new(1)
        };
        let weeks = months.entry((start.year(), start.month())).or_default();
        let bucket = weeks.entry(start).or_insert_with(|| WeekBucket {
            start,
            end,
            custom_label: None,
            weekend_events: Vec::new(),
            items: Vec::new(),
        });
        if end > bucket.end {
            bucket.end = end;
        }
        if !item.date_label.trim().is_empty() && bucket.custom_label.is_none() {
            bucket.custom_label = Some(item.date_label.trim().to_owned());
        }

        if item.entry_kind == "weekend_event" {
            if !bucket
                .weekend_events
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&item.name))
            {
                bucket.weekend_events.push(item.name.clone());
            }
            continue;
        }

        let matched = entry_matches[idx];
        let mut tags = parse_tags(&item.tags);
        if tags.is_empty()
            && let Some(t) = matched
        {
            tags = derived_tags_for_tournament(t.qual_type, &t.name);
        }
        let is_non_sanctioned = item.entry_kind == "non_sanctioned";
        let mut slug_parts: Vec<String> = tags.iter().map(|t| t.slug.clone()).collect();
        if is_non_sanctioned {
            slug_parts.push("non-sanctioned".to_owned());
        }
        let invite = item.invite_url.trim().to_owned();
        let (
            primary_url,
            primary_external,
            secondary_invite_url,
            has_results,
            num_teams,
            qual_order,
        ) = if let Some(t) = matched {
            let results_url = format!("/core/tournaments/{}", t.id);
            (
                results_url,
                false,
                invite,
                t.num_teams > 0,
                t.num_teams,
                (matches!(t.qual_type, 1 | 2), t.qual_type),
            )
        } else if !invite.is_empty() {
            (
                invite,
                true,
                String::new(),
                false,
                0,
                (is_non_sanctioned, 0),
            )
        } else {
            (
                String::new(),
                false,
                String::new(),
                false,
                0,
                (is_non_sanctioned, 0),
            )
        };

        bucket.items.push(UnifiedItem {
            name: item.name.clone(),
            start_date: start.format("%Y-%m-%d").to_string(),
            end_date: end.format("%Y-%m-%d").to_string(),
            date_label: if item.date_label.trim().is_empty() {
                format_date_range(start, end)
            } else {
                item.date_label.trim().to_owned()
            },
            primary_url,
            primary_external,
            secondary_invite_url,
            has_results,
            num_teams,
            is_non_sanctioned,
            date_note: item.date_note.trim().to_owned(),
            tags,
            tag_slugs: slug_parts.join(" "),
            sort_order: item.sort_order,
            qual_order,
        });
    }

    // Add any unmatched core_tournament rows (historical seasons or newly posted results).
    for t in tournaments {
        if matched_tournaments.contains(&t.id) {
            continue;
        }
        let start = t.date;
        let end = start + Days::new(1);
        let weeks = months.entry((start.year(), start.month())).or_default();
        // If a weekend bucket already exists for the previous day (e.g. Friday of the same weekend),
        // fold this Saturday tournament into that weekend bucket so the calendar stays unified.
        let target_key = start
            .checked_sub_days(Days::new(1))
            .filter(|prev| weeks.contains_key(prev))
            .unwrap_or(start);
        let bucket = weeks.entry(target_key).or_insert_with(|| WeekBucket {
            start,
            end,
            custom_label: None,
            weekend_events: Vec::new(),
            items: Vec::new(),
        });
        let tags = derived_tags_for_tournament(t.qual_type, &t.name);
        let tag_slugs = tags
            .iter()
            .map(|tag| tag.slug.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        bucket.items.push(UnifiedItem {
            name: t.name.clone(),
            start_date: start.format("%Y-%m-%d").to_string(),
            end_date: end.format("%Y-%m-%d").to_string(),
            date_label: format_date_range(start, end),
            primary_url: format!("/core/tournaments/{}", t.id),
            primary_external: false,
            secondary_invite_url: String::new(),
            has_results: t.num_teams > 0,
            num_teams: t.num_teams,
            is_non_sanctioned: false,
            date_note: String::new(),
            tags,
            tag_slugs,
            sort_order: 1000,
            qual_order: (matches!(t.qual_type, 1 | 2), t.qual_type),
        });
    }

    let mut out = Vec::with_capacity(months.len());
    for ((year, month), weeks_map) in months {
        let first_day =
            NaiveDate::from_ymd_opt(year, month, 1).ok_or(ApiError::InvalidStoredDate)?;
        let mut weeks = Vec::with_capacity(weeks_map.len());
        for (_, mut bucket) in weeks_map {
            bucket.items.sort_by(|a, b| {
                a.sort_order
                    .cmp(&b.sort_order)
                    .then_with(|| a.qual_order.cmp(&b.qual_order))
                    .then_with(|| a.name.cmp(&b.name))
            });
            let date_label = bucket
                .custom_label
                .unwrap_or_else(|| format_date_range(bucket.start, bucket.end));
            weeks.push(UnifiedWeek {
                start_date: bucket.start.format("%Y-%m-%d").to_string(),
                end_date: bucket.end.format("%Y-%m-%d").to_string(),
                date_label,
                weekend_events: bucket.weekend_events,
                tournaments: bucket.items,
            });
        }
        out.push(UnifiedMonth {
            year,
            month,
            display: first_day.format("%B").to_string(),
            weeks,
        });
    }
    Ok(out)
}

fn collect_active_tags(months: &[UnifiedMonth]) -> Vec<TagBadge> {
    let mut present: HashSet<String> = HashSet::new();
    let mut has_non_sanctioned = false;
    for m in months {
        for w in &m.weeks {
            for t in &w.tournaments {
                for tag in &t.tags {
                    present.insert(tag.slug.clone());
                }
                if t.is_non_sanctioned {
                    has_non_sanctioned = true;
                }
            }
        }
    }
    let mut badges: Vec<TagBadge> = KNOWN_TAGS
        .iter()
        .filter(|(_, slug)| present.contains(*slug))
        .map(|(label, slug)| TagBadge {
            label: (*label).to_owned(),
            slug: (*slug).to_owned(),
        })
        .collect();
    if has_non_sanctioned {
        badges.push(TagBadge {
            label: "Non-Sanctioned".to_owned(),
            slug: "non-sanctioned".to_owned(),
        });
    }
    badges
}

pub(crate) async fn page(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let raw = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == "season")
        .map(|(_, value)| value)
        .last()
        .map(|value| value.into_owned())
        .unwrap_or_else(|| state.current_season.to_string());
    let Ok(year) = raw.trim().parse::<i32>() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(user) = crate::session::user(&state.pool, &headers, state.secret.as_deref()).await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let entries = match load_schedule_entries(&state.pool, &raw).await {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("Schedule entries query failed: {error:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let tournaments = match load_tournaments(&state.pool, &raw).await {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("Schedule tournaments query failed: {error:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let mut months = match build_unified_months(&entries, &tournaments) {
        Ok(months) => months,
        Err(error) => {
            eprintln!("Schedule page failed: {error:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let days_recorded = year >= FIRST_SEASON_WITH_DAYS;
    if !days_recorded {
        let weeks = months.iter_mut().flat_map(|month| &mut month.weeks);
        for item in weeks.flat_map(|week| &mut week.tournaments) {
            if let Ok(date) = NaiveDate::parse_from_str(&item.start_date, "%Y-%m-%d") {
                item.date_label = half_season(date);
                item.start_date = date.year().to_string();
            }
        }
    }
    let active_tags = collect_active_tags(&months);
    let can_manage = user.is_staff || user.is_superuser;
    let total_tournaments: usize = months
        .iter()
        .flat_map(|m| m.weeks.iter())
        .map(|w| w.tournaments.len())
        .sum();
    let has_non_sanctioned = months
        .iter()
        .flat_map(|m| m.weeks.iter())
        .flat_map(|w| w.tournaments.iter())
        .any(|t| t.is_non_sanctioned);
    let sheet_url = if year == 2026 {
        SCHEDULE_SHEET_2026_URL
    } else {
        ""
    };
    let common = crate::web::base_context(&state, &user, &uri);
    match crate::web::render(
        "tournaments/schedule.html",
        context! {
            ..common,
            ..context! {
                current_season => raw,
                season_display => season_display(year),
                is_current_season => year == state.current_season,
                tournaments => months,
                active_tags,
                can_manage,
                total_tournaments,
                has_non_sanctioned,
                google_calendar_url => GOOGLE_CALENDAR_URL,
                ics_url => format!("/core/schedules/apda.ics?season={year}"),
                manage_url => format!("/core/schedules/manage/?season={year}"),
                sheet_url,
                days_recorded,
            }
        },
    ) {
        Ok(html) => ([(header::VARY, "Cookie")], Html(html)).into_response(),
        Err(error) => {
            eprintln!("Schedule template failed: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn escape_ics(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\r', "")
        .replace('\n', "\\n")
        .replace(';', "\\;")
        .replace(',', "\\,")
}

fn slugify_uid(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut prev_dash = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn render_ics(season: i32, origin: &str, months: &[UnifiedMonth]) -> String {
    let mut out = String::new();
    let display = season_display(season);
    out.push_str("BEGIN:VCALENDAR\r\n");
    out.push_str("VERSION:2.0\r\n");
    out.push_str("PRODID:-//APDA//Unified Schedule//EN\r\n");
    out.push_str("CALSCALE:GREGORIAN\r\n");
    out.push_str("METHOD:PUBLISH\r\n");
    out.push_str(&format!("X-WR-CALNAME:APDA Schedule {display}\r\n"));
    let dtstamp = format!("{season}0901T000000Z");

    let mut seen_uids: HashSet<String> = HashSet::new();
    let mut next_uid = |date_key: &str, name: &str| {
        let base = format!("apda-sched-{season}-{date_key}-{}", slugify_uid(name));
        let mut candidate = base.clone();
        let mut n = 2;
        while !seen_uids.insert(candidate.clone()) {
            candidate = format!("{base}-{n}");
            n += 1;
        }
        format!("{candidate}@results.apda.online")
    };

    for month in months {
        for week in &month.weeks {
            let Ok(week_start) = NaiveDate::parse_from_str(&week.start_date, "%Y-%m-%d") else {
                continue;
            };
            let week_end = NaiveDate::parse_from_str(&week.end_date, "%Y-%m-%d")
                .unwrap_or(week_start + Days::new(1));
            for event_name in &week.weekend_events {
                let uid = next_uid(&week.start_date, event_name);
                let dtstart = week_start.format("%Y%m%d");
                let dtend = (week_end + Days::new(1)).format("%Y%m%d");
                out.push_str("BEGIN:VEVENT\r\n");
                out.push_str(&format!("UID:{uid}\r\n"));
                out.push_str(&format!("DTSTAMP:{dtstamp}\r\n"));
                out.push_str(&format!("DTSTART;VALUE=DATE:{dtstart}\r\n"));
                out.push_str(&format!("DTEND;VALUE=DATE:{dtend}\r\n"));
                out.push_str(&format!("SUMMARY:{}\r\n", escape_ics(event_name)));
                out.push_str(&format!("URL:{origin}/core/schedules/?season={season}\r\n"));
                out.push_str("END:VEVENT\r\n");
            }
            for item in &week.tournaments {
                let start =
                    NaiveDate::parse_from_str(&item.start_date, "%Y-%m-%d").unwrap_or(week_start);
                let end = NaiveDate::parse_from_str(&item.end_date, "%Y-%m-%d")
                    .unwrap_or(start + Days::new(1));
                let dtstart = start.format("%Y%m%d");
                let dtend = (end + Days::new(1)).format("%Y%m%d");
                let uid = next_uid(&item.start_date, &item.name);
                let summary = if item.is_non_sanctioned {
                    format!("{} (Non-Sanctioned)", item.name)
                } else {
                    item.name.clone()
                };
                let mut desc_parts: Vec<String> = Vec::new();
                if !item.tags.is_empty() {
                    let labels: Vec<&str> = item.tags.iter().map(|t| t.label.as_str()).collect();
                    desc_parts.push(format!("Format: {}", labels.join(", ")));
                }
                if !item.date_note.is_empty() {
                    desc_parts.push(format!("Dates: {}", item.date_note));
                }
                let abs_url = if item.primary_url.starts_with('/') {
                    format!("{origin}{}", item.primary_url)
                } else if !item.primary_url.is_empty() {
                    item.primary_url.clone()
                } else {
                    format!("{origin}/core/schedules/?season={season}")
                };
                if !item.secondary_invite_url.is_empty() {
                    desc_parts.push(format!("Invite: {}", item.secondary_invite_url));
                }
                desc_parts.push(format!("Link: {abs_url}"));
                out.push_str("BEGIN:VEVENT\r\n");
                out.push_str(&format!("UID:{uid}\r\n"));
                out.push_str(&format!("DTSTAMP:{dtstamp}\r\n"));
                out.push_str(&format!("DTSTART;VALUE=DATE:{dtstart}\r\n"));
                out.push_str(&format!("DTEND;VALUE=DATE:{dtend}\r\n"));
                out.push_str(&format!("SUMMARY:{}\r\n", escape_ics(&summary)));
                out.push_str(&format!(
                    "DESCRIPTION:{}\r\n",
                    escape_ics(&desc_parts.join("\n"))
                ));
                out.push_str(&format!("URL:{abs_url}\r\n"));
                out.push_str("END:VEVENT\r\n");
            }
        }
    }
    out.push_str("END:VCALENDAR\r\n");
    out
}

pub(crate) async fn ics(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let season = requested_season(uri.query().unwrap_or_default(), state.current_season);
    let raw = season.to_string();
    let origin = state
        .origin(&headers)
        .unwrap_or_else(|| "https://results.apda.online".to_owned());
    let entries = match load_schedule_entries(&state.pool, &raw).await {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("Schedule ICS entries query failed: {error:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let tournaments = match load_tournaments(&state.pool, &raw).await {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("Schedule ICS tournaments query failed: {error:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let months = match build_unified_months(&entries, &tournaments) {
        // A calendar needs a real day for every event.
        Ok(_) if season < FIRST_SEASON_WITH_DAYS => Vec::new(),
        Ok(months) => months,
        Err(error) => {
            eprintln!("Schedule ICS build failed: {error:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let body = render_ics(season, &origin, &months);
    let filename = format!("apda-schedule-{}.ics", season_display(season));
    (
        [
            (
                header::CONTENT_TYPE,
                "text/calendar; charset=utf-8".to_owned(),
            ),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
            (header::CACHE_CONTROL, "public, max-age=300".to_owned()),
        ],
        body,
    )
        .into_response()
}

fn valid_invite_url(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > 500 {
        return Err("Invite URL must be 500 characters or fewer.");
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "Invite URL must be a valid http(s) URL.")?;
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
        return Err("Invite URL must start with http:// or https://.");
    }
    Ok(trimmed.to_owned())
}

fn valid_entry_kind(raw: &str) -> &'static str {
    match raw.trim() {
        "non_sanctioned" => "non_sanctioned",
        "weekend_event" => "weekend_event",
        _ => "tournament",
    }
}

fn normalize_tags_input(raw: &str) -> String {
    parse_tags(raw)
        .into_iter()
        .map(|badge| badge.label)
        .collect::<Vec<_>>()
        .join(", ")
}

async fn render_manage_page(
    state: &AppState,
    user: &crate::session::User,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
    season: i32,
    notice: Option<&str>,
    error: Option<&str>,
) -> Response {
    let raw = season.to_string();
    if let Err(err) = ensure_schedule_table(&state.pool).await {
        eprintln!("Schedule table init failed: {err:?}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let entries = match load_schedule_entries(&state.pool, &raw).await {
        Ok(entries) => entries,
        Err(err) => {
            eprintln!("Schedule manage load failed: {err:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let tournaments = match load_tournaments(&state.pool, &raw).await {
        Ok(rows) => rows,
        Err(err) => {
            eprintln!("Schedule manage tournaments load failed: {err:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let linked_ids: HashSet<i64> = entries.iter().filter_map(|e| e.tournament_id).collect();
    let tournament_options: Vec<TournamentOption> = tournaments
        .iter()
        .map(|t| TournamentOption {
            id: t.id,
            name: t.name.clone(),
            date: t.date.format("%Y-%m-%d").to_string(),
            num_teams: t.num_teams,
            linked: linked_ids.contains(&t.id),
        })
        .collect();
    let Ok((csrf_secret, csrf_token)) = login::csrf_tokens(headers) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let secure = state
        .origin(headers)
        .is_some_and(|origin| origin.starts_with("https://"));
    let common = crate::web::base_context(state, user, uri);
    let known_tags: Vec<(&str, &str)> = KNOWN_TAGS.to_vec();
    let html = match crate::web::render(
        "tournaments/schedule_manage.html",
        context! {
            ..common,
            ..context! {
                csrf => csrf_token,
                current_season => raw,
                season_display => season_display(season),
                entries,
                tournament_options,
                known_tags,
                notice => notice.unwrap_or_default(),
                error => error.unwrap_or_default(),
                schedule_url => format!("/core/schedules/?season={season}"),
            }
        },
    ) {
        Ok(html) => html,
        Err(err) => {
            eprintln!("Schedule manage template failed: {err}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let mut response = Html(html).into_response();
    crate::routing::protect_private_response(response.headers_mut());
    login::set_csrf_cookie(&mut response, &csrf_secret, secure);
    response
}

pub(crate) async fn manage_page(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let Ok(user) = crate::session::user(&state.pool, &headers, state.secret.as_deref()).await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if !user.is_authenticated {
        return login::redirect_to_login(&uri);
    }
    if !user.is_staff && !user.is_superuser {
        return crate::web::permission_denied(&state, &user, &uri);
    }
    let query = uri.query().unwrap_or_default();
    let season = requested_season(query, state.current_season);
    let params = login::form_values(query.as_bytes());
    let notice = match params.get("saved").map(String::as_str) {
        Some("added") => Some("Added schedule entry."),
        Some("updated") => Some("Saved schedule entry."),
        Some("deleted") => Some("Deleted schedule entry."),
        _ => None,
    };
    render_manage_page(&state, &user, &uri, &headers, season, notice, None).await
}

pub(crate) async fn manage_submit(State(state): State<AppState>, request: Request) -> Response {
    let Some(origin) = state.origin(request.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    let uri = parts.uri;
    let Ok(user) = crate::session::user(&state.pool, &headers, state.secret.as_deref()).await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if !user.is_authenticated {
        return login::redirect_to_login(&uri);
    }
    if !user.is_staff && !user.is_superuser {
        return crate::web::permission_denied(&state, &user, &uri);
    }
    let form = match login::parse_form(&headers, body, 128 * 1024).await {
        Ok(form) => form,
        Err(status) => return status.into_response(),
    };
    let field = |name: &str| form.get(name).map(|v| v.as_str()).unwrap_or_default();
    if !login::csrf_valid(
        &headers,
        form.get("csrfmiddlewaretoken").map(String::as_str),
        &origin,
    ) {
        return login::csrf_failure();
    }
    if let Err(err) = ensure_schedule_table(&state.pool).await {
        eprintln!("Schedule table init failed: {err:?}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let season = field("season")
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|s| (crate::FIRST_SCORED_SEASON..=state.current_season).contains(s))
        .unwrap_or_else(|| requested_season(uri.query().unwrap_or_default(), state.current_season));
    let season_str = season.to_string();
    let action = field("action").trim();

    if action == "delete" {
        let Ok(id) = field("id").trim().parse::<i64>() else {
            return render_manage_page(
                &state,
                &user,
                &uri,
                &headers,
                season,
                None,
                Some("Invalid schedule entry ID."),
            )
            .await;
        };
        if let Err(err) = sqlx::query("DELETE FROM core_scheduleentry WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await
        {
            eprintln!("Schedule delete failed: {err:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        let mut response = (
            StatusCode::SEE_OTHER,
            [(
                header::LOCATION,
                format!("/core/schedules/manage/?season={season}&saved=deleted"),
            )],
        )
            .into_response();
        crate::routing::protect_private_response(response.headers_mut());
        return response;
    }

    let name = field("name").trim();
    if name.is_empty() || name.len() > 200 {
        return render_manage_page(
            &state,
            &user,
            &uri,
            &headers,
            season,
            None,
            Some("Name is required and must be 200 characters or fewer."),
        )
        .await;
    }
    let start_date_raw = field("start_date").trim();
    let Ok(start_date) = NaiveDate::parse_from_str(start_date_raw, "%Y-%m-%d") else {
        return render_manage_page(
            &state,
            &user,
            &uri,
            &headers,
            season,
            None,
            Some("Start date must use YYYY-MM-DD format."),
        )
        .await;
    };
    let end_date_raw = field("end_date").trim();
    let end_date = if end_date_raw.is_empty() {
        String::new()
    } else {
        match NaiveDate::parse_from_str(end_date_raw, "%Y-%m-%d") {
            Ok(end) if end >= start_date => end.format("%Y-%m-%d").to_string(),
            Ok(_) => {
                return render_manage_page(
                    &state,
                    &user,
                    &uri,
                    &headers,
                    season,
                    None,
                    Some("End date cannot be before start date."),
                )
                .await;
            }
            Err(_) => {
                return render_manage_page(
                    &state,
                    &user,
                    &uri,
                    &headers,
                    season,
                    None,
                    Some("End date must use YYYY-MM-DD format."),
                )
                .await;
            }
        }
    };
    let invite_url = match valid_invite_url(field("invite_url")) {
        Ok(url) => url,
        Err(msg) => {
            return render_manage_page(&state, &user, &uri, &headers, season, None, Some(msg))
                .await;
        }
    };
    let entry_kind = valid_entry_kind(field("entry_kind"));
    let tags = normalize_tags_input(field("tags"));
    let date_label: String = field("date_label").trim().chars().take(40).collect();
    let date_note: String = field("date_note").trim().chars().take(64).collect();
    let sort_order: i64 = field("sort_order").trim().parse().unwrap_or(0);
    let tournament_id: Option<i64> = {
        let raw_tid = field("tournament_id").trim();
        if raw_tid.is_empty() {
            None
        } else {
            match raw_tid.parse::<i64>() {
                Ok(tid) if tid > 0 => Some(tid),
                _ => {
                    return render_manage_page(
                        &state,
                        &user,
                        &uri,
                        &headers,
                        season,
                        None,
                        Some("Tournament ID must be a positive integer."),
                    )
                    .await;
                }
            }
        }
    };

    let saved_code = if action == "update" {
        let Ok(id) = field("id").trim().parse::<i64>() else {
            return render_manage_page(
                &state,
                &user,
                &uri,
                &headers,
                season,
                None,
                Some("Invalid schedule entry ID."),
            )
            .await;
        };
        if let Err(err) = sqlx::query(
            "UPDATE core_scheduleentry
             SET season = $1, start_date = $2, end_date = $3, date_label = $4, name = $5,
                 entry_kind = $6, tournament_id = $7, invite_url = $8, tags = $9,
                 date_note = $10, sort_order = $11
             WHERE id = $12",
        )
        .bind(&season_str)
        .bind(start_date.format("%Y-%m-%d").to_string())
        .bind(&end_date)
        .bind(&date_label)
        .bind(name)
        .bind(entry_kind)
        .bind(tournament_id)
        .bind(&invite_url)
        .bind(&tags)
        .bind(&date_note)
        .bind(sort_order)
        .bind(id)
        .execute(&state.pool)
        .await
        {
            eprintln!("Schedule update failed: {err:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        "updated"
    } else {
        if let Err(err) = sqlx::query(
            "INSERT INTO core_scheduleentry
             (season, start_date, end_date, date_label, name, entry_kind, tournament_id,
              invite_url, tags, date_note, sort_order)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(&season_str)
        .bind(start_date.format("%Y-%m-%d").to_string())
        .bind(&end_date)
        .bind(&date_label)
        .bind(name)
        .bind(entry_kind)
        .bind(tournament_id)
        .bind(&invite_url)
        .bind(&tags)
        .bind(&date_note)
        .bind(sort_order)
        .execute(&state.pool)
        .await
        {
            eprintln!("Schedule insert failed: {err:?}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        "added"
    };

    let mut response = (
        StatusCode::SEE_OTHER,
        [(
            header::LOCATION,
            format!("/core/schedules/manage/?season={season}&saved={saved_code}"),
        )],
    )
        .into_response();
    crate::routing::protect_private_response(response.headers_mut());
    response
}

#[allow(dead_code)]
fn page_months(rows: &[AnyRow]) -> Result<Vec<Value>, ApiError> {
    let mut months = BTreeMap::new();
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let name: &str = row.try_get("name")?;
        let qualification: i64 = row.try_get("qual_type")?;
        let date = NaiveDate::parse_from_str(row.try_get("date")?, "%Y-%m-%d")
            .map_err(|_| ApiError::InvalidStoredDate)?;
        // The HTML view groups by month number, then labels it with the first
        // tournament's year. A stored season can contain dates from several years.
        let (_, weeks) = months
            .entry(date.month())
            .or_insert_with(|| (date, BTreeMap::new()));
        let (_, tournaments) = weeks
            .entry(date.day())
            .or_insert_with(|| (date, Vec::new()));
        tournaments.push((
            qualification,
            json!({"name": name, "url": format!("/core/tournaments/{id}")}),
        ));
    }

    let mut months = months.into_values().collect::<Vec<_>>();
    months.sort_by_key(|(date, _)| (date.year(), date.month()));
    Ok(months.into_iter().map(|(month, weeks)| {
        let weeks = weeks.into_values().map(|(date, mut tournaments)| {
            tournaments.sort_by_key(|(qualification, _)| (matches!(qualification, 1 | 2), *qualification));
            json!({"date": date.day(), "one_more": (date + Days::new(1)).day(),
                   "tournaments": tournaments.into_iter().map(|(_, tournament)| tournament).collect::<Vec<_>>()})
        }).collect::<Vec<_>>();
        json!({"display": month.format("%B").to_string(), "weeks": weeks})
    }).collect())
}

#[cfg(test)]
mod tests;
