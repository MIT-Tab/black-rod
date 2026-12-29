use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock},
};

use axum::{
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use minijinja::context;
use regex::Regex;
use serde::Serialize;
use sqlx::AnyPool;

use crate::{ApiError, AppState, bulk, session, web};

static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}\p{N}_]+(\.?[\p{L}\p{N}_]+)*").expect("valid search tokenizer")
});
static PHRASES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""[^"\n]*""#).expect("valid search phrase regex"));
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "for", "from", "have", "if", "in",
    "is", "it", "may", "not", "of", "on", "or", "tbd", "that", "the", "this", "to", "us", "we",
    "when", "will", "with", "yet", "you", "your",
];
const PAGE_SIZE: usize = 20;
const SOURCE_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(
        CAST(d.id AS BIGINT), TRIM(d.first_name || ' ' || d.last_name),
        CAST(s.id AS BIGINT), s.name, CASE WHEN d.recovered THEN 1 ELSE 0 END
    )), '[]')
    FROM core_debater d LEFT JOIN core_school s ON s.id = d.school_id
    WHERE NOT d.temporary AND NOT d.synthetic
";
const SOURCE_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(
        CAST(d.id AS BIGINT), TRIM(d.first_name || ' ' || d.last_name),
        CAST(s.id AS BIGINT), s.name, CASE WHEN d.recovered THEN 1 ELSE 0 END
    )), '[]'::json) AS TEXT)
    FROM core_debater d LEFT JOIN core_school s ON s.id = d.school_id
    WHERE NOT d.temporary AND NOT d.synthetic
";

#[inline]
fn is_ascii_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn push_terms_cached(
    input: &str,
    out: &mut Vec<String>,
    stems: &mut HashMap<String, String>,
    scratch: &mut String,
) {
    if input.is_ascii() {
        let bytes = input.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        while i < len {
            while i < len && !is_ascii_word(bytes[i]) {
                i += 1;
            }
            if i >= len {
                break;
            }
            let start = i;
            loop {
                while i < len && is_ascii_word(bytes[i]) {
                    i += 1;
                }
                if i + 1 < len && bytes[i] == b'.' && is_ascii_word(bytes[i + 1]) {
                    i += 1;
                } else {
                    break;
                }
            }
            let word = &input[start..i];
            if word.len() < 2 {
                continue;
            }
            scratch.clear();
            scratch.push_str(word);
            scratch.make_ascii_lowercase();
            if STOP_WORDS.binary_search(&scratch.as_str()).is_ok() {
                continue;
            }
            if let Some(stemmed) = stems.get(scratch.as_str()) {
                out.push(stemmed.clone());
            } else {
                let stemmed = porter_stemmer::stem(scratch);
                stems.insert(scratch.clone(), stemmed.clone());
                out.push(stemmed);
            }
        }
        return;
    }
    for word in TOKENS.find_iter(input) {
        let term = word.as_str().to_lowercase();
        if term.chars().count() < 2 || STOP_WORDS.binary_search(&term.as_str()).is_ok() {
            continue;
        }
        if let Some(stemmed) = stems.get(term.as_str()) {
            out.push(stemmed.clone());
        } else {
            let stemmed = porter_stemmer::stem(&term);
            stems.insert(term, stemmed.clone());
            out.push(stemmed);
        }
    }
}

fn terms(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stems = HashMap::new();
    let mut scratch = String::new();
    push_terms_cached(input, &mut out, &mut stems, &mut scratch);
    out
}

#[derive(PartialEq, Eq, Hash)]
struct Clause {
    phrase: bool,
    negative: bool,
    terms: Vec<String>,
}

fn parse(input: &str, allow_exclusions: bool) -> Vec<Clause> {
    fn unquoted(out: &mut Vec<Clause>, text: &str, allow_exclusions: bool) {
        for word in text.split_whitespace() {
            let negative = allow_exclusions && word.starts_with('-') && word.len() > 1;
            let analyzed = terms(if negative { &word[1..] } else { word });
            out.extend(analyzed.into_iter().map(|term| Clause {
                phrase: false,
                negative,
                terms: vec![term],
            }));
        }
    }
    let mut clauses = Vec::new();
    let mut end = 0;
    for phrase in PHRASES.find_iter(input) {
        unquoted(&mut clauses, &input[end..phrase.start()], allow_exclusions);
        let text = phrase.as_str();
        let terms = terms(&text[1..text.len() - 1]);
        if !terms.is_empty() {
            clauses.push(Clause {
                phrase: true,
                negative: false,
                terms,
            });
        }
        end = phrase.end();
    }
    unquoted(&mut clauses, &input[end..], allow_exclusions);
    // The reference query optimizer combines repeated terms.
    let mut seen = HashSet::new();
    clauses.retain(|clause| seen.insert((clause.phrase, clause.negative, clause.terms.clone())));
    clauses
}

