use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock},
};

use axum::{
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use minijinja::context;
use serde_json::{Value, json};
use sqlx::{AnyPool, AssertSqlSafe, Row};

use crate::{ApiError, AppState, bulk, schedule::season_display, session, team_profile, web};

const COUNTS: &str = "
    SELECT
        CAST((SELECT COUNT(*) FROM core_tournament) AS BIGINT) AS tournaments,
        CAST((SELECT COUNT(*) FROM core_debater WHERE NOT synthetic AND NOT temporary) AS BIGINT) AS debaters,
        CAST((SELECT COUNT(*) FROM core_school WHERE NOT temporary) AS BIGINT) AS schools,
        CAST((SELECT COUNT(*) FROM core_team) AS BIGINT) AS teams,
        CAST((SELECT COUNT(*) FROM core_teamresult) AS BIGINT) AS team_results,
        CAST((SELECT COUNT(*) FROM core_speakerresult) AS BIGINT) AS speaker_results,
        CAST((SELECT AVG(num_teams) FROM core_tournament WHERE num_teams > 0) AS DOUBLE PRECISION) AS average,
        CAST((SELECT COUNT(*) FROM core_debater
              WHERE NOT synthetic AND NOT temporary
                AND (first_season IS NULL OR latest_season IS NULL OR first_season <> latest_season)) AS BIGINT) AS multi,
        CAST((SELECT COUNT(*) FROM (
            SELECT team_id FROM core_teamresult GROUP BY team_id HAVING COUNT(DISTINCT tournament_id) >= 3
        ) counted) AS BIGINT) AS recurring
";

// The charts start with the first season whose tournaments are all recorded.
const SEASON_LIST: &str =
    "SELECT DISTINCT season FROM core_tournament WHERE season >= '1997' ORDER BY season";
const DEBATER_SPANS: &str = "
    SELECT first_season, latest_season, CAST(COUNT(*) AS BIGINT) AS count
    FROM core_debater
    WHERE NOT synthetic AND NOT temporary
      AND first_season IS NOT NULL AND latest_season IS NOT NULL
    GROUP BY first_season, latest_season
";
const SEASON_TEAM_COUNTS: &str = "
    SELECT t.season, CAST(COUNT(DISTINCT r.team_id) AS BIGINT) AS count
    FROM core_teamresult r JOIN core_tournament t ON t.id = r.tournament_id
    GROUP BY t.season
";

type AnonHtmlEntry = (Arc<web::AssetBundles>, Arc<str>);

pub(crate) struct CachedStats {
    page: minijinja::Value,
    anon_html: RwLock<Option<AnonHtmlEntry>>,
}

const PEOPLE_COLUMNS: &str = "CAST(d.id AS BIGINT) AS id, d.first_name, d.last_name,
    CAST(d.alias_group_id AS BIGINT) AS alias_group,
    CAST(s.id AS BIGINT) AS school_id, s.name AS school_name, CAST(c.count AS BIGINT) AS count";

const VIDEOS: &str = "
    WITH participations AS (
        SELECT pm_id AS debater_id FROM core_video
        UNION ALL SELECT mg_id FROM core_video
        UNION ALL SELECT lo_id FROM core_video
        UNION ALL SELECT mo_id FROM core_video
    ), counts AS (
        SELECT debater_id, COUNT(*) AS count FROM participations GROUP BY debater_id
    )
    SELECT {people}
    FROM counts c JOIN core_debater d ON d.id = c.debater_id LEFT JOIN core_school s ON s.id = d.school_id
    WHERE NOT d.synthetic AND NOT d.temporary
      AND LOWER(TRIM(TRIM(d.first_name) || ' ' || TRIM(d.last_name))) <> 'not recorded'
    ORDER BY c.count DESC, d.id LIMIT 10
";

fn script_json(rows: &[Value], columns: &[&str]) -> String {
    let objects = rows
        .iter()
        .map(|row| {
            let fields = columns
                .iter()
                .map(|column| format!(r#""{column}": {}"#, row[*column]))
                .collect::<Vec<_>>();
            format!("{{{}}}", fields.join(", "))
        })
        .collect::<Vec<_>>();
    format!("[{}]", objects.join(", "))
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

fn median(numbers: &mut [i64]) -> Value {
    let len = numbers.len();
    if len == 0 {
        return json!(0);
    }
    numbers.sort_unstable();
    let middle = len / 2;
    if len % 2 == 1 {
        json!(numbers[middle])
    } else {
        json!((numbers[middle - 1] + numbers[middle]) as f64 / 2.0)
    }
}

async fn school_table(pool: &AnyPool, hosted: bool) -> Result<Vec<Value>, ApiError> {
    let query = if hosted {
        "SELECT CAST(s.id AS BIGINT) AS id, s.name, CAST(COUNT(*) AS DOUBLE PRECISION) AS total
         FROM core_school s JOIN (
             SELECT id AS tournament_id, host_id AS school_id FROM core_tournament
             UNION SELECT tournament_id, school_id FROM core_tournament_co_hosts
         ) h ON h.school_id = s.id
         WHERE NOT s.temporary GROUP BY s.id, s.name ORDER BY COUNT(*) DESC, s.id LIMIT 10"
    } else {
        "SELECT CAST(s.id AS BIGINT) AS id, s.name, CAST(SUM(c.points) AS DOUBLE PRECISION) AS total
         FROM core_school s JOIN core_coty c ON c.school_id = s.id
         WHERE NOT s.temporary GROUP BY s.id, s.name ORDER BY SUM(c.points) DESC, s.id LIMIT 10"
    };
    let rows = sqlx::query(query).fetch_all(pool).await?;
    let mut values = Vec::new();
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let total: f64 = row.try_get("total")?;
        values.push(
            json!({"name":row.try_get::<&str,_>("name")?, "url":format!("/core/schools/{id}"),
              "tournament_count": total as i64, "total_coty_points": total}),
        );
    }
    Ok(values)
}

async fn attendance_table(pool: &AnyPool) -> Result<Vec<Value>, ApiError> {
    let mut conn = pool.acquire().await?;
    let mut team_members: std::collections::HashMap<i64, Vec<i64>> =
        std::collections::HashMap::with_capacity(8192);
    bulk::int_pairs(
        &mut conn,
        "SELECT COALESCE(group_concat(team_id || ',' || debater_id, ';'), '') FROM core_team_debaters",
        "SELECT COALESCE(string_agg(CAST(team_id AS TEXT) || ',' || CAST(debater_id AS TEXT), ';'), '') FROM core_team_debaters",
        |team_id, debater_id| {
            team_members.entry(team_id).or_default().push(debater_id);
        },
    )
    .await?;
    let mut attended: std::collections::HashMap<i64, std::collections::HashSet<i64>> =
        std::collections::HashMap::with_capacity(6500);
    bulk::int_pairs(
        &mut conn,
        "SELECT COALESCE(group_concat(debater_id || ',' || tournament_id, ';'), '') FROM (
            SELECT rs.debater_id, r.tournament_id FROM core_roundstats rs JOIN core_round r ON r.id = rs.round_id
            UNION ALL
            SELECT debater_id, tournament_id FROM core_speakerresult
        )",
        "SELECT COALESCE(string_agg(CAST(debater_id AS TEXT) || ',' || CAST(tournament_id AS TEXT), ';'), '') FROM (
            SELECT rs.debater_id, r.tournament_id FROM core_roundstats rs JOIN core_round r ON r.id = rs.round_id
            UNION ALL
            SELECT debater_id, tournament_id FROM core_speakerresult
        ) a",
        |debater_id, tournament_id| {
            attended.entry(debater_id).or_default().insert(tournament_id);
        },
    )
    .await?;
    bulk::int_pairs(
        &mut conn,
        "SELECT COALESCE(group_concat(team_id || ',' || tournament_id, ';'), '') FROM (
            SELECT team_id, tournament_id FROM core_teamresult
            UNION ALL SELECT gov_id, tournament_id FROM core_round
            UNION ALL SELECT opp_id, tournament_id FROM core_round
        )",
        "SELECT COALESCE(string_agg(CAST(team_id AS TEXT) || ',' || CAST(tournament_id AS TEXT), ';'), '') FROM (
            SELECT team_id, tournament_id FROM core_teamresult
            UNION ALL SELECT gov_id, tournament_id FROM core_round
            UNION ALL SELECT opp_id, tournament_id FROM core_round
        ) t",
        |team_id, tournament_id| {
            if let Some(members) = team_members.get(&team_id) {
                for &debater_id in members {
                    attended.entry(debater_id).or_default().insert(tournament_id);
                }
            }
        },
    )
    .await?;
    let mut ranked: Vec<(i64, usize)> = attended
        .into_iter()
        .map(|(id, events)| (id, events.len()))
        .collect();
    ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1));
    // Fetch enough top candidates to cover ties and synthetic/temporary exclusions.
    let cutoff = ranked.get(30).map_or(0, |(_, count)| *count);
    let candidate_ids: Vec<i64> = ranked
        .iter()
        .take_while(|(_, count)| *count >= cutoff)
        .map(|(id, _)| *id)
        .collect();
    if candidate_ids.is_empty() {
        return Ok(Vec::new());
    }
    let counts: std::collections::HashMap<i64, usize> = ranked.into_iter().collect();
    let mut candidates = Vec::new();
    for chunk in candidate_ids.chunks(200) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT CAST(d.id AS BIGINT) AS id, d.first_name, d.last_name,
             CAST(s.id AS BIGINT) AS school_id, s.name AS school_name
             FROM core_debater d LEFT JOIN core_school s ON s.id = d.school_id
             WHERE NOT d.synthetic AND NOT d.temporary AND d.id IN ({placeholders})"
        );
        let mut stmt = sqlx::query(AssertSqlSafe(sql));
        for id in chunk {
            stmt = stmt.bind(id);
        }
        for row in stmt.fetch_all(&mut *conn).await? {
            let id: i64 = row.try_get("id")?;
            let first: String = row.try_get("first_name")?;
            let last: String = row.try_get("last_name")?;
            let school = match row.try_get::<Option<i64>, _>("school_id")? {
                Some(sid) => {
                    json!({"name": row.try_get::<&str, _>("school_name")?, "url": format!("/core/schools/{sid}")})
                }
                None => Value::Null,
            };
            let count = counts.get(&id).copied().unwrap_or_default() as i64;
            candidates.push((count, last, first, id, school));
        }
    }
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    candidates.truncate(10);
    let ids: Vec<_> = candidates.iter().map(|row| row.3).collect();
    let schools = crate::affiliations::primary(&mut conn, Some(&ids)).await?;
    Ok(candidates
        .into_iter()
        .map(|(count, last, first, id, school)| {
            let school = schools.get(&id).map_or(school, |s| json!(s));
            json!({
                "name": format!("{first} {last}").trim(),
                "url": format!("/core/debaters/{id}"),
                "school": school,
                "tournament_count": count,
                "round_count": 0,
                "debater_list": [],
            })
        })
        .collect())
}

