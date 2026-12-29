use axum::{Router, http::StatusCode};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::{
    qualification::rebuild,
    support::{self, Browser, profile, school, tournament},
};

const SOURCE: &str = "https://web.archive.org/web/2000/http://www.apdaweb.org/results/open.html";

async fn mark(pool: &AnyPool, table: &str, id: i64) {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {table} SET recovered=TRUE WHERE id=$1"
    )))
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

async fn marked(pool: &AnyPool, table: &str) -> Vec<i64> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT CAST(id AS BIGINT) FROM {table} WHERE recovered ORDER BY id"
    )))
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn people(pool: &AnyPool) -> Vec<i64> {
    sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_debater ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn pair(pool: &AnyPool, name: &str, members: [i64; 2]) -> i64 {
    let team = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,$1,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    for member in members {
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(team)
            .bind(member)
            .execute(pool)
            .await
            .unwrap();
    }
    team
}

async fn standing(pool: &AnyPool, table: &str, owner: &str, id: i64, season: &str, points: f64) {
    let markers = ["one", "two", "three", "four", "five", "six"]
        .map(|name| format!("marker_{name}"))
        .join(",");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {table} (season,points,{owner},place,tied,{markers})
         VALUES ($1,$2,$3,1,FALSE,$2,0,0,0,0,0)"
    )))
    .bind(season)
    .bind(points)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

async fn page(app: &Router, path: &str) -> String {
    let (status, _, body) = support::send(app, "GET", path, &[], "").await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body.replace("&#x2f;", "/")
}

async fn api(app: &Router, path: &str) -> Value {
    let (status, _, body) =
        support::send(app, "GET", path, &[("accept", "application/json")], "").await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn recovered_records_stay_public_and_say_where_they_came_from() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Archive College").await;
    let current = profile(&pool, "Current Member", campus, Some("2025")).await;
    let first = profile(&pool, "Olden Archivist", campus, Some("1999")).await;
    let second = profile(&pool, "Olden Librarian", campus, Some("1999")).await;
    let team = pair(&pool, "Archive College AL", [first, second]).await;
    let recent = tournament(&pool, "Present Open", campus).await;
    let event = tournament(&pool, "Archive Open", campus).await;
    sqlx::query(
        "UPDATE core_tournament SET season='1999',date='1999-10-15',source_url=$1 WHERE id=$2",
    )
    .bind(SOURCE)
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
         VALUES ($1,$2,1,1,FALSE,TRUE)",
    )
    .bind(team)
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    for tournament in [recent, event] {
        sqlx::query(
            "INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
             VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)",
        )
        .bind(current)
        .bind(tournament)
        .execute(&pool)
        .await
        .unwrap();
    }
    standing(&pool, "core_toty", "team_id", team, "1999", 41.5).await;
    for (table, id) in [
        ("core_debater", first),
        ("core_debater", second),
        ("core_team", team),
        ("core_tournament", event),
    ] {
        mark(&pool, table, id).await;
    }

    let app = support::router(pool.clone());
    let label = "Recovered from old records.";
    let tournament = page(&app, &format!("/core/tournaments/{event}")).await;
    assert!(tournament.contains(label));
    assert!(tournament.contains("See the original page"));
    assert!(tournament.contains(&format!("href=\"{SOURCE}\"")));
    assert!(tournament.contains("Archive College AL"));
    for path in [
        format!("/core/debaters/{first}"),
        format!("/core/teams/{team}"),
    ] {
        let body = page(&app, &path).await;
        assert!(body.contains(label), "{path}");
        assert!(!body.contains("See the original page"), "{path}");
    }
    for path in [
        format!("/core/debaters/{current}"),
        format!("/core/schools/{campus}?season=2025"),
        format!("/core/tournaments/{recent}"),
    ] {
        let body = page(&app, &path).await;
        assert!(!body.contains(label), "{path}");
        assert!(!body.contains("Recovered from"), "{path}");
    }
    let matched = "matched to this profile by name";
    for (id, shown) in [(current, true), (first, false)] {
        let season = page(&app, &format!("/core/debaters/{id}?season=1999")).await;
        assert!(season.contains("Archive Open") && season.contains(matched) == shown);
    }
    let season = page(&app, "/?season=1999").await;
    assert!(season.contains("Recovered from") && season.contains("Watch the season replay"));
    assert!(!page(&app, "/?season=2025").await.contains("Recovered from"));
    assert!(
        page(&app, "/search/?q=Archivist")
            .await
            .contains(&format!("/core/debaters/{first}"))
    );

    let detail = api(&app, &format!("/api/tournaments/{event}/detail/")).await;
    assert_eq!(detail["tournament"]["recovered"], true);
    assert_eq!(detail["tournament"]["source_url"], SOURCE);
    let person = api(&app, &format!("/api/debaters/{first}/detail/")).await;
    assert_eq!(person["debater"]["recovered"], true);
    let detail = api(&app, &format!("/api/tournaments/{recent}/detail/")).await;
    assert!(detail["tournament"].get("recovered").is_none());
    assert!(detail["tournament"].get("source_url").is_none());
    let person = api(&app, &format!("/api/debaters/{current}/detail/")).await;
    assert!(person["debater"].get("recovered").is_none());

    // Older records were added last, but they do not push current ones off the first page.
    let directory = page(&app, "/core/debaters/").await;
    let position = |id: i64| directory.find(&format!("/core/debaters/{id}\"")).unwrap();
    assert!(position(current) < position(first));
    let directory = page(&app, "/core/tournaments/?season=").await;
    let position = |id: i64| {
        directory
            .find(&format!("/core/tournaments/{id}\""))
            .unwrap()
    };
    assert!(position(recent) < position(event));

    // One season's speaker table is lost, and only the winner is on record.
    let winner_only = "list of past winners";
    assert!(!season.contains(winner_only));
    standing(&pool, "core_soty", "debater_id", first, "1999", 0.0).await;
    let app = support::router(pool.clone());
    let season = page(&app, "/?season=1999").await;
    assert!(season.contains(winner_only) && season.contains("Olden Archivist"));
    assert!(season.contains("/standings/replay/?season=1999&amp;default=toty"));
    assert!(!season.contains("/standings/replay/?season=1999&amp;default=soty"));

    // The league published 1996-97 without points, so there is nothing to replay.
    sqlx::query("UPDATE core_tournament SET season='1996' WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    standing(&pool, "core_toty", "team_id", team, "1996", 0.0).await;
    let season = page(&app, "/?season=1996").await;
    assert!(season.contains("lists only places") && !season.contains("Watch the season replay"));
}

