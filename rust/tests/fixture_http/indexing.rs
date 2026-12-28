use axum::{Router, http::StatusCode};
use scraper::{Html, Selector};
use sqlx::AnyPool;

use crate::support::{self, profile, school, tournament};

const ORIGIN: &str = "https://results.example.test";

fn public_site(pool: AnyPool) -> Router {
    black_rod::app(support::state(pool).with_public_origin(ORIGIN).unwrap())
}

struct Page {
    status: StatusCode,
    /// What the `X-Robots-Tag` header asks of search engines.
    robots: Option<String>,
    canonical: Option<String>,
    title: String,
    description: Option<String>,
    body: String,
}

async fn visit(app: &Router, path: &str, accept: &str) -> Page {
    let (status, headers, body) = support::send(app, "GET", path, &[("accept", accept)], "").await;
    let html = Html::parse_document(&body);
    let attribute = |selector: &str, name: &str| {
        let found: Vec<_> = html
            .select(&Selector::parse(selector).unwrap())
            .map(|element| element.attr(name).unwrap().to_owned())
            .collect();
        assert!(found.len() < 2, "{path} repeats {selector}: {found:?}");
        found.into_iter().next()
    };
    Page {
        status,
        robots: headers
            .get("x-robots-tag")
            .map(|value| value.to_str().unwrap().to_owned()),
        canonical: attribute("link[rel=canonical]", "href"),
        description: attribute("meta[name=description]", "content"),
        title: html
            .select(&Selector::parse("title").unwrap())
            .next()
            .map(|title| title.text().collect::<String>().trim().to_owned())
            .unwrap_or_default(),
        body,
    }
}

async fn execute(pool: &AnyPool, sql: String) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(pool)
        .await
        .unwrap();
}

/// A speaker award, so that the event has a result to show.
async fn award(pool: &AnyPool, event: i64, person: i64) {
    execute(
        pool,
        format!(
            "INSERT INTO core_speakerresult (type_of_place,place,debater_id,tournament_id,tie,
                counts_for_points,hidden_from_profile) VALUES (1,1,{person},{event},FALSE,TRUE,FALSE)"
        ),
    )
    .await;
}

#[tokio::test]
async fn search_engines_get_one_address_per_page_and_skip_the_rest() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Northern University").await;
    let person = profile(&pool, "Avery Speaker", campus, Some("2025")).await;
    let event = tournament(&pool, "Autumn Open", campus).await;
    award(&pool, event, person).await;
    let app = public_site(pool);

    let debater = format!("/core/debaters/{person}");
    let campus = format!("/core/schools/{campus}");
    let event = format!("/core/tournaments/{event}");
    for (path, address) in [
        ("/", "/"),
        ("/?default=soty", "/"),
        ("/?season=2026&default=coty", "/"),
        ("/?season=unknown", "/"),
        ("/?season=2012&default=toty", "/?season=2012"),
        (&debater, &debater),
        (&format!("{debater}?season=2025&all=1"), &debater),
        (&campus, &campus),
        (&format!("{campus}?season=2025&default=coty"), &campus),
        (&format!("{event}?from=mail"), &event),
        ("/core/debaters/", "/core/debaters/"),
    ] {
        // The second visit reads the cached copy.
        for visitor in ["first", "second"] {
            let page = visit(&app, path, "text/html").await;
            assert_eq!(page.status, StatusCode::OK, "{path}");
            assert_eq!(page.robots, None, "{path} on the {visitor} visit");
            assert_eq!(
                page.canonical,
                Some(format!("{ORIGIN}{address}")),
                "{path} on the {visitor} visit"
            );
        }
    }

    let api = format!("/api/debaters/{person}/detail/");
    for (path, accept, robots) in [
        (api.as_str(), "application/json", "noindex, nofollow"),
        (&api, "text/html", "noindex, nofollow"),
        (
            &format!("/llm/?endpoint={api}"),
            "text/html",
            "noindex, nofollow",
        ),
        ("/llm/oty-guide/", "text/html", "noindex, nofollow"),
        ("/core/debaters/?sort=last_name", "text/html", "noindex"),
        ("/core/tournaments/?page=2", "text/html", "noindex"),
        ("/core/toty?season=2025", "text/html", "noindex"),
        ("/core/dino-judges/", "text/html", "noindex"),
        ("/search/?q=avery", "text/html", "noindex"),
    ] {
        for visitor in ["first", "second"] {
            let page = visit(&app, path, accept).await;
            assert_eq!(page.status, StatusCode::OK, "{path}");
            assert_eq!(
                page.robots.as_deref(),
                Some(robots),
                "{path} on the {visitor} visit"
            );
            assert_eq!(page.canonical, None, "{path}");
        }
    }

    // A page in the public menu belongs in results, except the lists of people to contact.
    // The bylaws history is skipped because it is read from GitHub.
    let home = visit(&app, "/", "text/html").await;
    let menu: Vec<_> = Html::parse_document(&home.body)
        .select(&Selector::parse("a.apda-dropdown-item").unwrap())
        .map(|link| link.attr("href").unwrap().to_owned())
        .filter(|path| path != "/bylaws/history/")
        .collect();
    assert!(menu.len() > 10);
    for path in menu {
        let page = visit(&app, &path, "text/html").await;
        assert_eq!(
            page.robots.is_some(),
            path.starts_with("/core/dino-"),
            "{path}"
        );
    }

    // A redirect hands its standing to the page it leads to.
    let (status, headers, _) = support::send(&app, "GET", "/stats", &[], "").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert!(!headers.contains_key("x-robots-tag"));
    let styles = "/static/apda-nav/apda-nav.css";
    let (status, headers, _) = support::send(&app, "GET", styles, &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!headers.contains_key("x-robots-tag"));
}

