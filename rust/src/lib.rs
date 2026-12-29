/// The season of the first National Championship, held in spring 1981.
pub(crate) const FIRST_SEASON: i32 = 1980;
/// The first season with standings. Earlier seasons keep only the places on record.
/// The league published 1996-97 as places without points, so those rows hold 0.
pub(crate) const FIRST_SCORED_SEASON: i32 = 1996;
/// The first season on the current points scale. Earlier standings stay as the
/// league published them and are never recalculated.
pub(crate) const FIRST_RESCORED_SEASON: i32 = 2005;

pub(crate) fn rescored(season: &str) -> bool {
    season
        .split('-')
        .next()
        .and_then(|year| year.parse::<i32>().ok())
        .is_none_or(|year| year >= FIRST_RESCORED_SEASON)
}

mod account;
mod admin;
mod affiliations;
mod agent;
mod autocomplete;
mod bulk;
mod bylaws;
mod cache;
mod commands;
pub use commands::HELP as COMMAND_HELP;
mod claims;
mod debater_profile;
mod decimal;
mod delete_relations;
mod diagnostics;
mod directory;
mod discovery;
mod django_date;
mod django_json;
mod elo;
mod entity_delete;
mod entity_forms;
mod exports;
mod flash;
mod forum_publication;
pub use forum_publication::ForumPublication;
mod generated_code;
mod immaculate;
mod indexing;
mod link_race;
mod live;
mod login;
mod memberships;
mod merge_requests;
pub mod migrations;
mod motion;
pub use live::Live;
mod doty;
mod drf;
mod oauth;
mod outreach;
mod partnership;
mod password;
mod scheduling;
pub use oauth::OAuth;
mod points;
mod private_api;
mod recent_results;
mod replay;
mod resource;
mod round_contract;
mod routing;
pub use private_api::PrivateTokens;
pub use routing::app;
mod schedule;
mod school_admin;
mod school_profile;
mod schools;
mod search;
mod session;
mod site_admin;
mod sso;
pub use sso::Sso;
pub use sso::install_global as install_global_sso;
mod standings;
mod stats;
mod summernote;
mod tab_cards;
mod tag_filter;
mod team_profile;
mod tournament_import;
mod tournament_profile;
mod upload_file;
mod video;
mod web;

