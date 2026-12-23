use axum::{
    Router,
    http::{StatusCode, header},
};
use scraper::{Html, Selector};
use serde_json::Value;
use sqlx::AnyPool;

use crate::support::{self, Browser, school, tournament};

async fn co_hosts(pool: &AnyPool, event: i64) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT CAST(school_id AS BIGINT) FROM core_tournament_co_hosts
         WHERE tournament_id=$1 ORDER BY school_id",
    )
    .bind(event)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn add_co_host(pool: &AnyPool, event: i64, school: i64) {
    sqlx::query("INSERT INTO core_tournament_co_hosts (tournament_id,school_id) VALUES ($1,$2)")
        .bind(event)
        .bind(school)
        .execute(pool)
        .await
        .unwrap();
}

async fn page(app: &Router, path: &str) -> String {
    let (status, _, body) = support::send(app, "GET", path, &[], "").await;
    assert_eq!(status, StatusCode::OK, "{path}");
    body
}

fn texts(markup: &str, selector: &str) -> Vec<String> {
    Html::parse_document(markup)
        .select(&Selector::parse(selector).unwrap())
        .map(|node| {
            let text = node.text().collect::<String>();
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect()
}

async fn host_row(app: &Router, event: i64) -> [String; 2] {
    let markup = page(app, &format!("/core/tournaments/{event}")).await;
    let row = "table.table-bordered tr:nth-child(2)";
    [format!("{row} th"), format!("{row} td")].map(|cell| texts(&markup, &cell).remove(0))
}

#[tokio::test]
async fn past_co_hosted_tournaments_count_for_every_host_after_the_migration() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let stored: (i64, i64) = sqlx::query_as(
        "SELECT COUNT(DISTINCT tournament_id),COUNT(*) FROM core_tournament_co_hosts",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, (39, 47));

    let app = support::router(pool.clone());
    let (nationals, virginia, hopkins) = (949, 37, 2);
    assert_eq!(
        host_row(&app, nationals).await,
        ["Host Schools", "University of Virginia, Johns Hopkins"]
    );
    for school in [virginia, hopkins] {
        let profile: Value =
            serde_json::from_str(&page(&app, &format!("/api/schools/{school}/detail/")).await)
                .unwrap();
        let hosted = profile["hosted_tournaments"].as_array().unwrap();
        let matching: Vec<_> = hosted.iter().filter(|t| t["id"] == nationals).collect();
        assert_eq!(matching.len(), 1, "school {school}");
        assert_eq!(matching[0]["host"]["id"], virginia);
        assert_eq!(matching[0]["co_hosts"][0]["id"], hopkins);
        let markup = page(&app, &format!("/core/schools/{school}?season=2020")).await;
        assert_eq!(
            texts(&markup, "a[href='/core/tournaments/949']"),
            ["UVA / Johns Hopkins Nationals (Online)"]
        );
    }

    // This one had been stored under a made-up school named after both of its hosts.
    let (smith_amherst, smith, amherst) = (750, 4, 43);
    let moved: (i64, String, String) = sqlx::query_as(
        "SELECT CAST(host_id AS BIGINT),name,manual_name FROM core_tournament WHERE id=$1",
    )
    .bind(smith_amherst)
    .fetch_one(&pool)
    .await
    .unwrap();
    let title = "Smith/Amherst".to_owned();
    assert_eq!(moved, (smith, title.clone(), title));
    assert_eq!(co_hosts(&pool, smith_amherst).await, [amherst]);
}

#[tokio::test]
async fn the_tournament_form_saves_shows_and_clears_co_hosts() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let main = school(&pool, "Main Host College").await;
    let beta = school(&pool, "Beta Partner College").await;
    let alpha = school(&pool, "Alpha Partner College").await;
    let hidden = school(&pool, "Temporary College").await;
    sqlx::query("UPDATE core_school SET temporary=TRUE WHERE id=$1")
        .bind(hidden)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let submit = async |path: &str, schools: &[i64]| {
        let schools: Vec<_> = schools.iter().map(i64::to_string).collect();
        let host = main.to_string();
        let mut fields = vec![
            ("host", host.as_str()),
            ("season", "2026"),
            ("date", "2026-10-15"),
            ("num_teams", "32"),
            ("num_novice_debaters", "0"),
            ("qual_type", "0"),
            ("name_suffix", "0"),
        ];
        fields.extend(schools.iter().map(|id| ("co_hosts", id.as_str())));
        admin.submit(&app, path, &fields).await
    };

    // A school picked twice is stored once, and the main host is not its own co-host.
    let created = submit("/core/tournaments/create", &[beta, alpha, beta, main]).await;
    assert_eq!(created.0, StatusCode::FOUND, "{}", created.2);
    let detail = created.1[header::LOCATION].to_str().unwrap();
    let event: i64 = detail.rsplit('/').next().unwrap().parse().unwrap();
    assert_eq!(co_hosts(&pool, event).await, [beta, alpha]);
    assert_eq!(
        host_row(&app, event).await,
        [
            "Host Schools",
            "Main Host College, Alpha Partner College, Beta Partner College"
        ]
    );
    let name: String = sqlx::query_scalar("SELECT name FROM core_tournament WHERE id=$1")
        .bind(event)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(name, "Main Host College");

    let edit = format!("{detail}/edit");
    let selected = "select[name='co_hosts'] option[selected]";
    let form = admin.get(&app, &edit).await.2;
    assert_eq!(
        texts(&form, selected),
        ["Alpha Partner College", "Beta Partner College"]
    );
    for invalid in [hidden, 9999] {
        let rejected = submit(&edit, &[alpha, invalid]).await;
        assert_eq!(rejected.0, StatusCode::OK);
        assert_eq!(
            texts(&rejected.2, "#error_1_id_co_hosts"),
            [format!(
                "Select a valid choice. {invalid} is not one of the available choices."
            )]
        );
        assert_eq!(texts(&rejected.2, selected), ["Alpha Partner College"]);
        assert_eq!(co_hosts(&pool, event).await, [beta, alpha]);
    }

    assert_eq!(submit(&edit, &[alpha]).await.0, StatusCode::FOUND);
    assert_eq!(co_hosts(&pool, event).await, [alpha]);
    assert_eq!(submit(&edit, &[]).await.0, StatusCode::FOUND);
    assert_eq!(co_hosts(&pool, event).await, [0; 0]);
    assert_eq!(
        host_row(&app, event).await,
        ["Host School", "Main Host College"]
    );
}