#[derive(Serialize)]
struct School {
    name: String,
    url: String,
}

#[derive(Serialize)]
struct Record {
    id: i64,
    name: String,
    url: String,
    school: Option<School>,
    recorded_school: Option<School>,
    recovered: bool,
    #[serde(skip)]
    terms: Vec<String>,
}

#[derive(Default)]
pub(crate) struct SearchIndex {
    records: Vec<Record>,
    postings: HashMap<String, Vec<usize>>,
    average_length: f64,
}

impl SearchIndex {
    async fn load(pool: &AnyPool) -> Result<Self, ApiError> {
        type RawDebater = (i64, String, Option<i64>, Option<String>, i64);
        let mut conn = pool.acquire().await?;
        let mut rows: Vec<RawDebater> =
            bulk::json_rows(&mut conn, SOURCE_SQLITE, SOURCE_POSTGRES).await?;
        let mut primary = crate::affiliations::primary(&mut conn, None).await?;
        drop(conn);
        rows.sort_unstable_by_key(|row| row.0);
        let mut result = Self {
            records: Vec::with_capacity(rows.len()),
            postings: HashMap::with_capacity(rows.len()),
            average_length: 0.0,
        };
        let mut stems: HashMap<String, String> = HashMap::with_capacity(4096);
        let mut school_terms: HashMap<i64, Vec<String>> = HashMap::with_capacity(256);
        let mut school_urls: HashMap<i64, String> = HashMap::with_capacity(256);
        let mut scratch = String::with_capacity(32);
        let mut total = 0_usize;
        for (id, name, school_id, school_name, recovered) in rows {
            let mut school = match (school_id, school_name) {
                (Some(school_id), Some(school_name)) => {
                    let url = school_urls
                        .entry(school_id)
                        .or_insert_with(|| format!("/core/schools/{school_id}"))
                        .clone();
                    Some(School {
                        name: school_name,
                        url,
                    })
                }
                _ => None,
            };
            let mut document = Vec::with_capacity(6);
            push_terms_cached(&name, &mut document, &mut stems, &mut scratch);
            if let (Some(school_id), Some(school)) = (school_id, &school) {
                let cached = school_terms.entry(school_id).or_insert_with(|| {
                    let mut out = Vec::with_capacity(4);
                    push_terms_cached(&school.name, &mut out, &mut stems, &mut scratch);
                    out
                });
                document.extend(cached.iter().cloned());
            }
            // Keep former school terms searchable, including after a name change.
            let recorded_school = primary
                .remove(&id)
                .filter(|s| Some(s.id) != school_id)
                .and_then(|s| {
                    push_terms_cached(&s.name, &mut document, &mut stems, &mut scratch);
                    school.replace(School {
                        name: s.name,
                        url: s.url,
                    })
                });
            let position = result.records.len();
            for token in &document {
                if let Some(list) = result.postings.get_mut(token.as_str()) {
                    if list.last() != Some(&position) {
                        list.push(position);
                    }
                } else {
                    result.postings.insert(token.clone(), vec![position]);
                }
            }
            total += document.len();
            result.records.push(Record {
                id,
                name,
                school,
                recorded_school,
                recovered: recovered != 0,
                terms: document,
                url: format!("/core/debaters/{id}"),
            });
        }
        result.average_length =
            (total as f64 / result.records.len().max(1) as f64).max(f64::EPSILON);
        Ok(result)
    }

    fn bm25(&self, term: &str, doc: &Record) -> f64 {
        let count = self.postings.get(term).map_or(0, Vec::len);
        let idf = (self.records.len() as f64 / (count + 1) as f64).ln() + 1.0;
        let frequency = doc
            .terms
            .iter()
            .filter(|token| token.as_str() == term)
            .count() as f64;
        let length = doc.terms.len() as f64;
        idf * (frequency * 2.2 / (frequency + 1.2 * (0.25 + 0.75 * length / self.average_length)))
    }