use std::{
    io::Write,
    net::SocketAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use axum::{
    Json,
    body::Bytes,
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use moka::future::Cache;
use serde_json::json;
use sqlx::AnyPool;

const OTY_GUIDE: &str = include_str!("../assets/oty_guide.txt");
const OTY_GUIDE_PATH: &str = "rust/assets/oty_guide.txt";
pub(crate) const PUBLIC_HTML_CACHE_CONTROL: &str = "public, max-age=0, must-revalidate";
const API_HEADERS: [(header::HeaderName, &str); 2] = [
    (header::VARY, "Accept, Cookie"),
    (header::ALLOW, "GET, HEAD, OPTIONS"),
];

pub fn verify_release(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let manifest = std::fs::read(root.join("webpack-stats.json"))?;
    let stats: serde_json::Value = serde_json::from_slice(&manifest)?;
    let bundles = stats["chunks"]["main"]
        .as_array()
        .filter(|bundles| !bundles.is_empty())
        .ok_or("The release contains no main webpack bundles.")?;
    if stats["status"] != "done"
        || bundles.iter().any(|entry| {
            entry.as_str().is_none_or(|name| {
                !matches!(
                    Path::new(name).components().collect::<Vec<_>>().as_slice(),
                    [std::path::Component::Normal(_)]
                ) || !root
                    .join("apda/assets/webpack_bundles")
                    .join(name)
                    .is_file()
            })
        })
    {
        return Err("The release webpack manifest names missing or invalid bundles.".into());
    }
    if web::bundles(&root.join("webpack-stats.json"), true)?
        .scripts
        .is_empty()
    {
        return Err("The release contains no main JavaScript bundles.".into());
    }
    if !root.join(OTY_GUIDE_PATH).is_file() {
        return Err("The release is missing the OTY guide metadata source.".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Endpoint {
    Directory(schools::Directory),
    Schedule(i32),
}

struct WatchedWebpack {
    path: std::path::PathBuf,
    bundles: std::sync::RwLock<Arc<web::AssetBundles>>,
}

#[derive(Clone, Copy)]
pub(crate) enum CacheStatus {
    Hit,
    Miss,
}

pub(crate) struct CachedHtml {
    pub(crate) html: Bytes,
    pub(crate) gzip: Option<Bytes>,
    etag: header::HeaderValue,
}

/// What a visitor's request says about the copy of a page it can accept.
pub(crate) struct PageRequest {
    gzip: bool,
    known: Vec<header::HeaderValue>,
}

impl PageRequest {
    pub(crate) fn new(headers: &HeaderMap) -> Self {
        Self {
            gzip: routing::protocol::accepts_gzip(headers),
            known: headers
                .get_all(header::IF_NONE_MATCH)
                .iter()
                .cloned()
                .collect(),
        }
    }

    fn has(&self, etag: &header::HeaderValue) -> bool {
        let opaque = |tag: &str| tag.trim().trim_start_matches("W/").to_owned();
        let Ok(etag) = etag.to_str().map(opaque) else {
            return false;
        };
        self.known
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .any(|tag| tag.trim() == "*" || opaque(tag) == etag)
    }
}

impl CachedHtml {
    pub(crate) fn new(html: Bytes) -> Self {
        let gzip = (html.len() >= 1024).then(|| gzip_bytes(&html)).flatten();
        // Weak, because the compressed and plain copies share it.
        let digest = ring::digest::digest(&ring::digest::SHA256, &html);
        let etag = format!("W/\"{}\"", hex::encode(&digest.as_ref()[..16]))
            .parse()
            .expect("a hexadecimal tag is a valid header");
        Self { html, gzip, etag }
    }

    pub(crate) fn byte_weight(&self) -> u32 {
        let total = self.html.len() + self.gzip.as_ref().map_or(0, Bytes::len);
        u32::try_from(total).unwrap_or(u32::MAX)
    }

    pub(crate) fn to_response(&self, request: &PageRequest, status: CacheStatus) -> Response {
        if request.has(&self.etag) {
            let mut response = (
                StatusCode::NOT_MODIFIED,
                [
                    (header::CACHE_CONTROL, PUBLIC_HTML_CACHE_CONTROL),
                    (header::VARY, "Cookie, Accept-Encoding"),
                ],
            )
                .into_response();
            response
                .headers_mut()
                .insert(header::ETAG, self.etag.clone());
            response.extensions_mut().insert(status);
            return response;
        }
        let (body, compressed) = if request.gzip
            && let Some(gzip) = &self.gzip
        {
            (gzip.clone(), true)
        } else {
            (self.html.clone(), false)
        };
        let mut response = axum::response::Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CACHE_CONTROL, PUBLIC_HTML_CACHE_CONTROL)
            .header(header::ETAG, self.etag.clone())
            .header(
                header::VARY,
                if compressed {
                    "Cookie, Accept-Encoding"
                } else {
                    "Cookie"
                },
            )
            .body(axum::body::Body::from(body))
            .expect("valid cached HTML response");
        if compressed {
            response.headers_mut().insert(
                header::CONTENT_ENCODING,
                header::HeaderValue::from_static("gzip"),
            );
        }
        response.extensions_mut().insert(status);
        response
    }
}

pub(crate) fn gzip_bytes(input: &[u8]) -> Option<Bytes> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(input).ok()?;
    let compressed = encoder.finish().ok()?;
    (compressed.len() < input.len()).then(|| Bytes::from(compressed))
}

type HomeHtmlKey = (
    uuid::Uuid,
    i32,
    String,
    &'static str,
    Arc<web::AssetBundles>,
);
type PageHtmlKey = (
    u64,
    Option<search::SearchGeneration>,
    String,
    Arc<web::AssetBundles>,
);

#[derive(Clone)]
pub struct AppState {
    pool: AnyPool,
    secret: Option<Arc<[u8]>>,
    private_tokens: Arc<PrivateTokens>,
    oauth: Option<Arc<OAuth>>,
    sso: Option<Arc<Sso>>,
    live: Option<Arc<Live>>,
    bylaws: Arc<bylaws::Bylaws>,
    forum_publication: Option<Arc<ForumPublication>>,
    bundles: Arc<web::AssetBundles>,
    watched_webpack: Option<Arc<WatchedWebpack>>,
    current_season: i32,
    debater_tab_cards: bool,
    tournament_tab_card_search: bool,
    debater_partner_chart: bool,
    public_origin: Option<String>,
    trusted_proxy: Option<std::net::IpAddr>,
    allowed_hosts: Option<Arc<[String]>>,
    pub(crate) release_root: Arc<Path>,
    guide_modified: Option<String>,
    public_json: Cache<(String, Endpoint), cache::CachedBody>,
    memcached: Option<cache::Memcached>,
    elo: elo::Cache,
    merge_suggestions: admin::merge_suggestions::Cache,
    synthetic_suggestions: admin::synthetic::suggestions::Cache,
    cache_lifetime: Duration,
    import_cache: tournament_import::source::Cache,
    standings: Cache<(uuid::Uuid, String, i32), Arc<standings::Boards>>,
    standings_json: Cache<(uuid::Uuid, String, String), cache::CachedBody>,
    replay: Cache<(uuid::Uuid, String, i32), Arc<replay::Replay>>,
    home: Cache<(uuid::Uuid, i32), Arc<standings::Boards>>,
    home_html: Cache<HomeHtmlKey, Arc<CachedHtml>>,
    page_html: Cache<PageHtmlKey, Arc<CachedHtml>>,
    link_race: Cache<(u64, search::SearchGeneration), Arc<link_race::Graph>>,
    page_html_generation: Arc<AtomicU64>,
    next_board: Arc<immaculate::practice::NextBoard>,
    grid_archive: Arc<immaculate::archive::Index>,
    stats: Cache<search::SearchGeneration, Arc<stats::CachedStats>>,
    recent_results: Cache<bool, Arc<String>>,
    search_marker: Option<Arc<str>>,
    search: Cache<search::SearchGeneration, Arc<search::SearchIndex>>,
    partnership_stats: Arc<partnership::stats::Cache>,
    claim_limits: claims::Limits,
    account_limits: account::limits::Limits,
    school_admin_limits: school_admin::debater::Limits,
    snapshots: Cache<(uuid::Uuid, String, i32, String), Arc<standings::Boards>>,
}

impl AppState {
    pub fn new(pool: AnyPool, current_season: i32) -> Self {
        Self::with_cache_lifetime(pool, current_season, Duration::from_secs(300))
    }

    pub fn with_cache_lifetime(pool: AnyPool, current_season: i32, lifetime: Duration) -> Self {
        let search_marker = search::database_marker(&pool).map(Arc::from);
        let search = Cache::builder()
            .max_capacity(1)
            .time_to_live(lifetime.min(Duration::from_secs(300)));
        Self {
            pool,
            secret: None,
            private_tokens: Arc::default(),
            oauth: None,
            sso: None,
            live: None,
            bylaws: Arc::new(bylaws::Bylaws::from_env()),
            forum_publication: None,
            bundles: Arc::default(),
            watched_webpack: None,
            current_season,
            debater_tab_cards: false,
            tournament_tab_card_search: false,
            debater_partner_chart: false,
            public_origin: None,
            trusted_proxy: None,
            allowed_hosts: None,
            release_root: Arc::from(Path::new("")),
            guide_modified: None,
            snapshots: Cache::builder()
                .time_to_live(lifetime)
                .max_capacity(12)
                .build(),
            stats: Cache::builder()
                .time_to_live(if lifetime.is_zero() {
                    Duration::ZERO
                } else {
                    Duration::from_secs(3600)
                })
                .max_capacity(1)
                .build(),
            search_marker,
            search: search.build(),
            recent_results: Cache::builder()
                .time_to_live(if lifetime.is_zero() {
                    Duration::ZERO
                } else {
                    Duration::from_secs(86_400)
                })
                .max_capacity(2)
                .build(),
            home: Cache::builder()
                .time_to_live(lifetime)
                .max_capacity(24)
                .build(),
            home_html: Cache::builder()
                .time_to_live(lifetime)
                .weigher(|_, html: &Arc<CachedHtml>| html.byte_weight())
                .max_capacity(16 * 1024 * 1024)
                .build(),
            page_html: Cache::builder()
                .time_to_live(lifetime)
                .weigher(|_, html: &Arc<CachedHtml>| html.byte_weight())
                .max_capacity(32 * 1024 * 1024)
                .build(),
            link_race: Cache::builder()
                .time_to_live(lifetime.min(Duration::from_secs(300)))
                .max_capacity(1)
                .build(),
            page_html_generation: Arc::new(AtomicU64::new(1)),
            next_board: Arc::new(immaculate::practice::NextBoard::new(!lifetime.is_zero())),
            grid_archive: Default::default(),
            replay: Cache::builder()
                .time_to_live(lifetime)
                .max_capacity(12)
                .build(),
            standings: Cache::builder()
                .time_to_live(lifetime)
                .max_capacity(24)
                .build(),
            standings_json: Cache::builder()
                .time_to_live(lifetime)
                .weigher(|_, body: &cache::CachedBody| body.byte_weight())
                .max_capacity(32 * 1024 * 1024)
                .build(),
            public_json: Cache::builder()
                .expire_after(cache::BodyExpiry)
                .weigher(|_, body: &cache::CachedBody| body.byte_weight())
                .max_capacity(16 * 1024 * 1024)
                .build(),
            memcached: None,
            elo: elo::Cache::new(!lifetime.is_zero()),
            merge_suggestions: admin::merge_suggestions::cache(!lifetime.is_zero()),
            synthetic_suggestions: admin::synthetic::suggestions::Cache::new(!lifetime.is_zero()),
            partnership_stats: Arc::default(),
            account_limits: account::limits::cache(),
            claim_limits: Cache::builder()
                .time_to_live(Duration::from_secs(86_400))
                .max_capacity(4096)
                .build(),
            school_admin_limits: Cache::builder()
                .time_to_live(Duration::from_secs(86_400))
                .max_capacity(4096)
                .build(),
            cache_lifetime: lifetime,
            import_cache: tournament_import::source::Cache::new(),
        }
        .with_release_root(Path::new(""))
    }

    pub fn with_release_root(mut self, root: &Path) -> Self {
        self.guide_modified = root
            .join(OTY_GUIDE_PATH)
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .map(|time| DateTime::<Utc>::from(time).date_naive().to_string());
        self.release_root = Arc::from(root);
        self
    }

    pub fn with_debater_profile_features(mut self, tab_cards: bool, partner_chart: bool) -> Self {
        self.debater_tab_cards = tab_cards;
        self.debater_partner_chart = partner_chart;
        self
    }

    pub fn with_tournament_tab_card_search(mut self, enabled: bool) -> Self {
        self.tournament_tab_card_search = enabled;
        self
    }

    pub fn with_memcached(mut self, address: SocketAddr) -> Self {
        self.memcached = Some(cache::Memcached::new(address));
        self
    }

    pub fn with_session_secret(mut self, secret: String) -> Self {
        self.secret = Some(Arc::from(secret.into_bytes()));
        self
    }

    pub fn with_bylaws(mut self, bylaws: bylaws::Bylaws) -> Self {
        self.bylaws = Arc::new(bylaws);
        self
    }

    /// Starts loading the bylaws history in the background. Only the server should call this.
    pub fn preload_bylaws(&self) {
        self.bylaws.preload();
    }

    pub fn with_live(mut self, live: Live) -> Self {
        self.live = Some(Arc::new(live));
        self
    }

    pub fn with_oauth(mut self, oauth: OAuth) -> Self {
        self.oauth = Some(Arc::new(oauth));
        self
    }

    pub fn with_private_tokens(mut self, tokens: PrivateTokens) -> Self {
        self.private_tokens = Arc::new(tokens);
        self
    }

    pub fn with_webpack_stats(mut self, path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        self.bundles = Arc::new(web::bundles(path, false)?);
        Ok(self)
    }

    pub fn with_production_webpack_stats(
        mut self,
        path: &Path,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let bundles = web::bundles(path, true)
            .map_err(|error| format!("Could not load production webpack stats: {error}"))?;
        if bundles.scripts.is_empty() {
            return Err("Production webpack stats has no main JavaScript assets.".into());
        }
        self.bundles = Arc::new(bundles);
        Ok(self)
    }

    pub fn watch_webpack_stats(mut self, path: &Path) -> Self {
        self.watched_webpack = Some(Arc::new(WatchedWebpack {
            path: path.to_owned(),
            bundles: std::sync::RwLock::new(Arc::new(
                web::bundles(path, false).unwrap_or_default(),
            )),
        }));
        self
    }

    pub(crate) fn bundles(&self) -> Arc<web::AssetBundles> {
        if let Some(watch) = &self.watched_webpack {
            if let Ok(bundles) = web::bundles(&watch.path, false)
                && let Ok(mut current) = watch.bundles.write()
            {
                if **current != bundles {
                    *current = Arc::new(bundles);
                }
                return current.clone();
            }
            if let Ok(current) = watch.bundles.read() {
                return current.clone();
            }
        }
        self.bundles.clone()
    }

    pub(crate) fn page_html_generation(&self) -> u64 {
        self.page_html_generation.load(Ordering::Acquire)
    }

    pub(crate) fn invalidate_page_html(&self) {
        self.page_html_generation.fetch_add(1, Ordering::AcqRel);
        self.page_html.invalidate_all();
        self.link_race.invalidate_all();
    }

    pub async fn refresh_tournament_sources(&self) -> Result<usize, &'static str> {
        tournament_import::refresh_sources(self).await
    }

    pub fn with_trusted_proxy(mut self, address: std::net::IpAddr) -> Self {
        self.trusted_proxy = Some(address);
        self
    }

    pub fn with_sso(mut self, sso: Sso) -> Self {
        self.sso = Some(Arc::new(sso));
        self
    }

    pub fn with_shared_sso(mut self, sso: Arc<Sso>) -> Self {
        self.sso = Some(sso);
        self
    }

    pub fn with_public_origin(mut self, origin: &str) -> Result<Self, &'static str> {
        let url = url::Url::parse(origin).map_err(|_| "Invalid Black Rod public origin")?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || url.path() != "/"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("Black Rod public origin must be an HTTP or HTTPS origin");
        }
        self.public_origin = Some(url.origin().ascii_serialization());
        Ok(self)
    }

    pub fn with_allowed_hosts(mut self, hosts: &str) -> Self {
        self.allowed_hosts = Some(
            hosts
                .split(',')
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(str::to_ascii_lowercase)
                .collect::<Arc<[_]>>(),
        );
        self
    }

    fn host_allowed(&self, headers: &HeaderMap) -> bool {
        let Some(allowed) = &self.allowed_hosts else {
            return true;
        };
        let Some(host) = headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        if host.contains('@') {
            return false;
        }
        let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
            return false;
        };
        let host = authority.host().trim_end_matches('.').to_ascii_lowercase();
        allowed.iter().any(|rule| {
            rule == "*"
                || *rule == host
                || rule
                    .strip_prefix('.')
                    .is_some_and(|domain| host == domain || host.ends_with(rule))
        })
    }

    fn origin(&self, headers: &HeaderMap) -> Option<String> {
        if self.public_origin.is_some() {
            return self.public_origin.clone();
        }
        let host = headers.get(header::HOST)?.to_str().ok()?;
        let authority = host.parse::<axum::http::uri::Authority>().ok()?;
        (!host.contains('@') && !authority.host().is_empty()).then(|| format!("http://{host}"))
    }
}