async fn people_table(pool: &AnyPool, rounds: bool) -> Result<Vec<Value>, ApiError> {
    if !rounds {
        return attendance_table(pool).await;
    }
    let query = VIDEOS.replace("{people}", PEOPLE_COLUMNS);
    let rows = sqlx::query(AssertSqlSafe(query)).fetch_all(pool).await?;
    let schools = crate::affiliations::for_rows(pool, &rows).await?;
    let mut values = Vec::new();
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let first: &str = row.try_get("first_name")?;
        let last: &str = row.try_get("last_name")?;
        let school = match schools.get(&id) {
            Some(s) => json!(s),
            None => match row.try_get::<Option<i64>, _>("school_id")? {
                Some(id) => {
                    json!({"name":row.try_get::<&str,_>("school_name")?, "url":format!("/core/schools/{id}")})
                }
                None => Value::Null,
            },
        };
        values.push(
            json!({"name":format!("{first} {last}").trim(), "url":format!("/core/debaters/{id}"),
            "school":school, "tournament_count":row.try_get::<i64,_>("count")?,
            "round_count": row.try_get::<i64,_>("count")?, "debater_list":[]}),
        );
    }
    Ok(values)
}

async fn team_table(pool: &AnyPool) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query("
        SELECT CAST(t.id AS BIGINT) AS id, t.name, CAST(COUNT(DISTINCT r.tournament_id) AS BIGINT) AS count
        FROM core_team t JOIN core_teamresult r ON r.team_id = t.id
        GROUP BY t.id, t.name ORDER BY COUNT(DISTINCT r.tournament_id) DESC, t.id LIMIT 10
    ").fetch_all(pool).await?;
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get("id"))
        .collect::<Result<_, _>>()?;
    let mut conn = pool.acquire().await?;
    let mut members_map = team_profile::members_for(&mut conn, &ids, "").await?;
    let mut values = Vec::with_capacity(rows.len());
    for row in rows {
        let id: i64 = row.try_get("id")?;
        values.push(
            json!({"name":row.try_get::<&str,_>("name")?, "url":format!("/core/teams/{id}"),
            "tournament_count":row.try_get::<i64,_>("count")?, "round_count":0, "school":null,
            "debater_list":members_map.remove(&id).unwrap_or_default()}),
        );
    }
    Ok(values)
}