#[tokio::test]
async fn hosting_totals_count_a_co_hosted_tournament_once_for_each_host() {
    let (_directory, pool) = support::empty_sqlite().await;
    let main = school(&pool, "Main Host College").await;
    let partner = school(&pool, "Partner Institute").await;
    tournament(&pool, "Solo Open", main).await;
    let joint = tournament(&pool, "Joint Open", main).await;
    let unlinked = tournament(&pool, "Unlinked Open", main).await;
    sqlx::query("UPDATE core_tournament SET host_id=NULL WHERE id=$1")
        .bind(unlinked)
        .execute(&pool)
        .await
        .unwrap();
    add_co_host(&pool, joint, partner).await;
    add_co_host(&pool, joint, main).await;
    add_co_host(&pool, unlinked, partner).await;

    let app = support::router(pool);
    let markup = page(&app, "/stats/").await;
    let document = Html::parse_document(&markup);
    let sections = Selector::parse("section").unwrap();
    let table = document
        .select(&sections)
        .map(|section| section.html())
        .find(|section| texts(section, "h3") == ["Tournaments hosted"])
        .unwrap();
    assert_eq!(
        texts(&table, "tbody tr"),
        ["1 Main Host College 2", "2 Partner Institute 2"]
    );
    assert_eq!(
        host_row(&app, joint).await,
        ["Host Schools", "Main Host College, Partner Institute"]
    );
    assert_eq!(
        host_row(&app, unlinked).await,
        ["Host School", "Partner Institute"]
    );
    let hosted = texts(
        &page(&app, &format!("/core/schools/{partner}?season=2025")).await,
        "a[href^='/core/tournaments/']",
    );
    for name in ["Joint Open", "Unlinked Open"] {
        assert_eq!(hosted.iter().filter(|link| *link == name).count(), 1);
    }
}

#[tokio::test]
async fn site_admin_edits_and_searches_co_hosts_and_keeps_tournaments_of_deleted_schools() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let main = school(&pool, "Main Host College").await;
    let first = school(&pool, "Partner Institute").await;
    let second = school(&pool, "Partner Academy").await;
    let event = tournament(&pool, "Joint Open", main).await;
    tournament(&pool, "Solo Open", main).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/admin/").await;

    let change = format!("/admin/core/tournament/{event}/change/");
    let [host, one, two] = [main, first, second].map(|id| id.to_string());
    let fields = [
        ("name", "Joint Open"),
        ("short_name", "Joint"),
        ("manual_name", "Joint Open"),
        ("host", &host),
        ("co_hosts", &one),
        ("co_hosts", &two),
        ("season", "2025"),
        ("date", "2025-10-12"),
        ("num_rounds", "5"),
        ("num_teams", "32"),
        ("num_novice_teams", "0"),
        ("num_debaters", "64"),
        ("num_novice_debaters", "0"),
        ("qual_type", "0"),
        ("autoqual_bar", "0"),
        ("name_suffix", "0"),
    ];
    let saved = admin.submit(&app, &change, &fields).await;
    assert_eq!(saved.0, StatusCode::FOUND, "{}", saved.2);
    assert_eq!(co_hosts(&pool, event).await, [first, second]);
    let form = admin.get(&app, &change).await.2;
    assert_eq!(
        texts(&form, "select[name='co_hosts'] option[selected]").len(),
        2
    );

    // Both co-hosts match, but the tournament is listed once.
    let results = admin.get(&app, "/admin/core/tournament/?q=partner").await;
    assert_eq!(results.0, StatusCode::OK);
    let rows = texts(&results.2, "#result_list tbody tr");
    assert_eq!(rows.len(), 1);
    assert!(rows[0].contains("Joint Open"), "{rows:?}");

    let delete = format!("/admin/core/school/{first}/delete/");
    let preview = admin.get(&app, &delete).await;
    assert_eq!(preview.0, StatusCode::OK);
    assert!(preview.2.contains("ournament-school relationships: 1"));
    let deleted = admin.submit(&app, &delete, &[("post", "yes")]).await;
    assert_eq!(deleted.0, StatusCode::FOUND);
    assert_eq!(co_hosts(&pool, event).await, [second]);
    let host: i64 =
        sqlx::query_scalar("SELECT CAST(host_id AS BIGINT) FROM core_tournament WHERE id=$1")
            .bind(event)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(host, main);
}