fn is_django_integer(raw: &str) -> bool {
    !raw.is_empty() && raw.bytes().all(|byte| byte.is_ascii_digit())
}

fn django_int(value: &serde_json::Value) -> Option<i64> {
    if let Some(number) = value.as_i64() {
        return Some(number);
    }
    if let Some(value) = value.as_bool() {
        return Some(i64::from(value));
    }
    if let Some(number) = value.as_f64() {
        return ((i64::MIN as f64..i64::MAX as f64).contains(&number)).then_some(number as i64);
    }
    let source = value.as_str()?.trim();
    if let Ok(number) = source.parse::<i64>() {
        return Some(number);
    }
    let negative = source.starts_with('-');
    let source = source.strip_prefix(['+', '-']).unwrap_or(source);
    let mut result = 0_i64;
    for segment in source.split('_') {
        if segment.is_empty() {
            return None;
        }
        for ch in segment.chars() {
            let digit = decimal_digit(ch)?;
            let digit = if negative { -digit } else { digit };
            result = result.checked_mul(10)?.checked_add(digit)?;
        }
    }
    Some(result)
}

fn decimal_digit(ch: char) -> Option<i64> {
    if let Some(digit) = ch.to_digit(10) {
        return Some(i64::from(digit));
    }
    static DECIMAL: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\p{Nd}$").expect("decimal digit pattern"));
    let is_decimal = |ch: char| DECIMAL.is_match(ch.encode_utf8(&mut [0; 4]));
    if !is_decimal(ch) {
        return None;
    }
    // Unicode decimal digit sets are contiguous blocks of ten, beginning at zero.
    let point = u32::from(ch);
    let start = (0..point)
        .rev()
        .take_while(|&point| char::from_u32(point).is_some_and(is_decimal))
        .count();
    Some((start % 10) as i64)
}

