use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use axum::{
    Router,
    extract::{Path as UrlPath, State as RouteState},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};

use super::*;

#[derive(Clone, Default)]
struct Fake {
    listings: Arc<AtomicUsize>,
}

const FIRST: &str =
    "---\ntitle: APDA Constitution\n---\n\nArticle I\n=========\n\nThe body meets monthly.\n";
const SECOND: &str =
    "---\ntitle: APDA Bylaws\n---\n\nArticle I\n=========\n\nThe body meets weekly.\n";

async fn commits(RouteState(fake): RouteState<Fake>, headers: HeaderMap) -> Response {
    fake.listings.fetch_add(1, Ordering::SeqCst);
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|tag| tag == "\"v1\"")
    {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let body = serde_json::json!([
        {"sha": "c3", "commit": {"message": "Chore: ignore files", "author": {"name": "Maintainer", "email": "m@example.com", "date": "2020-01-03T00:00:00Z"}}},
        {"sha": "c2", "commit": {"message": "Proposal: Weekly Meetings\n\nMoves meetings. Passed 20-3 at the January meeting.\n\nSource: notes, 2020: https://web.archive.org/web/1/x", "author": {"name": "Pat Doe", "email": "", "date": "2020-01-02T12:00:00-05:00"}}},
        {"sha": "c1", "commit": {"message": "APDA Constitution", "author": {"name": "Unknown proposer", "email": "", "date": "1999-08-31T00:00:00Z"}}}
    ]);
    ([(header::ETAG, "\"v1\"")], axum::Json(body)).into_response()
}

async fn raw(UrlPath((sha, file)): UrlPath<(String, String)>) -> Response {
    match (sha.as_str(), file.as_str()) {
        ("c1", "Constitution.md") => FIRST.into_response(),
        ("c2" | "c3", "Bylaws.md") => SECOND.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn source() -> (Bylaws, Fake) {
    let fake = Fake::default();
    let app = Router::new()
        .route("/api/repos/o/r/commits", get(commits))
        .route("/raw/o/r/{sha}/{file}", get(raw))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await });
    let base = format!("http://{address}");
    (
        Bylaws::new(
            &format!("{base}/api"),
            &format!("{base}/raw"),
            "o/r",
            "main",
            None,
        ),
        fake,
    )
}

#[tokio::test]
async fn history_skips_unchanged_versions_and_compares_wording() {
    let (bylaws, fake) = source().await;
    let bylaws = Arc::new(bylaws);
    let history = bylaws.history().await.expect("history");
    let slugs: Vec<_> = history
        .timeline
        .iter()
        .map(|link| link.slug.as_str())
        .collect();
    assert_eq!(
        slugs,
        ["1999-08-31-apda-constitution", "2020-01-02-weekly-meetings"]
    );
    let entry = &history.entries[1];
    assert_eq!(entry.proposer.as_deref(), Some("Pat Doe"));
    assert_eq!(entry.vote.as_deref(), Some("Passed 20–3"));
    assert_eq!(history.timeline[1].proposer.as_deref(), Some("Pat Doe"));
    assert_eq!(history.timeline[1].vote.as_deref(), Some("Passed 20–3"));
    assert_eq!(
        history.entries[0].proposer, None,
        "unknown proposers stay hidden"
    );
    assert_eq!(entry.document, "APDA Bylaws");
    assert!(
        entry.note_html.contains("archived copy") || entry.note_html.contains(">notes, 2020</a>")
    );
    let comparison = entry.comparison.as_ref().expect("comparison");
    assert_eq!(comparison.sections[0].heading, "Article I");
    assert!(
        comparison.sections[0].blocks[0]
            .html
            .contains("<ins>weekly.</ins>")
    );
    assert!(history.entries[0].comparison.is_none());

    bylaws.refresh().await;
    assert_eq!(fake.listings.load(Ordering::SeqCst), 2);
    let again = bylaws.history().await.expect("history");
    assert!(
        Arc::ptr_eq(&history, &again),
        "an unchanged listing keeps the built history"
    );
}
