//! A guided history of the APDA bylaws, built from the published bylaws repository.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use axum::{
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use chrono::{DateTime, Datelike, FixedOffset};
use minijinja::context;
use serde::{Deserialize, Serialize};

use crate::{AppState, session, web};

mod text;

const FRESH: Duration = Duration::from_secs(600);
const RETRY: Duration = Duration::from_secs(60);
/// Lets a server that keeps crashing at startup restart without using up GitHub's hourly limit.
const PRELOAD_DELAY: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const FETCHES_AT_ONCE: usize = 8;
const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 20;
const FILES: [&str; 3] = ["Bylaws.md", "README.md", "Constitution.md"];

/// Where the bylaws history comes from.
pub struct Bylaws {
    client: reqwest::Client,
    api: String,
    raw: String,
    repo: String,
    branch: String,
    token: Option<String>,
    loaded: RwLock<Option<Loaded>>,
    texts: RwLock<HashMap<String, Option<Arc<str>>>>,
    refreshing: Arc<tokio::sync::Mutex<()>>,
}

struct Loaded {
    checked: Instant,
    failed: bool,
    etag: Option<String>,
    /// `None` until a load succeeds.
    history: Option<Arc<History>>,
}

#[derive(Deserialize)]
struct ApiCommit {
    sha: String,
    commit: ApiCommitDetail,
}

#[derive(Deserialize)]
struct ApiCommitDetail {
    message: String,
    author: Option<ApiSignature>,
    committer: Option<ApiSignature>,
}

#[derive(Deserialize)]
struct ApiSignature {
    date: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
}

struct Commit {
    sha: String,
    message: String,
    date: DateTime<FixedOffset>,
    /// The commit author, when it names a proposer rather than a maintainer.
    proposer: Option<String>,
}

/// Commits whose author is the proposer carry no email address; maintainers' commits do.
fn proposer(signature: &ApiSignature) -> Option<String> {
    let name = signature.name.trim();
    (signature.email.trim().is_empty() && !name.is_empty() && name != "Unknown proposer")
        .then(|| name.to_owned())
}

impl Bylaws {
    pub fn new(api: &str, raw: &str, repo: &str, branch: &str, token: Option<String>) -> Self {
        Self {
            client: reqwest::Client::builder()
                .user_agent("APDA-results-bylaws-history")
                .timeout(REQUEST_TIMEOUT)
                .redirect(reqwest::redirect::Policy::limited(3))
                .build()
                .unwrap_or_default(),
            api: api.trim_end_matches('/').to_owned(),
            raw: raw.trim_end_matches('/').to_owned(),
            repo: repo.to_owned(),
            branch: branch.to_owned(),
            token: token.filter(|token| !token.is_empty()),
            loaded: RwLock::default(),
            texts: RwLock::default(),
            refreshing: Arc::default(),
        }
    }