async fn oty_guide() -> &'static str {
    OTY_GUIDE.trim()
}

async fn oty_guide_options() -> Response {
    options(
        "Oty Guide Api",
        "Expose the OTY scoring explainer in a machine-readable format.",
    )
}

async fn oty_guide_api(
    State(state): State<AppState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let Some(origin) = state.origin(&headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let path = uri.path_and_query().map(|p| p.as_str()).unwrap_or_default();
    let season = state.current_season;
    let api_path = "/api/oty-guide/";
    api_response(Json(json!({
        "title": "APDA OTY Scoring Guide",
        "season": season.to_string(),
        "season_display": schedule::season_display(season),
        "format": "markdown",
        "body": OTY_GUIDE.trim(),
        "last_modified": state.guide_modified,
        "links": {
            "plain_text": format!("{origin}/llm/oty-guide/"),
            "llm_proxy": schedule::proxy_url(&origin, api_path),
            "self": schedule::proxy_url(&origin, path),
        },
    })))
}

fn api_response(body: impl IntoResponse) -> Response {
    (API_HEADERS, body).into_response()
}

fn json_error(status: StatusCode, detail: &str) -> Response {
    api_response((status, Json(json!({ "detail": detail }))))
}

fn options(name: &str, description: &str) -> Response {
    api_response(Json(json!({
        "name": name,
        "description": description,
        "renders": ["application/json", "text/html"],
        "parses": ["application/json", "application/x-www-form-urlencoded", "multipart/form-data"],
    })))
}

#[derive(Debug)]
enum ApiError {
    NotFound(&'static str),
    Database,
    Constraint,
    Serialization,
    InvalidStoredDate,
    QuotaUnavailable,
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        diagnostics::remember_database(&error);
        eprintln!("API query failed: {error}");
        Self::Database
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(error: serde_json::Error) -> Self {
        diagnostics::remember_json(&error);
        eprintln!("API response encoding failed: {error}");
        Self::Serialization
    }
}

async fn cached_json(state: AppState, headers: HeaderMap, item: Endpoint, path: &str) -> Response {
    let Some(origin) = state.origin(&headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let output = state
        .public_json
        .try_get_with((origin.clone(), item), async {
            let remote = state
                .memcached
                .as_ref()
                .filter(|_| !state.cache_lifetime.is_zero())
                .map(|cache| (cache, cache::Memcached::key("directory", &origin, item)));
            if let Some((cache, key)) = &remote
                && let Some(body) = cache.get(key).await
            {
                return Ok(body);
            }
            let body = match item {
                Endpoint::Directory(directory) => directory.json(&state, &origin).await,
                Endpoint::Schedule(season) => schedule::json(&state, &origin, season, path).await,
            };
            let body = Bytes::from(body?);
            if let Some((cache, key)) = &remote {
                cache.set(key, &body, state.cache_lifetime).await;
            }
            Ok(cache::CachedBody::new(body, state.cache_lifetime))
        })
        .await;
    match output {
        Ok(body) => body.into_response(),
        Err(error) => match *error {
            ApiError::NotFound(detail) => json_error(StatusCode::NOT_FOUND, detail),
            _ => json_error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error."),
        },
    }
}
