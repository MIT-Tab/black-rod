use axum::{
    Router,
    http::{StatusCode, header},
};
use scraper::{Html, Selector};
use sqlx::AnyPool;

use super::people::{profile, school};
use crate::support::{self, Browser};

const STATS: &str = "/core/debaters/partnership-paths/stats/";
const RESULTS: &str = "/core/debaters/partnership-paths/stats/results/";
const CLEAR: &str = "/core/debaters/partnership-paths/stats/clear-cache/";
const PERSONAL: &str = "/core/debaters/partnership-paths/person/";

async fn edge(pool: &AnyPool, first: i64, second: i64) {
    let team: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ('Coverage Partners','',FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
        .bind(team)
        .bind(first)
        .bind(second)
        .execute(pool)
        .await
        .unwrap();
}

async fn public_page(app: &Router, path: &str) -> String {
    let (status, _, markup) = support::send(app, "GET", path, &[], "").await;
    assert_eq!(status, StatusCode::OK, "{path}");
    markup
}

fn text(element: scraper::ElementRef<'_>) -> String {
    element
        .text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

#[tokio::test]
async fn partnership_statistics_keep_tied_diameters_until_an_admin_clears_the_cache() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Coverage Partnership School").await;
    let mut ids = Vec::new();
    for name in [
        "Ada", "Ben", "Cory", "Dara", "Eli", "Frank", "Gabi", "Hope", "Ira", "Joe", "Kara", "Lou",
    ] {
        ids.push(profile(&pool, &format!("{name} Graph"), campus, None).await);
    }
    for index in 1..8 {
        edge(&pool, ids[index - 1], ids[index]).await;
    }
    edge(&pool, ids[6], ids[8]).await;
    edge(&pool, ids[9], ids[10]).await;

    let app = support::router(pool.clone());
    let dashboard = public_page(&app, STATS).await;
    assert!(dashboard.contains("Loading partnership statistics"));
    assert!(!dashboard.contains(CLEAR));
    let first = public_page(&app, RESULTS).await;
    let page = Html::parse_fragment(&first);
    let duration = Selector::parse("section[aria-labelledby='furthest-debaters'] strong").unwrap();
    assert_eq!(
        text(page.select(&duration).next().unwrap()),
        "7 partnerships"
    );
    let pairs =
        Selector::parse("section[aria-labelledby='furthest-debaters'] .list-group li").unwrap();
    let furthest: Vec<_> = page.select(&pairs).map(text).collect();
    assert_eq!(
        furthest,
        ["Ada Graph and Hope Graph", "Ada Graph and Ira Graph"]
    );
    let rankings = Selector::parse("section[aria-labelledby='reach-leaders'] li").unwrap();
    let leaders: Vec<_> = page.select(&rankings).map(text).collect();
    assert!(leaders.iter().all(|name| !name.contains("Lou Graph")));

    edge(&pool, ids[7], ids[11]).await;
    assert_eq!(public_page(&app, RESULTS).await, first);
    let rejected = support::send(&app, "POST", CLEAR, &[], "").await;
    assert_eq!(rejected.0, StatusCode::FORBIDDEN);
    assert_eq!(public_page(&app, RESULTS).await, first);

    let (admin, _) = Browser::signin(&app, false, "/").await;
    let page = admin.get(&app, STATS).await;
    assert_eq!(page.0, StatusCode::OK);
    assert!(page.2.contains(CLEAR));
    assert_eq!(
        admin.get(&app, CLEAR).await.0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    let cleared = admin.submit(&app, CLEAR, &[]).await;
    assert_eq!(cleared.0, StatusCode::FOUND);
    assert_eq!(cleared.1[header::LOCATION], STATS);
    let refreshed = public_page(&app, RESULTS).await;
    let page = Html::parse_fragment(&refreshed);
    assert_eq!(
        text(page.select(&duration).next().unwrap()),
        "8 partnerships"
    );
    assert_eq!(
        page.select(&pairs).map(text).collect::<Vec<_>>(),
        ["Ada Graph and Lou Graph"]
    );
    assert_eq!(public_page(&app, RESULTS).await, refreshed);
}

#[tokio::test]
async fn personal_partnership_paths_combine_aliases_and_count_distinct_paths() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Coverage Personal School").await;
    let mut ids = Vec::new();
    for name in ["Alex", "Blair", "Casey", "Drew", "Erin", "Isolated"] {
        ids.push(profile(&pool, &format!("{name} Graph"), campus, None).await);
    }
    let alias = profile(&pool, "Alternate Alex", campus, None).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Coverage Alex')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(ids[0])
        .bind(alias)
        .execute(&pool)
        .await
        .unwrap();
    for (first, second) in [
        (alias, ids[1]),
        (ids[1], ids[2]),
        (ids[1], ids[3]),
        (ids[2], ids[4]),
        (ids[3], ids[4]),
    ] {
        edge(&pool, first, second).await;
    }

    let app = support::router(pool);
    let erin = public_page(&app, &format!("{PERSONAL}?debater={}", ids[4])).await;
    let page = Html::parse_document(&erin);
    let duration = Selector::parse("main p strong").unwrap();
    let furthest = Selector::parse("main ul.list-group > li").unwrap();
    let rankings = Selector::parse("main ol.list-group").unwrap();
    let rows = Selector::parse("li").unwrap();
    assert_eq!(
        text(page.select(&duration).next().unwrap()),
        "3 partnerships"
    );
    assert_eq!(
        page.select(&furthest).map(text).collect::<Vec<_>>(),
        ["Alex Graph"]
    );
    let ranked: Vec<Vec<_>> = page
        .select(&rankings)
        .map(|list| list.select(&rows).map(text).collect())
        .collect();
    assert_eq!(
        ranked,
        [
            vec!["Blair Graph 2"],
            vec!["Alex Graph 2", "Casey Graph 1", "Drew Graph 1"]
        ]
    );

    let reversed = public_page(&app, &format!("{PERSONAL}?debater={alias}")).await;
    assert_eq!(
        Html::parse_document(&reversed)
            .select(&furthest)
            .map(text)
            .collect::<Vec<_>>(),
        ["Erin Graph"]
    );
    let tied = public_page(&app, &format!("{PERSONAL}?debater={}", ids[2])).await;
    assert_eq!(
        Html::parse_document(&tied)
            .select(&furthest)
            .map(text)
            .collect::<Vec<_>>(),
        ["Alex Graph", "Drew Graph"]
    );
    let isolated = public_page(&app, &format!("{PERSONAL}?debater={}", ids[5])).await;
    assert!(isolated.contains("No other debaters are connected to Isolated Graph."));
    let invalid = public_page(&app, &format!("{PERSONAL}?debater=invalid")).await;
    assert!(invalid.contains("Select a valid choice."));
}