    /// Reads `BYLAWS_REPOSITORY`, `BYLAWS_BRANCH` and the optional `BYLAWS_GITHUB_TOKEN`.
    pub fn from_env() -> Self {
        let var = |name: &str, default: &str| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| default.to_owned())
        };
        Self::new(
            "https://api.github.com",
            "https://raw.githubusercontent.com",
            &var("BYLAWS_REPOSITORY", "APDA-Tech-Committee/APDABylaws"),
            &var("BYLAWS_BRANCH", "main"),
            std::env::var("BYLAWS_GITHUB_TOKEN").ok(),
        )
    }

    /// The loaded history, and whether the last attempt is too recent to try again.
    fn current(&self) -> (Option<Arc<History>>, bool) {
        let Ok(loaded) = self.loaded.read() else {
            return (None, false);
        };
        let Some(loaded) = loaded.as_ref() else {
            return (None, false);
        };
        let wait = if loaded.failed { RETRY } else { FRESH };
        (loaded.history.clone(), loaded.checked.elapsed() < wait)
    }

    /// Loads the history in the background shortly after the server starts.
    pub(crate) fn preload(self: &Arc<Self>) {
        self.preload_after(PRELOAD_DELAY);
    }

    fn preload_after(self: &Arc<Self>, delay: Duration) {
        let bylaws = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            bylaws.history().await;
        });
    }

    /// The latest history, refreshing in the background once it is a few minutes old.
    /// Before the first success, visitors share one load and its failure.
    async fn history(self: &Arc<Self>) -> Option<Arc<History>> {
        let (history, recent) = self.current();
        if recent {
            return history;
        }
        if history.is_some() {
            if let Ok(guard) = self.refreshing.clone().try_lock_owned() {
                self.spawn_refresh(guard);
            }
            return history;
        }
        let guard = self.refreshing.clone().lock_owned().await;
        let (history, recent) = self.current();
        if recent || history.is_some() {
            return history;
        }
        // A separate task, so the load survives a visitor who leaves.
        let _ = self.spawn_refresh(guard).await;
        self.current().0
    }

    fn spawn_refresh(
        self: &Arc<Self>,
        guard: tokio::sync::OwnedMutexGuard<()>,
    ) -> tokio::task::JoinHandle<()> {
        let bylaws = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            bylaws.refresh().await;
        })
    }

    async fn refresh(&self) {
        let etag = self
            .loaded
            .read()
            .ok()
            .and_then(|loaded| loaded.as_ref().and_then(|loaded| loaded.etag.clone()));
        match self.load(etag).await {
            Ok(Some((history, etag))) => {
                if let Ok(mut loaded) = self.loaded.write() {
                    *loaded = Some(Loaded {
                        checked: Instant::now(),
                        failed: false,
                        etag,
                        history: Some(history),
                    });
                }
            }
            Ok(None) => {
                if let Ok(mut loaded) = self.loaded.write()
                    && let Some(loaded) = loaded.as_mut()
                {
                    loaded.checked = Instant::now();
                    loaded.failed = false;
                }
            }
            Err(error) => {
                eprintln!("Bylaws history refresh failed: {error}");
                if let Ok(mut loaded) = self.loaded.write() {
                    let (etag, history) = loaded
                        .take()
                        .map_or((None, None), |loaded| (loaded.etag, loaded.history));
                    *loaded = Some(Loaded {
                        checked: Instant::now(),
                        failed: true,
                        etag,
                        history,
                    });
                }
            }
        }
    }

    /// Fetches the change list and any versions not seen before. `None` means unchanged.
    async fn load(
        &self,
        etag: Option<String>,
    ) -> Result<Option<(Arc<History>, Option<String>)>, String> {
        let (commits, etag) = match self.commits(etag).await? {
            Some(listing) => listing,
            None => return Ok(None),
        };
        self.fetch_texts(&commits).await?;
        let texts: Vec<(Commit, Option<Arc<str>>)> = {
            let cache = self.texts.read().map_err(|_| "text cache poisoned")?;
            commits
                .into_iter()
                .map(|commit| {
                    let text = cache.get(&commit.sha).cloned().flatten();
                    (commit, text)
                })
                .collect()
        };
        let history = tokio::task::spawn_blocking(move || History::build(texts))
            .await
            .map_err(|error| error.to_string())?;
        if history.entries.is_empty() {
            return Err("no bylaws versions found".to_owned());
        }
        Ok(Some((Arc::new(history), etag)))
    }

    /// Lists changes newest first, or `None` when the first page is unchanged.
    async fn commits(
        &self,
        etag: Option<String>,
    ) -> Result<Option<(Vec<Commit>, Option<String>)>, String> {
        let mut commits = Vec::new();
        let mut first_etag = None;
        for page in 1..=MAX_PAGES {
            let url = format!(
                "{}/repos/{}/commits?sha={}&per_page={PAGE_SIZE}&page={page}",
                self.api, self.repo, self.branch
            );
            let mut request = self
                .client
                .get(&url)
                .header(header::ACCEPT, "application/vnd.github+json");
            if let Some(token) = &self.token {
                request = request.bearer_auth(token);
            }
            if page == 1
                && let Some(etag) = &etag
            {
                request = request.header(header::IF_NONE_MATCH, etag);
            }
            let response = request.send().await.map_err(|error| error.to_string())?;
            if page == 1 && response.status() == StatusCode::NOT_MODIFIED {
                return Ok(None);
            }
            if !response.status().is_success() {
                return Err(format!("change list returned {}", response.status()));
            }
            if page == 1 {
                first_etag = response
                    .headers()
                    .get(header::ETAG)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned);
            }
            let batch: Vec<ApiCommit> = response.json().await.map_err(|error| error.to_string())?;
            let done = batch.len() < PAGE_SIZE;
            for item in batch {
                let proposer = item.commit.author.as_ref().and_then(proposer);
                let signature = item.commit.author.or(item.commit.committer);
                let Some(date) = signature
                    .and_then(|signature| DateTime::parse_from_rfc3339(&signature.date).ok())
                else {
                    continue;
                };
                commits.push(Commit {
                    sha: item.sha,
                    message: item.commit.message,
                    date,
                    proposer,
                });
            }
            if done {
                break;
            }
        }
        Ok(Some((commits, first_etag)))
    }

    async fn fetch_texts(&self, commits: &[Commit]) -> Result<(), String> {
        let missing: Vec<String> = {
            let cache = self.texts.read().map_err(|_| "text cache poisoned")?;
            commits
                .iter()
                .filter(|commit| !cache.contains_key(&commit.sha))
                .map(|commit| commit.sha.clone())
                .collect()
        };
        for chunk in missing.chunks(FETCHES_AT_ONCE) {
            let mut tasks = tokio::task::JoinSet::new();
            for sha in chunk {
                let client = self.client.clone();
                let base = format!("{}/{}/{sha}", self.raw, self.repo);
                let sha = sha.clone();
                tasks.spawn(async move { (sha, fetch_text(&client, &base).await) });
            }
            while let Some(result) = tasks.join_next().await {
                let (sha, text) = result.map_err(|error| error.to_string())?;
                let text = text?;
                if let Ok(mut cache) = self.texts.write() {
                    cache.insert(sha, text.map(Arc::from));
                }
            }
        }
        Ok(())
    }
}