#[tokio::test]
async fn a_partial_list_shows_the_places_on_record() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Archive College").await;
    let event = tournament(&pool, "Archive Open", campus).await;
    mark(&pool, "core_tournament", event).await;
    // Both divisions were published. There is no surviving second novice team.
    for (name, varsity, novice) in [
        ("Second", Some(2), None),
        ("Seventh", Some(7), Some(1)),
        ("Novice Third", None, Some(3)),
        ("Novice Sixth", None, Some(6)),
    ] {
        let members = [
            profile(&pool, &format!("{name} One"), campus, Some("1993")).await,
            profile(&pool, &format!("{name} Two"), campus, Some("1993")).await,
        ];
        let team = pair(&pool, &format!("Archive {name}"), members).await;
        for (division, place) in [(1, varsity), (0, novice)] {
            let Some(place) = place else { continue };
            sqlx::query(
                "INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
                 VALUES ($1,$2,$3,$4,FALSE,TRUE)",
            )
            .bind(team)
            .bind(event)
            .bind(division)
            .bind(place)
            .execute(&pool)
            .await
            .unwrap();
        }
    }

    let app = support::router(pool.clone());
    let body = page(&app, &format!("/core/tournaments/{event}")).await;
    let labels: Vec<&str> = body
        .split("<td>")
        .filter_map(|cell| cell.split_once("</td>"))
        .map(|(cell, _)| cell.trim())
        .filter(|cell| ["1st", "2nd"].contains(cell) || cell.ends_with("-Finalist"))
        .collect();
    assert_eq!(
        labels,
        [
            "2nd",
            "Quarter-Finalist",
            "1st",
            "Semi-Finalist",
            "Quarter-Finalist"
        ]
    );
    assert!(body.contains("Recovered from old records."));

    let detail = api(&app, &format!("/api/tournaments/{event}/detail/")).await;
    let places = |division: &str| {
        let awards = detail["team_awards"][division].as_array().unwrap().iter();
        awards
            .map(|award| award["place"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(places("varsity"), [2, 7]);
    assert_eq!(places("novice"), [1, 3, 6]);

    // The same overlap in a standard scoring list keeps the normal convention.
    sqlx::query("UPDATE core_tournament SET recovered=FALSE WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    let path = format!("/api/tournaments/{event}/detail/");
    // Start with an empty response cache after each direct database edit.
    let app = support::router(pool.clone());
    let standard = api(&app, &path).await;
    assert_eq!(
        standard["team_awards"]["novice"].as_array().unwrap().len(),
        2
    );
    assert_eq!(standard["team_awards"]["novice"][0]["place"], 3);
    let ordinary = page(&app, &format!("/core/tournaments/{event}")).await;
    assert!(!ordinary.contains(">1st</td>"));
    assert_eq!(ordinary.matches(">2nd</td>").count(), 2);

    // Adding a non-scoring varsity result to an existing tournament must
    // never remove the novice winner, even when the same pair already exists.
    sqlx::query(
        "UPDATE core_teamresult SET counts_for_points=FALSE
                 WHERE tournament_id=$1 AND type_of_place=1 AND place=7",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool.clone());
    let supplemented = api(&app, &path).await;
    for division in ["varsity", "novice"] {
        let ranks: Vec<_> = supplemented["team_awards"][division]
            .as_array()
            .unwrap()
            .iter()
            .map(|award| award["place"].clone())
            .collect();
        assert_eq!(ranks, places(division));
    }
    let restored = page(&app, &format!("/core/tournaments/{event}")).await;
    assert!(restored.contains(">1st</td>"));
    assert_eq!(restored.matches(">2nd</td>").count(), 1);

    // An unrelated varsity finisher does not change the novice list.
    sqlx::query(
        "UPDATE core_teamresult SET counts_for_points=(place<>2)
         WHERE tournament_id=$1 AND type_of_place=1",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool.clone());
    let unrelated = api(&app, &path).await;
    assert_eq!(
        unrelated["team_awards"]["novice"],
        standard["team_awards"]["novice"]
    );

    // Non-placing participation is not an award and cannot switch this behavior.
    sqlx::query(
        "UPDATE core_teamresult SET place=-1 WHERE tournament_id=$1 AND NOT counts_for_points",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool.clone());
    let participation = api(&app, &path).await;
    assert_eq!(
        participation["team_awards"]["novice"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // A lower non-scoring novice rank must stay in its original position.
    sqlx::query(
        "UPDATE core_teamresult SET counts_for_points=FALSE
         WHERE tournament_id=$1 AND type_of_place=0 AND place=6",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool);
    let recorded = page(&app, &format!("/core/tournaments/{event}")).await;
    assert!(recorded.contains(">1st</td>"));
    assert!(!recorded.contains(">2nd</td>"));
}

#[tokio::test]
async fn early_seasons_show_fall_or_spring_instead_of_a_day() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Archive College").await;
    let mut events = Vec::new();
    for (name, season, date) in [
        ("Autumn Open", "1993", "1993-10-15"),
        ("Thaw Open", "1993", "1994-02-15"),
        ("Later Open", "1996", "1996-10-04"),
    ] {
        let event = tournament(&pool, name, campus).await;
        sqlx::query("UPDATE core_tournament SET season=$1,date=$2 WHERE id=$3")
            .bind(season)
            .bind(date)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        events.push(event);
    }
    let app = support::router(pool.clone());
    for (event, shown) in events
        .iter()
        .zip(["Fall 1993", "Spring 1994", "Oct. 4, 1996"])
    {
        let body = page(&app, &format!("/core/tournaments/{event}")).await;
        assert!(body.contains(&format!("<dd>{shown}</dd>")), "{shown}");
    }

    let members = [
        profile(&pool, "First Speaker", campus, Some("1993")).await,
        profile(&pool, "Second Speaker", campus, Some("1993")).await,
    ];
    let team = pair(&pool, "Archive FS", members).await;
    sqlx::query(
        "INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
         VALUES ($1,$2,1,1,FALSE,TRUE)",
    )
    .bind(team)
    .bind(events[0])
    .execute(&pool)
    .await
    .unwrap();
    for path in [
        format!("/core/debaters/{}", members[0]),
        format!("/core/teams/{team}"),
        format!("/core/schools/{campus}?season=1993"),
        "/core/tournaments/?season=1993".to_owned(),
    ] {
        let body = page(&app, &path).await;
        assert!(body.contains("Fall 1993"), "{path}");
        assert!(!body.contains("Oct 15"), "{path}");
    }

    let early = page(&app, "/core/schedules/?season=1993").await;
    assert!(early.contains(">Fall 1993</time>") && early.contains(">Spring 1994</time>"));
    assert!(!early.contains("Oct 15") && !early.contains("Feb 15"));
    assert!(!early.contains("Download .ics") && !early.contains("id=\"period\""));
    let later = page(&app, "/core/schedules/?season=1996").await;
    assert!(later.contains(">Oct 4–5</time>"));
    assert!(later.contains("Download .ics") && later.contains("id=\"period\""));

    for (season, events) in [(1993, 0), (1996, 1)] {
        let calendar = page(&app, &format!("/core/schedules/apda.ics?season={season}")).await;
        assert!(calendar.starts_with("BEGIN:VCALENDAR"));
        assert_eq!(calendar.matches("BEGIN:VEVENT").count(), events);
    }
}

#[tokio::test]
async fn early_seasons_show_a_rank_instead_of_a_round() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Archive College").await;
    for (index, (season, date, shown, hidden)) in [
        ("1992", "1993-03-12", "7th", "Quarter-Finalist"),
        ("1996", "1997-03-12", "Quarter-Finalist", "7th"),
    ]
    .into_iter()
    .enumerate()
    {
        let event = tournament(&pool, &format!("Open {season}"), campus).await;
        sqlx::query("UPDATE core_tournament SET season=$1,date=$2 WHERE id=$3")
            .bind(season)
            .bind(date)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        let members = [
            profile(&pool, &format!("First {index}"), campus, Some(season)).await,
            profile(&pool, &format!("Second {index}"), campus, Some(season)).await,
        ];
        let team = pair(&pool, &format!("Archive {index}"), members).await;
        sqlx::query(
            "INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
             VALUES ($1,$2,1,7,FALSE,TRUE)",
        )
        .bind(team)
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();

        let app = support::router(pool.clone());
        for path in [
            format!("/core/tournaments/{event}"),
            format!("/core/teams/{team}"),
            format!("/core/debaters/{}", members[0]),
        ] {
            let body = page(&app, &path).await;
            assert!(body.contains(&format!(">{shown}</td>")), "{path}");
            assert!(!body.contains(&format!(">{hidden}</td>")), "{path}");
        }
        for path in [
            format!("/api/tournaments/{event}/detail/"),
            format!("/api/teams/{team}/detail/"),
            format!("/api/debaters/{}/detail/", members[0]),
        ] {
            let body = api(&app, &path).await.to_string();
            assert!(
                body.contains(&format!(r#""place_display":"{shown}""#)),
                "{path}"
            );
            assert!(!body.contains(hidden), "{path}");
        }
    }
}

#[tokio::test]
async fn the_school_list_for_other_software_leaves_out_recovered_schools() {
    let (_directory, pool) = support::empty_sqlite().await;
    let current = school(&pool, "Current College").await;
    let old = school(&pool, "Archive College").await;
    mark(&pool, "core_school", old).await;
    let app = support::router(pool.clone());
    let list = api(&app, "/api/schools/all/").await;
    assert_eq!(list["count"], 1);
    assert_eq!(list["schools"][0]["id"], current);
    assert!(
        page(&app, "/core/schools/")
            .await
            .contains("Archive College")
    );
    page(&app, &format!("/core/schools/{old}?season=1999")).await;

    sqlx::query("UPDATE core_school SET recovered=FALSE WHERE id=$1")
        .bind(old)
        .execute(&pool)
        .await
        .unwrap();
    // A new router, because the list is cached for a few minutes.
    let list = api(&support::router(pool), "/api/schools/all/").await;
    assert_eq!(list["count"], 2);
}

#[tokio::test]
async fn name_searches_list_current_people_first() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Search College").await;
    let current = profile(&pool, "Zoe Later Sharedname", campus, Some("2025")).await;
    let older = profile(&pool, "Ada Sharedname", campus, Some("1999")).await;
    mark(&pool, "core_debater", older).await;

    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    for path in [
        "/core/debaters/autocomplete?q=Sharedname",
        "/core/debaters/partnership-paths/autocomplete/?q=Sharedname",
        "/immaculate-grid/search/?q=Sharedname",
    ] {
        let body: Value = serde_json::from_str(&browser.get(&app, path).await.2).unwrap();
        let found = body["results"].as_array().unwrap().iter();
        let ids: Vec<String> = found
            .map(|person| person["id"].to_string().replace('"', ""))
            .collect();
        assert_eq!(ids, [current.to_string(), older.to_string()], "{path}");
    }
    let body = page(&app, "/search/?q=Sharedname").await;
    let position = |id: i64| body.find(&format!("/core/debaters/{id}\"")).unwrap();
    assert!(position(current) < position(older));
    assert_eq!(body.matches(">Recovered</span>").count(), 1);
}

#[tokio::test]
async fn recalculating_standings_leaves_old_seasons_and_their_people_alone() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Standings College").await;
    let speaker = profile(&pool, "Only Speaker", campus, Some("2004")).await;
    let novice = profile(&pool, "Only Novice", campus, Some("2004")).await;
    let first = profile(&pool, "Team First", campus, Some("2004")).await;
    let second = profile(&pool, "Team Second", campus, Some("2004")).await;
    let team = pair(&pool, "Standings College FS", [first, second]).await;
    let unused = profile(&pool, "Unused Entry", campus, Some("2025")).await;
    let forgotten = pair(&pool, "Unused Team", [first, unused]).await;
    for (table, owner, id) in [
        ("core_toty", "team_id", team),
        ("core_soty", "debater_id", speaker),
        ("core_noty", "debater_id", novice),
    ] {
        standing(&pool, table, owner, id, "2004", 41.5).await;
    }
    let standings = async || {
        sqlx::query_as::<_, (f64, f64, f64)>(
            "SELECT (SELECT points FROM core_toty WHERE season='2004'),
                    (SELECT points FROM core_soty WHERE season='2004'),
                    (SELECT points FROM core_noty WHERE season='2004')",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    for award in ["toty", "soty", "noty", "coty"] {
        let refused = admin
            .submit(
                &app,
                "/core/rankings-recompute/",
                &[("season", "2004"), ("ranking_type", award)],
            )
            .await;
        let body: Value = serde_json::from_str(&refused.2).unwrap();
        assert_eq!(body["success"], false);
        assert!(body["error"].as_str().unwrap().contains("2005-06"));
    }
    for award in ["toty", "soty"] {
        rebuild(&app, &admin, "2025", award).await;
    }
    assert_eq!(standings().await, (41.5, 41.5, 41.5));
    assert_eq!(people(&pool).await, [speaker, novice, first, second]);
    let teams: Vec<i64> = sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_team")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(teams, [team]);
    assert_ne!(forgotten, team);
}

#[tokio::test]
async fn merging_keeps_published_points_and_settles_the_label() {
    let (_directory, pool) = support::empty_sqlite().await;
    let staff = support::create_staff(&pool).await;
    let campus = school(&pool, "Merge Archive College").await;
    let confirmed = profile(&pool, "Robin Example", campus, Some("2005")).await;
    let older = profile(&pool, "Rob Example", campus, Some("2002")).await;
    let oldest = profile(&pool, "Unknown Example", campus, Some("1999")).await;
    for id in [older, oldest] {
        mark(&pool, "core_debater", id).await;
        sqlx::query(
            "INSERT INTO core_soty (season,points,debater_id,place,tied,
                marker_one,marker_two,marker_three,marker_four,marker_five,marker_six)
             VALUES ($1,37,$2,4,FALSE,20,17,0,0,0,0)",
        )
        .bind(if id == older { "2002" } else { "1999" })
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    }
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let merge = async |keep: i64, remove: i64| {
        let request: i64 = sqlx::query_scalar(
            "INSERT INTO core_mergedebaterrequest (requested_by_id,primary_debater_id,secondary_debater_id,
                primary_name,secondary_name,primary_school_name,secondary_school_name,status,created_at,denial_reason)
             VALUES ($1,$2,$3,'','','','','pending',CURRENT_TIMESTAMP,'') RETURNING CAST(id AS BIGINT)",
        )
        .bind(staff)
        .bind(keep)
        .bind(remove)
        .fetch_one(&pool)
        .await
        .unwrap();
        let (status, _, body) = admin
            .submit(
                &app,
                "/core/merge-debaters/review/",
                &[("action", "approve"), ("request_id", &request.to_string())],
            )
            .await;
        assert_eq!(status, StatusCode::FOUND, "{body}");
    };
    // Two recovered people are still recovered. A confirmed profile settles who they were.
    merge(older, oldest).await;
    assert_eq!(people(&pool).await, [confirmed, older]);
    assert_eq!(marked(&pool, "core_debater").await, [older]);
    merge(older, confirmed).await;
    assert_eq!(people(&pool).await, [older]);
    assert_eq!(marked(&pool, "core_debater").await, [0_i64; 0]);
    let standings: Vec<(String, f64, i64)> = sqlx::query_as(
        "SELECT season,points,CAST(place AS BIGINT) FROM core_soty WHERE debater_id=$1 ORDER BY season",
    )
    .bind(older)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        standings,
        [("1999".to_owned(), 37.0, 4), ("2002".to_owned(), 37.0, 4)]
    );
}

#[tokio::test]
async fn administrators_can_label_and_clear_several_records_at_once() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Label College").await;
    let first = profile(&pool, "Label First", campus, Some("1999")).await;
    let second = profile(&pool, "Label Second", campus, Some("1999")).await;
    let third = profile(&pool, "Label Third", campus, Some("2025")).await;
    let event = tournament(&pool, "Label Open", campus).await;
    let viewer = support::create_user(&pool, "label-viewer").await;
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(viewer)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
         SELECT $1,p.id FROM auth_permission p JOIN django_content_type c ON c.id=p.content_type_id
         WHERE c.app_label='core' AND p.codename='view_debater'",
    )
    .bind(viewer)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (viewer, _) = Browser::signin_as(&app, "label-viewer", false, "/").await;
    let ids = [first.to_string(), second.to_string()];
    let selection = |action: &'static str| {
        vec![
            ("action", action),
            ("_selected_action", ids[0].as_str()),
            ("_selected_action", ids[1].as_str()),
        ]
    };
    let list = "/admin/core/debater/";
    let label = "Label selected debaters as recovered";
    assert!(admin.get(&app, list).await.2.contains(label));
    assert!(!viewer.get(&app, list).await.2.contains(label));
    assert_eq!(
        viewer
            .submit(&app, list, &selection("mark_recovered"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(marked(&pool, "core_debater").await, [0_i64; 0]);

    for _ in 0..2 {
        let saved = admin.submit(&app, list, &selection("mark_recovered")).await;
        assert_eq!(saved.0, StatusCode::FOUND, "{}", saved.2);
        assert_eq!(marked(&pool, "core_debater").await, [first, second]);
    }
    let filtered = admin
        .get(&app, "/admin/core/debater/?recovered__exact=1")
        .await
        .2;
    let listed = |id: i64| filtered.contains(&format!("name=\"_selected_action\" value=\"{id}\""));
    assert_eq!([first, second, third].map(listed), [true, true, false]);
    let cleared = admin
        .submit(&app, list, &selection("clear_recovered"))
        .await;
    assert_eq!(cleared.0, StatusCode::FOUND);
    assert_eq!(marked(&pool, "core_debater").await, [0_i64; 0]);
    let history: Vec<(String, String)> =
        sqlx::query_as("SELECT object_id,change_message FROM django_admin_log ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let change = json!([{"changed":{"fields":["Recovered"]}}]).to_string();
    assert_eq!(
        history,
        [&ids[0], &ids[1], &ids[0], &ids[1]].map(|id| (id.clone(), change.clone()))
    );

    // The season note is cached, so labeling a tournament has to refresh it.
    let season = "/?season=2025";
    assert!(!page(&app, season).await.contains("Recovered from"));
    let event = event.to_string();
    let saved = admin
        .submit(
            &app,
            "/admin/core/tournament/",
            &[("action", "mark_recovered"), ("_selected_action", &event)],
        )
        .await;
    assert_eq!(saved.0, StatusCode::FOUND, "{}", saved.2);
    assert!(page(&app, season).await.contains("Recovered from"));
}