    fn matching<'index, 'query>(
        &'index self,
        clauses: &'query [Clause],
    ) -> impl Iterator<Item = &'index Record> + 'query
    where
        'index: 'query,
    {
        let required = clauses
            .iter()
            .filter(|clause| !clause.negative)
            .flat_map(|clause| &clause.terms);
        let rarest = required.min_by_key(|term| self.postings.get(*term).map_or(0, Vec::len));
        let candidates: Box<dyn Iterator<Item = usize>> = if let Some(rarest) = rarest {
            Box::new(self.postings.get(rarest).into_iter().flatten().copied())
        } else if clauses.is_empty() {
            Box::new(std::iter::empty())
        } else {
            Box::new(0..self.records.len())
        };
        candidates.filter_map(move |id| {
            let doc = &self.records[id];
            let matched = clauses.iter().all(|clause| {
                let found = if clause.phrase {
                    doc.terms
                        .windows(clause.terms.len())
                        .any(|portion| portion == clause.terms)
                } else {
                    doc.terms.contains(&clause.terms[0])
                };
                found != clause.negative
            });
            matched.then_some(doc)
        })
    }

    fn results(&self, query: &str) -> Vec<&Record> {
        let clauses = parse(query, true);
        let mut scored: Vec<_> = self
            .matching(&clauses)
            .map(|doc| {
                let score = clauses
                    .iter()
                    .filter(|clause| !clause.negative)
                    .flat_map(|clause| &clause.terms)
                    .map(|term| self.bm25(term, doc))
                    .sum::<f64>();
                (score, doc)
            })
            .collect();
        // Every match has all the terms, so a recovered person can wait for the current ones.
        scored.sort_by(|(left, a), (right, b)| {
            a.recovered
                .cmp(&b.recovered)
                .then_with(|| right.total_cmp(left))
                .then_with(|| a.id.cmp(&b.id))
        });
        scored.into_iter().map(|(_, doc)| doc).collect()
    }
}

const GENERATION: &str = ":1:black-rod:search-index:generation:v2";

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(crate) enum SearchGeneration {
    Local(uuid::Uuid),
    Shared(uuid::Uuid),
    CacheUnavailable(i64),
}

pub(crate) fn database_marker(pool: &sqlx::AnyPool) -> Option<String> {
    let options = pool.connect_options();
    let url = &options.database_url;
    let identity = match url.scheme() {
        "sqlite" => {
            if url.path() == ":memory:"
                || url
                    .query_pairs()
                    .any(|(key, value)| key == "mode" && value == "memory")
            {
                return None;
            }
            let sqlite: sqlx::sqlite::SqliteConnectOptions = url.as_str().parse().ok()?;
            let path = sqlite.get_filename().canonicalize().ok()?;
            format!("sqlite\0{}", path.to_str()?)
        }
        "postgres" | "postgresql" => {
            let postgres: sqlx::postgres::PgConnectOptions = url.as_str().parse().ok()?;
            format!(
                "postgres\0{}\0{}\0{}",
                postgres.get_host().to_ascii_lowercase(),
                postgres.get_port(),
                postgres.get_database()?
            )
        }
        _ => return None,
    };
    let hash = ring::digest::digest(&ring::digest::SHA256, identity.as_bytes());
    Some(format!("search-{}.version", hex::encode(hash)))
}

async fn write_local_marker(path: std::path::PathBuf) -> std::io::Result<()> {
    use std::io::Write;
    tokio::task::spawn_blocking(move || {
        let parent = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        std::fs::create_dir_all(parent)?;
        let mut marker = tempfile::NamedTempFile::new_in(parent)?;
        marker.write_all(uuid::Uuid::new_v4().as_bytes())?;
        marker.persist(path)?;
        Ok(())
    })
    .await
    .map_err(std::io::Error::other)?
}

fn local_path(state: &AppState) -> Option<std::path::PathBuf> {
    state
        .search_marker
        .as_ref()
        .map(|name| state.release_root.join("tmp").join(name.as_ref()))
        .map(|path| std::env::var_os("BLACK_ROD_SEARCH_GENERATION_FILE").map_or(path, Into::into))
}

async fn local_generation(state: &AppState) -> Option<uuid::Uuid> {
    let Some(path) = local_path(state) else {
        return Some(uuid::Uuid::nil());
    };
    match tokio::fs::read(path).await {
        Ok(bytes) => uuid::Uuid::from_slice(&bytes).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(uuid::Uuid::nil()),
        Err(_) => None,
    }
}

pub(crate) async fn invalidate(state: &AppState) -> bool {
    state.search.invalidate_all();
    state.stats.invalidate_all();
    state.invalidate_page_html();
    if let Some(cache) = &state.memcached {
        if !cache.advance_generation(GENERATION).await {
            eprintln!("Could not invalidate the shared search index");
            return false;
        }
    } else if let Some(path) = local_path(state)
        && let Err(error) = write_local_marker(path).await
    {
        eprintln!(
            "Could not update the local search index generation: {}",
            error.kind()
        );
        return false;
    }
    true
}

