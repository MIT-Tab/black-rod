//! What search engines list, and the one address they should know each page by.

use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use sqlx::AssertSqlSafe;

use crate::{ApiError, AppState, FIRST_SCORED_SEASON, is_django_integer, schedule};

/// Pages worth finding on their own. Their filtered, sorted and later pages are not.
/// A new public page stays out of search results until it is added here.
const PAGES: [&str; 16] = [
    "/live",
    "/standings/replay/",
    "/stats/",
    "/games/",
    "/bylaws/history/",
    "/core/debaters/",
    "/core/debaters/partnership-paths/",
    "/core/debaters/partnership-paths/network/",
    "/core/debaters/partnership-paths/stats/",
    "/core/schools/",
    "/core/teams/",
    "/core/tournaments/",
    "/core/schedules/",
    "/core/motions/",
    "/core/videos/",
    "/core/resources/",
];

/// Where each kind of record has its pages, and the public ones to name in the sitemap.
/// Team pages repeat their debaters' pages, so the sitemap sends searches to the debaters.
const RECORDS: [(&str, Option<&str>); 7] = [
    (
        "/core/debaters/",
        Some("core_debater x WHERE NOT x.synthetic AND NOT x.temporary"),
    ),
    (
        "/core/schools/",
        Some("core_school x WHERE NOT x.synthetic AND NOT x.temporary"),
    ),
    ("/core/teams/", None),
    (
        "/core/tournaments/",
        Some(
            "core_tournament x WHERE EXISTS (SELECT 1 FROM core_teamresult r WHERE r.tournament_id = x.id)
             OR EXISTS (SELECT 1 FROM core_speakerresult r WHERE r.tournament_id = x.id)",
        ),
    ),
    ("/core/motions/", Some("core_motion x")),
    (
        "/core/videos/",
        Some("core_video x WHERE x.permissions = 0"),
    ),
    (
        "/core/resources/",
        Some("core_resource x WHERE x.viewing_permission = 0"),
    ),
];

fn standings(season: i32, current: i32) -> String {
    if season == current {
        "/".to_owned()
    } else {
        format!("/?season={season}")
    }
}

/// The path search engines should file this page under, or `None` to leave it out of results.
/// A record's page has one listing however it is filtered.
fn listed(uri: &Uri, current_season: i32) -> Option<String> {
    let path = uri.path();
    let query = uri.query().unwrap_or_default();
    if path == "/" {
        let season = schedule::requested_season(query, current_season);
        return Some(standings(season, current_season));
    }
    let record = RECORDS
        .iter()
        .any(|(kind, _)| path.strip_prefix(kind).is_some_and(is_django_integer));
    let bylaws_change = path
        .strip_prefix("/bylaws/history/")
        .and_then(|rest| rest.strip_suffix('/'))
        .is_some_and(|slug| !slug.contains('/'));
    (record || bylaws_change || (query.is_empty() && PAGES.contains(&path)))
        .then(|| path.to_owned())
}

impl AppState {
    /// Only the configured origin will do. Cached pages must not repeat a visitor's Host header.
    pub(crate) fn canonical_url(&self, uri: &Uri) -> Option<String> {
        let origin = self.public_origin.as_deref()?;
        listed(uri, self.current_season).map(|path| format!("{origin}{path}"))
    }
}

/// Keeps API replies, sign-in pages and filtered lists out of search results.
/// A search engine has to read a page to see this, so robots.txt must go on allowing them.
pub(crate) async fn label_unlisted(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let asset = path.starts_with("/static/") || path.starts_with("/django-summernote/");
    let label = if asset || listed(request.uri(), state.current_season).is_some() {
        None
    } else if path.starts_with("/api/") || path.starts_with("/llm/") {
        // Each reply holds the addresses of hundreds more.
        Some("noindex, nofollow")
    } else {
        Some("noindex")
    };
    let mut response = next.run(request).await;
    if let Some(label) = label
        && !response.headers().contains_key(header::LOCATION)
    {
        response
            .headers_mut()
            .insert("x-robots-tag", HeaderValue::from_static(label));
    }
    response
}

pub(crate) async fn robots(State(state): State<AppState>, headers: HeaderMap) -> String {
    let mut rules = "User-agent: *\nAllow: /".to_owned();
    if let Some(origin) = state.origin(&headers) {
        rules.push_str(&format!("\nSitemap: {origin}/sitemap.xml"));
    }
    rules
}

pub(crate) async fn sitemap(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(origin) = state.origin(&headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(paths) = sitemap_paths(&state).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for path in paths {
        xml.push_str(&format!("<url><loc>{origin}{path}</loc></url>\n"));
    }
    xml.push_str("</urlset>\n");
    ([(header::CONTENT_TYPE, "application/xml")], xml).into_response()
}

async fn sitemap_paths(state: &AppState) -> Result<Vec<String>, ApiError> {
    let mut paths: Vec<_> = (FIRST_SCORED_SEASON..=state.current_season)
        .rev()
        .map(|season| standings(season, state.current_season))
        .collect();
    paths.extend(PAGES.map(str::to_owned));
    for (kind, source) in RECORDS {
        let Some(source) = source else { continue };
        let query = format!("SELECT CAST(x.id AS BIGINT) FROM {source} ORDER BY x.id");
        let ids: Vec<i64> = sqlx::query_scalar(AssertSqlSafe(query))
            .fetch_all(&state.pool)
            .await?;
        paths.extend(ids.into_iter().map(|id| format!("{kind}{id}")));
    }
    Ok(paths)
}