#[tokio::test]
async fn the_sitemap_names_public_pages_that_open_at_that_address() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Northern University").await;
    let person = profile(&pool, "Avery Speaker", campus, Some("2025")).await;
    let event = tournament(&pool, "Autumn Open", campus).await;
    award(&pool, event, person).await;
    let unlisted_campus = school(&pool, "Unconfirmed College").await;
    let unconfirmed = profile(&pool, "Unconfirmed Entry", campus, Some("2025")).await;
    let imported = profile(&pool, "Imported Entry", campus, Some("2025")).await;
    let upcoming = tournament(&pool, "Next Open", campus).await;
    execute(
        &pool,
        format!(
            "UPDATE core_school SET temporary=TRUE WHERE id={unlisted_campus};
             UPDATE core_debater SET temporary=TRUE WHERE id={unconfirmed};
             UPDATE core_debater SET synthetic=TRUE WHERE id={imported};
             INSERT INTO core_team (id,name,short_name,synthetic) VALUES (5,'Northern AS','',FALSE);
             INSERT INTO core_motion (id,text,background_slide,created_at,updated_at)
                VALUES (3,'This house would publish its results.','',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP);
             INSERT INTO core_video (id,round,\"case\",description,link,password,permissions,
                lo_id,mg_id,mo_id,pm_id,tournament_id) VALUES
                (1,9,'','','https://example.invalid/final','',0,{person},{person},{person},{person},{event}),
                (2,8,'','','https://example.invalid/semi','',1,{person},{person},{person},{person},{event});
             INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
                is_active,is_staff,is_superuser,can_view_private_videos)
                VALUES (1,'author','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE);
             INSERT INTO core_resource (id,title,resource_type,content_link,description,usage_permissions,
                viewing_permission,created_by_id,created_at,updated_at) VALUES
                (1,'Open guide','writeup','https://example.invalid/open','','',0,1,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP),
                (2,'Members guide','writeup','https://example.invalid/members','','',1,1,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP);"
        ),
    )
    .await;
    let app = public_site(pool);

    let (_, _, rules) = support::send(&app, "GET", "/robots.txt", &[], "").await;
    assert_eq!(
        rules,
        format!("User-agent: *\nAllow: /\nSitemap: {ORIGIN}/sitemap.xml")
    );
    let (status, headers, xml) = support::send(&app, "GET", "/sitemap.xml", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/xml");
    let paths: Vec<_> = xml
        .split("<loc>")
        .skip(1)
        .map(|entry| entry.split_once("</loc>").unwrap().0)
        .map(|address| address.strip_prefix(ORIGIN).unwrap())
        .collect();
    let mut records: Vec<_> = paths
        .iter()
        .filter(|path| path.ends_with(|last: char| last.is_ascii_digit()) && !path.contains('?'))
        .map(|path| (*path).to_owned())
        .collect();
    records.sort();
    assert_eq!(
        records,
        [
            format!("/core/debaters/{person}"),
            "/core/motions/3".into(),
            "/core/resources/1".into(),
            format!("/core/schools/{campus}"),
            format!("/core/tournaments/{event}"),
            "/core/videos/1".into(),
        ],
        "{upcoming} has no results yet, and nobody signed out can open the others"
    );
    assert_eq!(paths[..2], ["/", "/?season=2025"]);
    assert!(paths.contains(&"/?season=1996"));
    assert!(paths.contains(&"/core/schedules/"));

    for path in paths {
        // This page reads its history from GitHub.
        if path == "/bylaws/history/" {
            continue;
        }
        let page = visit(&app, path, "text/html").await;
        assert_eq!(page.status, StatusCode::OK, "{path}");
        assert_eq!(page.robots, None, "{path}");
        assert_eq!(page.canonical, Some(format!("{ORIGIN}{path}")), "{path}");
        assert!(page.title.contains("APDA") || path.contains("partnership-paths"));
    }
}