pub(crate) async fn reindex(state: &AppState) -> Result<usize, ApiError> {
    let index = SearchIndex::load(&state.pool).await?;
    if !invalidate(state).await {
        return Err(ApiError::Serialization);
    }
    Ok(index.records.len())
}

// Profile links and school labels can change on a different worker. Search,
// public profile HTML and the leaderboards must age out together.
pub(crate) async fn generation(state: &AppState) -> SearchGeneration {
    match &state.memcached {
        Some(cache) => cache
            .generation(GENERATION)
            .await
            .map(SearchGeneration::Shared),
        None => local_generation(state).await.map(SearchGeneration::Local),
    }
    .unwrap_or_else(|| SearchGeneration::CacheUnavailable(chrono::Utc::now().timestamp() / 60))
}

async fn cached_index(state: &AppState) -> Result<Arc<SearchIndex>, Arc<ApiError>> {
    state
        .search
        .try_get_with(generation(state).await, async {
            SearchIndex::load(&state.pool).await.map(Arc::new)
        })
        .await
}

pub(crate) async fn matching_debaters(state: &AppState, query: &str) -> Result<Vec<i64>, ApiError> {
    let index = cached_index(state).await.map_err(|error| {
        eprintln!("Search index build failed: {error:?}");
        ApiError::Database
    })?;
    let clauses = parse(query, false);
    Ok(index.matching(&clauses).map(|record| record.id).collect())
}

async fn public_result_ids(pool: &AnyPool, matches: &[&Record]) -> Result<HashSet<i64>, ApiError> {
    let ids: Vec<_> = matches.iter().map(|record| record.id).collect();
    let query = if pool.connect_options().database_url.scheme() == "sqlite" {
        "SELECT CAST(d.id AS BIGINT) FROM json_each($1) AS matches
         JOIN core_debater d ON d.id=CAST(matches.value AS BIGINT)
         WHERE NOT d.temporary AND NOT d.synthetic"
    } else {
        "SELECT CAST(d.id AS BIGINT) FROM json_array_elements_text(CAST($1 AS JSON)) AS matches(value)
         JOIN core_debater d ON d.id=CAST(matches.value AS BIGINT)
         WHERE NOT d.temporary AND NOT d.synthetic"
    };
    let visible = sqlx::query_scalar::<_, i64>(query)
        .bind(serde_json::to_string(&ids)?)
        .fetch_all(pool)
        .await?;
    Ok(visible.into_iter().collect())
}

pub(crate) async fn page(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let fields = crate::login::form_values(uri.query().unwrap_or_default().as_bytes());
    let query = fields
        .get("q")
        .map(|value| value.trim())
        .unwrap_or_default();
    let page_number = match fields.get("page") {
        Some(value) => match value.trim().parse::<usize>() {
            Ok(value) if value > 0 => value,
            _ => return StatusCode::NOT_FOUND.into_response(),
        },
        None => 1,
    };
    let Ok(user) = session::user(&state.pool, &headers, state.secret.as_deref()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let index = if query.is_empty()
        || fields
            .get("models")
            .is_some_and(|model| model != "core.debater")
    {
        Arc::new(SearchIndex::default())
    } else {
        match cached_index(&state).await {
            Ok(index) => index,
            Err(error) => {
                eprintln!("Search index build failed: {error:?}");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    };
    let mut results = index.results(query);
    if !results.is_empty() {
        let visible = match public_result_ids(&state.pool, &results).await {
            Ok(visible) => visible,
            Err(error) => {
                eprintln!("Could not verify search results: {error:?}");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
        results.retain(|record| visible.contains(&record.id));
    }
    let Some(offset) = (page_number - 1).checked_mul(PAGE_SIZE) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if page_number > 1 && offset >= results.len() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let page = context! {
        count => results.len(),
        object_list => results.iter().skip(offset).take(PAGE_SIZE).map(|record| context!{object => record}).collect::<Vec<_>>(),
        has_previous => page_number > 1,
        has_next => offset + PAGE_SIZE < results.len(),
        previous_page_number => page_number.saturating_sub(1),
        next_page_number => page_number + 1,
    };
    let common = web::base_context(&state, &user, &uri);
    match web::render_direct("search/search.html", context! {page,query,..common}) {
        Ok(html) => ([(header::VARY, "Cookie")], Html(html)).into_response(),
        Err(error) => {
            eprintln!("Search template failed: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