#[derive(Default)]
struct Sizes {
    tournaments: usize,
    teams: Vec<i64>,
    novice: Vec<i64>,
}

async fn season_sizes(pool: &AnyPool) -> Result<(Vec<Value>, Vec<Value>), ApiError> {
    let rows = sqlx::query("
        SELECT season, CAST(num_teams AS BIGINT) AS teams, CAST(num_novice_debaters AS BIGINT) AS novice
        FROM core_tournament WHERE season >= '1997'
    ").fetch_all(pool).await?;
    let mut by_season = BTreeMap::<String, Sizes>::new();
    for row in rows {
        let season = row.try_get("season")?;
        let sizes = by_season.entry(season).or_default();
        sizes.tournaments += 1;
        let teams = row.try_get::<i64, _>("teams")?;
        let novice = row.try_get::<i64, _>("novice")?;
        if teams > 0 {
            sizes.teams.push(teams);
        }
        if novice > 0 {
            sizes.novice.push(novice);
        }
    }
    let mut averages = Vec::new();
    let mut medians = Vec::new();
    for (season, mut sizes) in by_season {
        let average = (!sizes.teams.is_empty())
            .then(|| sizes.teams.iter().sum::<i64>() as f64 / sizes.teams.len() as f64);
        averages.push(
            json!({"season":season,"tournament_count":sizes.tournaments,"avg_size":average,
            "median_size":sizes.tournaments}),
        );
        medians.push(json!({"season":season, "median_size":median(&mut sizes.teams), "median_novices":median(&mut sizes.novice)}));
    }
    Ok((averages, medians))
}

async fn data(pool: &AnyPool, season: i32) -> Result<Arc<CachedStats>, ApiError> {
    let (
        totals,
        season_list,
        debater_spans,
        team_counts_rows,
        toty_rows,
        (tournaments, medians),
        schools_by_tournament_count,
        schools_by_coty_points,
        debaters_by_tournament_count,
        debaters_by_round_count,
        teams_by_tournament_count,
    ) = tokio::try_join!(
        async { Ok::<_, ApiError>(sqlx::query(COUNTS).fetch_one(pool).await?) },
        async {
            Ok::<_, ApiError>(
                sqlx::query_scalar::<_, String>(SEASON_LIST)
                    .fetch_all(pool)
                    .await?,
            )
        },
        async { Ok::<_, ApiError>(sqlx::query(DEBATER_SPANS).fetch_all(pool).await?) },
        async { Ok::<_, ApiError>(sqlx::query(SEASON_TEAM_COUNTS).fetch_all(pool).await?) },
        async {
            Ok::<_, ApiError>(
                sqlx::query("SELECT season, CAST(SUM(points) AS DOUBLE PRECISION) AS total FROM core_toty WHERE points<>0 GROUP BY season ORDER BY season")
                    .fetch_all(pool)
                    .await?,
            )
        },
        season_sizes(pool),
        school_table(pool, true),
        school_table(pool, false),
        people_table(pool, false),
        people_table(pool, true),
        team_table(pool),
    )?;
    let total_debaters = totals.try_get::<i64, _>("debaters")?;
    let multi = totals.try_get::<i64, _>("multi")?;
    let percent = if total_debaters > 0 {
        format!("{:.1}", (multi as f64 / total_debaters as f64) * 100.0)
    } else {
        "0".into()
    };
    let average = totals
        .try_get::<Option<f64>, _>("average")?
        .map_or_else(|| "0".into(), |avg| format!("{avg:.1}"));
    let spans: Vec<(String, String, i64)> = debater_spans
        .iter()
        .map(|row| {
            Ok((
                row.try_get::<String, _>("first_season")?,
                row.try_get::<String, _>("latest_season")?,
                row.try_get::<i64, _>("count")?,
            ))
        })
        .collect::<Result<_, sqlx::Error>>()?;
    let team_counts: std::collections::HashMap<String, i64> = team_counts_rows
        .iter()
        .map(|row| {
            Ok((
                row.try_get::<String, _>("season")?,
                row.try_get::<i64, _>("count")?,
            ))
        })
        .collect::<Result<_, sqlx::Error>>()?;
    let mut debaters_by_season = Vec::with_capacity(season_list.len());
    let mut teams_by_season = Vec::with_capacity(season_list.len());
    for season in &season_list {
        let debaters: i64 = spans
            .iter()
            .filter(|(first, latest, _)| {
                first.as_str() <= season.as_str() && latest.as_str() >= season.as_str()
            })
            .map(|(_, _, count)| *count)
            .sum();
        let teams = team_counts.get(season).copied().unwrap_or_default();
        debaters_by_season.push(json!({"season": season, "count": debaters}));
        teams_by_season.push(json!({"season": season, "count": teams}));
    }
    let toty = toty_rows
        .iter()
        .map(|row| {
            Ok(json!({
                "season": row.try_get::<&str, _>("season")?,
                "total_points": row.try_get::<f64, _>("total")?,
            }))
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let payload = json!({
        "total_tournaments":totals.try_get::<i64,_>("tournaments")?,
        "total_debaters":total_debaters,"total_schools":totals.try_get::<i64,_>("schools")?,
        "total_teams":totals.try_get::<i64,_>("teams")?,
        "total_team_results":totals.try_get::<i64,_>("team_results")?,
        "total_speaker_results":totals.try_get::<i64,_>("speaker_results")?,
        "current_season":season.to_string(), "current_season_display":season_display(season),
        "avg_tournament_size":average,"multi_season_percentage":percent,
        "teams_with_multiple_tournaments":totals.try_get::<i64,_>("recurring")?,
        "debaters_by_season":script_json(&debaters_by_season, &["season", "count"]),
        "teams_by_season":script_json(&teams_by_season, &["season", "count"]),
        "toty_points_by_season":script_json(&toty, &["season", "total_points"]),
        "tournaments_by_season":script_json(&tournaments, &["season", "tournament_count", "avg_size", "median_size"]),
        "median_stats_by_season":script_json(&medians, &["season", "median_size", "median_novices"]),
        "schools_by_tournament_count":schools_by_tournament_count,
        "schools_by_coty_points":schools_by_coty_points,
        "debaters_by_tournament_count":debaters_by_tournament_count,
        "debaters_by_round_count":debaters_by_round_count,
        "teams_by_tournament_count":teams_by_tournament_count,
    });
    Ok(Arc::new(CachedStats {
        page: web::from_json(&payload),
        anon_html: RwLock::new(None),
    }))
}

pub(crate) async fn page(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let data = state
        .stats
        .try_get_with(
            crate::search::generation(&state).await,
            data(&state.pool, state.current_season),
        )
        .await;
    let Ok(data) = data else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let can_cache_html = !user.is_authenticated
        && uri.path() == "/stats/"
        && uri.query().is_none()
        && !state.cache_lifetime.is_zero();
    let bundles = state.bundles();
    if can_cache_html
        && let Ok(guard) = data.anon_html.read()
        && let Some((cached_bundles, html)) = guard.as_ref()
        && *cached_bundles == bundles
    {
        return ([(header::VARY, "Cookie")], Html(html.as_ref().to_owned())).into_response();
    }
    let common = web::base_context(&state, &user, &uri);
    let page = data.page.clone();
    match web::render_direct("core/stats.html", context! {..common, ..page}) {
        Ok(html) => {
            if can_cache_html && let Ok(mut guard) = data.anon_html.write() {
                *guard = Some((bundles, Arc::from(html.as_str())));
            }
            ([(header::VARY, "Cookie")], Html(html)).into_response()
        }
        Err(error) => {
            eprintln!("Statistics template failed: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