#[tokio::test]
async fn titles_and_descriptions_name_the_person_school_and_event() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Smith & \"Wesson\" College").await;
    let person = profile(&pool, "Ana O'Neil-<Marks>", campus, Some("2012")).await;
    let newcomer = profile(&pool, "Bo Lee", campus, Some("2025")).await;
    let unaffiliated = school(&pool, "Unaffiliated").await;
    let solo = profile(&pool, "Bo Lee", unaffiliated, None).await;
    let modern = tournament(&pool, "Yale IV", campus).await;
    let early = tournament(&pool, "Smith Open", campus).await;
    let standing = |table: &str, person: i64, season: i32, place: i32| {
        format!(
            "INSERT INTO {table} (season,points,debater_id,place,tied,marker_one,marker_two,
                marker_three,marker_four,marker_five,marker_six)
             VALUES ('{season}',50,{person},{place},FALSE,0,0,0,0,0,0);"
        )
    };
    execute(
        &pool,
        [
            format!("UPDATE core_debater SET first_season='2010' WHERE id={person};"),
            format!(
                "UPDATE core_debater SET school_id=NULL,first_season=NULL,latest_season=NULL
                 WHERE id={newcomer};"
            ),
            format!("UPDATE core_tournament SET date='1985-03-01',season='1984' WHERE id={early};"),
            standing("core_soty", person, 2012, 3),
            standing("core_soty", person, 2011, 11),
            // Outside the top ten, so left off the summary people see on Google.
            standing("core_noty", person, 2010, 11),
            standing("core_soty", newcomer, 2025, 131),
            "INSERT INTO core_motion (id,text,background_slide,created_at,updated_at) VALUES
                (1,'This house would ban \"exit\" polls.','',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP);"
                .to_owned(),
        ]
        .concat(),
    )
    .await;
    let app = public_site(pool);
    let page = async |path: String| visit(&app, &path, "text/html").await;

    let shown = page(format!("/core/debaters/{person}")).await;
    assert_eq!(
        shown.title,
        "Ana O'Neil-<Marks>, Smith & \"Wesson\" College · APDA Debate Results"
    );
    assert_eq!(
        shown.description.as_deref(),
        Some(
            "Ana O'Neil-<Marks> debated for Smith & \"Wesson\" College in the American Parliamentary \
             Debate Association, 2010-11 to 2012-13. Speaker of the Year: 3rd in 2012-13. \
             Tournament results, speaker awards and partners."
        )
    );
    for id in [newcomer, solo] {
        let shown = page(format!("/core/debaters/{id}")).await;
        assert_eq!(shown.title, "Bo Lee · APDA Debate Results");
        assert_eq!(
            shown.description.as_deref(),
            Some(
                "Bo Lee debated in the American Parliamentary Debate Association. \
                 Tournament results, speaker awards and partners."
            )
        );
    }
    assert_eq!(
        page(format!("/core/schools/{campus}")).await.title,
        "Smith & \"Wesson\" College · APDA Debate Results"
    );
    let shown = page(format!("/core/tournaments/{modern}")).await;
    assert_eq!(shown.title, "Yale IV, October 2025 · APDA Debate Results");
    assert_eq!(
        shown.description.as_deref(),
        Some(
            "Team and speaker results from the Yale IV debate tournament in the 2025-26 season \
             of the American Parliamentary Debate Association (APDA)."
        )
    );
    // Old records give only the half of the season.
    assert_eq!(
        page(format!("/core/tournaments/{early}")).await.title,
        "Smith Open, Spring 1985 · APDA Debate Results"
    );
    assert_eq!(
        page("/core/motions/1".into()).await.title,
        "This house would ban \"exit\" polls. · APDA Motions"
    );

    let home = page("/".into()).await;
    assert_eq!(home.title, "APDA Results · 2026-27 Debate Standings");
    let html = Html::parse_document(&home.body);
    let site: serde_json::Value = serde_json::from_str(
        &html
            .select(&Selector::parse("script[type='application/ld+json']").unwrap())
            .next()
            .unwrap()
            .inner_html(),
    )
    .unwrap();
    assert_eq!(site["name"], "APDA Results");
    assert_eq!(site["url"], format!("{ORIGIN}/"));
    let past = page("/?season=2012".into()).await;
    assert_eq!(past.title, "2012-13 Debate Standings · APDA Results");
    assert!(!past.body.contains("application/ld+json"));
}