async fn fetch_text(client: &reqwest::Client, base: &str) -> Result<Option<String>, String> {
    for file in FILES {
        let response = client
            .get(format!("{base}/{file}"))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if response.status() == StatusCode::NOT_FOUND {
            continue;
        }
        if !response.status().is_success() {
            return Err(format!("{file} returned {}", response.status()));
        }
        return response
            .text()
            .await
            .map(Some)
            .map_err(|error| error.to_string());
    }
    Ok(None)
}

/// Every version of the bylaws whose wording differs from the one before, oldest first.
pub(crate) struct History {
    entries: Vec<Entry>,
    timeline: Vec<Link>,
    slugs: HashMap<String, usize>,
}

struct Entry {
    link: Link,
    proposer: Option<String>,
    vote: Option<String>,
    editorial: bool,
    summary: String,
    note_html: String,
    document: String,
    markdown: Arc<str>,
    comparison: Option<text::Comparison>,
}

#[derive(Clone, Serialize)]
struct Link {
    slug: String,
    title: String,
    date: String,
    year: i32,
    proposer: Option<String>,
    vote: Option<String>,
    editorial: bool,
}

#[derive(Serialize)]
struct Year<'a> {
    year: i32,
    entries: Vec<&'a Link>,
}

impl History {
    fn build(commits: Vec<(Commit, Option<Arc<str>>)>) -> Self {
        let mut entries: Vec<Entry> = Vec::new();
        let mut slugs = HashMap::new();
        let mut previous: Option<Vec<text::Block>> = None;
        for (commit, markdown) in commits.into_iter().rev() {
            let Some(markdown) = markdown else { continue };
            let blocks = text::blocks(&markdown);
            if blocks.is_empty() || previous.as_ref() == Some(&blocks) {
                continue;
            }
            let comparison = previous.as_ref().map(|old| text::compare(old, &blocks));
            previous = Some(blocks);
            let (subject, body) = commit
                .message
                .split_once('\n')
                .unwrap_or((commit.message.as_str(), ""));
            let mut title = text::title(subject);
            let proposer = commit.proposer.or(title.proposer.take());
            if let Some(name) = &proposer {
                title.title = text::without_proposer(&title.title, name);
            }
            let date = commit.date.date_naive();
            let iso = date.format("%Y-%m-%d").to_string();
            let mut slug = text::slug(&iso, &title.title);
            let mut suffix = 2;
            while slugs.contains_key(&slug) {
                slug = format!("{}-{suffix}", text::slug(&iso, &title.title));
                suffix += 1;
            }
            slugs.insert(slug.clone(), entries.len());
            let vote = text::vote(body);
            let document = text::front_matter(&markdown)
                .0
                .unwrap_or("APDA Bylaws")
                .to_owned();
            entries.push(Entry {
                link: Link {
                    slug,
                    title: title.title,
                    date: web::django_date(&iso),
                    year: date.year(),
                    proposer: proposer.clone(),
                    vote: vote.clone(),
                    editorial: title.editorial,
                },
                proposer,
                vote,
                editorial: title.editorial,
                summary: text::summary(body),
                note_html: text::render_note(body.trim()),
                document,
                markdown,
                comparison,
            });
        }
        let timeline = entries.iter().map(|entry| entry.link.clone()).collect();
        Self {
            entries,
            timeline,
            slugs,
        }
    }

