use axum::{
    Router,
    http::{StatusCode, header},
};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

const STATS: &str = "/core/debaters/partnership-paths/stats/";
const RESULTS: &str = "/core/debaters/partnership-paths/stats/results/";
const CLEAR: &str = "/core/debaters/partnership-paths/stats/clear-cache/";
const PERSONAL: &str = "/core/debaters/partnership-paths/person/";

async fn edge(pool: &AnyPool, first: i64, second: i64) -> i64 {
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
    team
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
async fn partnership_network_combines_aliases_and_distinct_tournaments_under_filters() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Network School").await;
    let second_campus = school(&pool, "Alternate Campus").await;
    let first = profile(&pool, "Alex Current", campus, Some("2025")).await;
    let alias = profile(&pool, "Alex Earlier", second_campus, Some("2024")).await;
    let second = profile(&pool, "Blair Teammate", campus, Some("2025")).await;
    let third = profile(&pool, "Casey Teammate", campus, Some("2025")).await;
    sqlx::query("UPDATE core_debater SET first_season='2000-01' WHERE id=$1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET first_season='',latest_season=NULL WHERE id=$1")
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Alex')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(first)
        .bind(alias)
        .execute(&pool)
        .await
        .unwrap();
    let partnership = edge(&pool, alias, second).await;
    let next = edge(&pool, second, third).await;
    let earlier = tournament(&pool, "Earlier Network Contest", campus).await;
    let later = tournament(&pool, "Later Network Contest", campus).await;
    sqlx::query("UPDATE core_tournament SET season='2024' WHERE id=$1")
        .bind(earlier)
        .execute(&pool)
        .await
        .unwrap();
    for (team, event, place) in [
        (partnership, earlier, 1),
        (partnership, later, 1),
        (next, later, 2),
    ] {
        sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES ($1,$2,1,$3,FALSE,TRUE)").bind(team).bind(event).bind(place).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,$1,$2,$3,'','manual','{}','P1','prelim')").bind(partnership).bind(next).bind(later).execute(&pool).await.unwrap();
    for (person, season, points) in [
        (first, "2024", 2.5),
        (alias, "2024", 3.),
        (alias, "2025", 7.),
    ] {
        sqlx::query("INSERT INTO core_qualpoints (debater_id,season,points) VALUES ($1,$2,$3)")
            .bind(person)
            .bind(season)
            .bind(points)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO core_toty (team_id,season,points,place,tied,marker_one,marker_two,
                 marker_three,marker_four,marker_five,marker_six)
                 VALUES ($1,'2024',12.5,1,FALSE,12.5,0,0,0,0,0),($1,'2025',5,1,FALSE,5,0,0,0,0,0)",
    )
    .bind(partnership)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_qual (debater_id,season,qual_type,points,place,tied)
                 VALUES ($1,'2024',1,-1,-1,FALSE),($2,'2024',2,-1,-1,FALSE),($2,'2025',2,-1,-1,FALSE)")
        .bind(first).bind(alias).execute(&pool).await.unwrap();
    let app = support::router(pool.clone());
    let path = "/core/debaters/partnership-paths/network/";
    let dashboard = public_page(&app, path).await;
    assert!(dashboard.contains("Apply filters"));
    assert!(dashboard.contains("id=\"partnership-network\""));
    let invalid = public_page(&app, &format!("{path}?min_tournaments=-1")).await;
    assert!(!invalid.contains("id=\"partnership-network\""));
    let data = format!("{path}data/");
    let all: Value = serde_json::from_str(&public_page(&app, &data).await).unwrap();
    assert_eq!(
        all["edges"],
        json!([{"from":first,"to":second,"tournaments":2},{"from":second,"to":third,"tournaments":1}])
    );
    let node = all["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == first)
        .unwrap();
    assert_eq!(
        node["schools"],
        json!(["Alternate Campus", "Network School"])
    );
    assert_eq!(node["qual_points"], 12.5);
    assert_eq!(node["toty_points"], 17.5);
    assert_eq!(node["qualification_count"], 2);
    assert_eq!(node["tournaments"], 2);
    assert_eq!(node["partner_count"], 1);
    assert_eq!(node["first_year"], 2000);
    assert_eq!(node["final_year"], 2025);
    let second_node = &all["nodes"].as_array().unwrap()[1];
    assert_eq!(second_node["id"], second);
    assert!(second_node["first_year"].is_null());
    assert!(second_node["final_year"].is_null());
    let filtered: Value = serde_json::from_str(
        &public_page(
            &app,
            &format!("{data}?from_season=2024&to_season=2024&schools={campus}"),
        )
        .await,
    )
    .unwrap();
    assert_eq!(
        filtered["edges"],
        json!([{"from":first,"to":second,"tournaments":1}])
    );
    let node = filtered["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == first)
        .unwrap();
    assert_eq!(node["qual_points"], 5.5);
    assert_eq!(node["toty_points"], 12.5);
    assert_eq!(node["qualification_count"], 1);
    assert_eq!(node["first_year"], 2000);
    assert_eq!(node["final_year"], 2025);
    for restriction in [
        "min_tournaments=2&from_season=2024&to_season=2024".to_owned(),
        format!("schools={second_campus}"),
    ] {
        let rejected: Value =
            serde_json::from_str(&public_page(&app, &format!("{data}?{restriction}")).await)
                .unwrap();
        assert_eq!(rejected, json!({"nodes":[],"edges":[]}));
    }
    for query in [
        "min_tournaments=-1",
        "from_season=2025&to_season=2024",
        "x_axis=invalid",
    ] {
        assert_eq!(
            support::send(&app, "GET", &format!("{data}?{query}"), &[], "")
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    let paths = format!("{path}paths/?first_debater={alias}&second_debater={third}");
    let route: Value = serde_json::from_str(&public_page(&app, &paths).await).unwrap();
    let ids: Vec<_> = route["paths"][0]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [first, second, third]);
    let disconnected: Value =
        serde_json::from_str(&public_page(&app, &format!("{paths}&min_tournaments=2")).await)
            .unwrap();
    assert_eq!(disconnected, json!({"paths":[]}));
    let pending = profile(&pool, "Pending Network Profile", campus, Some("2025")).await;
    sqlx::query("UPDATE core_debater SET temporary=TRUE WHERE id=$1")
        .bind(pending)
        .execute(&pool)
        .await
        .unwrap();
    for first_argument in ["invalid".to_owned(), pending.to_string()] {
        let endpoint =
            format!("{path}paths/?first_debater={first_argument}&second_debater={third}");
        assert_eq!(
            support::send(&app, "GET", &endpoint, &[], "").await.0,
            StatusCode::BAD_REQUEST
        );
    }

    sqlx::query(
        "INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id)
        SELECT id,$2 FROM core_teamresult WHERE team_id=$1 AND tournament_id=$3",
    )
    .bind(partnership)
    .bind(second)
    .bind(earlier)
    .execute(&pool)
    .await
    .unwrap();
    let public: Value = serde_json::from_str(&public_page(&app, &data).await).unwrap();
    assert_eq!(
        public["edges"],
        json!([{"from":second,"to":third,"tournaments":1}])
    );
}

#[tokio::test]
async fn partnership_statistics_keep_tied_diameters_until_an_admin_clears_the_cache() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    support::create_user(&pool, "partnership-reader").await;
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
    let (reader, _) = Browser::signin_as(&app, "partnership-reader", false, "/").await;
    assert!(!reader.get(&app, STATS).await.2.contains(CLEAR));
    assert_eq!(
        reader.submit(&app, CLEAR, &[]).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(public_page(&app, RESULTS).await, first);

    let (admin, _) = Browser::signin(&app, false, "/").await;
    let page = admin.get(&app, STATS).await;
    assert_eq!(page.0, StatusCode::OK);
    assert!(page.2.contains(CLEAR));
    assert_eq!(
        admin.get(&app, CLEAR).await.0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    let invalid = support::send(&app, "POST", CLEAR, &[("cookie", &admin.cookie)], "").await;
    assert_eq!(invalid.0, StatusCode::FORBIDDEN);
    assert_eq!(public_page(&app, RESULTS).await, first);
    let cleared = admin.submit(&app, CLEAR, &[]).await;
    assert_eq!(cleared.0, StatusCode::FOUND);
    assert_eq!(cleared.1[header::LOCATION], STATS);
    let (message, _) = support::cookie(&cleared.1, "messages").unwrap();
    let cookies = format!("{}; messages={message}", admin.cookie);
    let (status, headers, markup) =
        support::send(&app, "GET", STATS, &[("cookie", &cookies)], "").await;
    assert_eq!(status, StatusCode::OK);
    let document = Html::parse_document(&markup);
    let status = Selector::parse("[role=status]").unwrap();
    assert!(
        document
            .select(&status)
            .any(|notice| text(notice) == "Partnership statistics cache cleared.")
    );
    assert!(
        support::cookie(&headers, "messages")
            .unwrap()
            .1
            .contains("Max-Age=0")
    );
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
async fn public_partnership_paths_cap_alternatives_and_exclude_ineligible_people_and_teams() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Path University").await;
    let first = profile(&pool, "First Debater", campus, Some("2026")).await;
    let alias = profile(&pool, "Old Registration", campus, Some("2025")).await;
    let last = profile(&pool, "Final Debater", campus, Some("2026")).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'First Debater')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(first)
        .bind(alias)
        .execute(&pool)
        .await
        .unwrap();
    edge(&pool, first, alias).await;
    edge(&pool, first, last).await;
    edge(&pool, alias, last).await;
    for index in 0..6 {
        let middle = profile(&pool, &format!("Alternate {index}"), campus, None).await;
        edge(&pool, alias, middle).await;
        edge(&pool, middle, last).await;
    }
    let hidden_first = profile(&pool, "Excluded First", campus, None).await;
    let hidden_last = profile(&pool, "Excluded Final", campus, None).await;
    let pending = profile(&pool, "Pending Debater", campus, None).await;
    let synthetic = profile(&pool, "Placeholder Debater", campus, None).await;
    sqlx::query("UPDATE core_debater SET temporary=TRUE WHERE id=$1")
        .bind(pending)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(synthetic)
        .execute(&pool)
        .await
        .unwrap();
    for excluded in [pending, synthetic] {
        edge(&pool, hidden_first, excluded).await;
        edge(&pool, excluded, hidden_last).await;
    }
    let synthetic_team = edge(&pool, hidden_first, hidden_last).await;
    sqlx::query("UPDATE core_team SET synthetic=TRUE WHERE id=$1")
        .bind(synthetic_team)
        .execute(&pool)
        .await
        .unwrap();
    let redacted_team = edge(&pool, hidden_first, hidden_last).await;
    let event = tournament(&pool, "Redacted Path Open", campus).await;
    let award: i64 = sqlx::query_scalar(
        "INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,counts_for_points,ghost_points)
         VALUES ($1,$2,1,1,TRUE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(redacted_team).bind(event).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES ($1,$2)")
        .bind(award).bind(hidden_first).execute(&pool).await.unwrap();

    let exact = profile(&pool, "Alex Lee", campus, None).await;
    let begins = profile(&pool, "Alex Leeman", campus, None).await;
    let reversed = profile(&pool, "Lee Alex", campus, None).await;
    let excluded = profile(&pool, "Alex Lee", campus, None).await;
    sqlx::query("UPDATE core_debater SET temporary=TRUE WHERE id=$1")
        .bind(excluded)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool);
    let path = "/core/debaters/partnership-paths/";
    let network = async |start, end, filters: &str| {
        let path =
            format!("{path}network/paths/?first_debater={start}&second_debater={end}{filters}");
        serde_json::from_str::<Value>(&public_page(&app, &path).await).unwrap()
    };
    let ranked = network(first, last, "").await;
    let ids = ranked["paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| {
            path.as_array()
                .unwrap()
                .iter()
                .map(|node| node["id"].as_i64().unwrap())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ids.iter().map(Vec::len).collect::<Vec<_>>(),
        [2, 3, 3, 3, 3]
    );
    assert_eq!(ids[0], [first, last]);
    assert!(
        ids.iter()
            .all(|path| path.first() == Some(&first) && path.last() == Some(&last))
    );
    let alternatives: std::collections::BTreeSet<_> = ids[1..].iter().map(|path| path[1]).collect();
    assert_eq!(alternatives.len(), 4);
    assert_eq!(network(first, alias, "").await["paths"][0][0]["id"], first);
    assert_eq!(
        network(hidden_first, hidden_last, "").await,
        json!({"paths":[]})
    );
    assert_eq!(
        network(first, last, "&from_season=2025").await,
        json!({"paths":[]})
    );

    let page = public_page(
        &app,
        &format!("{path}?first_debater={first}&second_debater={last}"),
    )
    .await;
    assert!(page.contains("Fun"));
    assert!(page.contains("1 partnership"));
    let invalid = public_page(
        &app,
        &format!("{path}?first_debater={first}&second_debater={pending}"),
    )
    .await;
    assert!(invalid.contains("Select a valid choice."));
    let path = format!("{path}autocomplete/?q=++aLEX+++lee+");
    let choices: Value = serde_json::from_str(&public_page(&app, &path).await).unwrap();
    let ids = choices["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|choice| choice["id"].as_str().unwrap().parse::<i64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids, [exact, begins, reversed]);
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