    fn years(&self) -> Vec<Year<'_>> {
        let mut years: Vec<Year<'_>> = Vec::new();
        for link in self.timeline.iter().rev() {
            match years.last_mut() {
                Some(year) if year.year == link.year => year.entries.push(link),
                _ => years.push(Year {
                    year: link.year,
                    entries: vec![link],
                }),
            }
        }
        years
    }

    fn find(&self, slug: &str) -> Option<usize> {
        self.slugs.get(slug).copied()
    }
}

async fn loaded(state: &AppState) -> Result<Arc<History>, Response> {
    state.bylaws.history().await.ok_or_else(|| {
        let page = web::render("bylaws/unavailable.html", context! {})
            .unwrap_or_else(|_| "Bylaws history is unavailable right now.".to_owned());
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "60")],
            Html(page),
        )
            .into_response()
    })
}

async fn common(
    state: &AppState,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
) -> Result<minijinja::Value, Response> {
    let user = session::user(&state.pool, headers, state.secret.as_deref())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?;
    Ok(web::base_context(state, &user, uri))
}

fn page(template: &str, bindings: minijinja::Value) -> Response {
    match web::render(template, bindings) {
        Ok(html) => ([(header::VARY, "Cookie")], Html(html)).into_response(),
        Err(error) => {
            eprintln!("Bylaws history template failed: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn index(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let common = match common(&state, &headers, &uri).await {
        Ok(common) => common,
        Err(response) => return response,
    };
    let history = match loaded(&state).await {
        Ok(history) => history,
        Err(response) => return response,
    };
    let first = history.timeline.first();
    let latest = history.timeline.last();
    page(
        "bylaws/history.html",
        context! {
            ..common,
            ..context! {
                years => history.years(),
                first,
                latest,
                count => history.timeline.len(),
            }
        },
    )
}

pub(crate) async fn change(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Response {
    let common = match common(&state, &headers, &uri).await {
        Ok(common) => common,
        Err(response) => return response,
    };
    let history = match loaded(&state).await {
        Ok(history) => history,
        Err(response) => return response,
    };
    let Some(index) = history.find(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let entry = &history.entries[index];
    let comparison = entry.comparison.as_ref();
    let earlier = index.checked_sub(1).map(|index| &history.timeline[index]);
    let later = history.timeline.get(index + 1);
    page(
        "bylaws/change.html",
        context! {
            ..common,
            ..context! {
                entry => &entry.link,
                proposer => &entry.proposer,
                vote => &entry.vote,
                editorial => entry.editorial,
                summary => &entry.summary,
                note_html => &entry.note_html,
                first => comparison.is_none(),
                rewritten => comparison.is_some_and(|comparison| comparison.rewritten),
                sections => comparison.map(|comparison| &comparison.sections),
                words_added => comparison.map_or(0, |comparison| comparison.words_added),
                words_removed => comparison.map_or(0, |comparison| comparison.words_removed),
                earlier,
                later,
                years => history.years(),
                position => index + 1,
                count => history.timeline.len(),
            }
        },
    )
}

pub(crate) async fn full_text(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Response {
    let common = match common(&state, &headers, &uri).await {
        Ok(common) => common,
        Err(response) => return response,
    };
    let history = match loaded(&state).await {
        Ok(history) => history,
        Err(response) => return response,
    };
    let Some(index) = history.find(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let entry = &history.entries[index];
    let (_, body) = text::front_matter(&entry.markdown);
    page(
        "bylaws/text.html",
        context! {
            ..common,
            ..context! {
                entry => &entry.link,
                document => &entry.document,
                latest => index + 1 == history.entries.len(),
                text_html => text::render_markdown(body),
            }
        },
    )
}

#[cfg(test)]
mod tests;
