use axum::{
    Router,
    http::{StatusCode, header},
};
use scraper::{Html, Selector};
use serde_json::Value;
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

#[path = "link_race/rankings.rs"]
mod rankings;

const LOBBY: &str = "/games/link-race/";

async fn state(app: &Router, user: &Browser, room: &str) -> Value {
    let (status, headers, body) = user.get(app, &format!("{room}?state=1")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let data: Value = serde_json::from_str(&body).unwrap();
    for key in ["goal", "course", "paths", "path", "other_path", "shortest"] {
        assert!(data.get(key).is_none());
    }
    data
}

async fn submit(app: &Router, user: &Browser, room: &str, fields: &[(&str, &str)]) -> String {
    let (status, headers, body) = user.submit(app, room, fields).await;
    assert_eq!(status, StatusCode::FOUND, "{body}");
    headers[header::LOCATION].to_str().unwrap().to_owned()
}

fn has_selector(body: &str, selector: &str) -> bool {
    Html::parse_document(body)
        .select(&Selector::parse(selector).unwrap())
        .next()
        .is_some()
}

async fn step(app: &Router, user: &Browser, room: &str, n: usize, key: &str) {
    let fields = [("round", "1"), ("clicks", &n.to_string()), ("go", key)];
    assert_eq!(submit(app, user, room, &fields).await, room);
}

async fn player(app: &Router, pool: &AnyPool, name: &str) -> Browser {
    support::create_user(pool, name).await;
    Browser::signin_as(app, name, false, LOBBY).await.0
}

// Both directions take three clicks: a speaker result, the host (or co-host),
// then a member of that school. Each endpoint has two distinct tournaments.
struct Pair {
    people: [i64; 2],
    schools: [i64; 2],
    events: [i64; 2],
}

impl Pair {
    async fn seed(pool: &AnyPool) -> Self {
        let schools = [
            school(pool, "Race East").await,
            school(pool, "Race West").await,
        ];
        let people = [
            profile(pool, "East Racer", schools[0], Some("2025")).await,
            profile(pool, "West Racer", schools[1], Some("2025")).await,
        ];
        let events = [
            tournament(pool, "Joint Open", schools[0]).await,
            tournament(pool, "Eastern Invitational", schools[0]).await,
        ];
        sqlx::query(
            "INSERT INTO core_tournament_co_hosts (tournament_id, school_id) VALUES ($1,$2)",
        )
        .bind(events[0])
        .bind(schools[1])
        .execute(pool)
        .await
        .unwrap();
        for index in 0..2 {
            let other = tournament(pool, &format!("Race Open {index}"), schools[index]).await;
            for event in [events[index], other] {
                sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
                    VALUES ($1,$2,$3,1,FALSE,TRUE,FALSE)")
                    .bind(people[index]).bind(event).bind(index as i64).execute(pool).await.unwrap();
            }
        }
        Self {
            people,
            schools,
            events,
        }
    }

    fn keys(&self, start: usize) -> [String; 3] {
        [
            format!("tournaments/{}", self.events[start]),
            format!("schools/{}", self.schools[1 - start]),
            format!("debaters/{}", self.people[1 - start]),
        ]
    }
}

pub(super) async fn practice_url(pool: &AnyPool) -> String {
    let [from, to] = Pair::seed(pool).await.people;
    format!("{LOBBY}?from={from}&to={to}")
}

#[tokio::test]
async fn solo_links_reject_shortcuts_and_stale_clicks_and_restore_the_finished_route() {
    let (_dir, pool) = support::empty_sqlite().await;
    exercise(&pool).await;
}

pub(super) async fn exercise(pool: &AnyPool) {
    let pair = Pair::seed(pool).await;
    let app = support::router(pool.clone());
    let a = player(&app, pool, "LinkHost").await;
    let b = player(&app, pool, "LinkObserver").await;
    let (from, to) = (pair.people[0].to_string(), pair.people[1].to_string());
    let shared = format!("{LOBBY}?from={from}&to={to}");
    let (_, headers, _) = support::send(&app, "GET", &shared, &[], "").await;
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap()
            .contains("%3Ffrom%3D")
    );
    let body = a.get(&app, &shared).await.2;
    assert!(
        body.contains("Shared race") && body.contains("East Racer") && body.contains("West Racer")
    );
    let fields = [
        ("action", "solo"),
        ("from", from.as_str()),
        ("to", to.as_str()),
    ];
    let mut invalid = a.clone();
    invalid.csrf.clear();
    assert_eq!(
        invalid.submit(&app, LOBBY, &fields).await.0,
        StatusCode::FORBIDDEN
    );
    let url = submit(&app, &a, LOBBY, &fields).await;
    assert_ne!(url, LOBBY);
    assert_eq!(b.get(&app, &url).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        b.get(&app, &format!("{url}?state=1")).await.0,
        StatusCode::NOT_FOUND
    );
    let before = a.get(&app, &url).await.2;
    assert!(before.contains("Novice speaker · 1st"), "{before}");
    assert!(!before.contains("Shortest route"));
    let [event, school, target] = pair.keys(0);
    step(&app, &a, &url, 0, &target).await;
    assert_eq!(state(&app, &a, &url).await["clicks"], 0);
    let (status, headers, view) = a
        .submit(
            &app,
            &url,
            &[
                ("round", "1"),
                ("clicks", "0"),
                ("go", &event),
                ("inline", "1"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert!(has_selector(&view, &format!(r#"[data-board="{event}"]"#)));
    step(&app, &a, &url, 0, &school).await;
    assert_eq!(state(&app, &a, &url).await["clicks"], 1);
    let body = a.get(&app, &url).await.2;
    assert!(body.contains("Hosted by") && body.contains("Race West") && body.contains("Race East"));
    step(&app, &a, &url, 1, &format!("debaters/{from}")).await;
    assert!(!a.get(&app, &url).await.2.contains("class=\"race-back\""));
    for (n, key) in [&event, &school, &target].into_iter().enumerate() {
        step(&app, &a, &url, n + 2, key).await;
    }
    let end = a.get(&app, &url).await.2;
    assert!(end.contains("You found West Racer"));
    assert!(end.contains("Your route · 5 clicks") && end.contains("Shortest route · 3 clicks"));
    let review = Html::parse_document(&end);
    let link = review
        .select(&Selector::parse("[data-challenge]").unwrap())
        .next()
        .unwrap();
    assert_eq!(
        link.attr("data-challenge").unwrap(),
        format!("http://127.0.0.1{shared}")
    );
    step(&app, &a, &url, 5, &school).await;
    assert_eq!(state(&app, &a, &url).await["clicks"], 5);
    assert!(a.get(&app, LOBBY).await.2.contains("Finished · 5 clicks"));
    assert!(!b.get(&app, LOBBY).await.2.contains("Finished · 5 clicks"));
    let unplayable = format!("{LOBBY}?from={from}&to={from}");
    assert!(
        a.get(&app, &unplayable)
            .await
            .2
            .contains("pair is unavailable")
    );
    rankings::daily(&app, pool, &pair, &a, &b).await;
}

// Move the server clock past just the countdown; never replace its chosen pair.
async fn end_countdown(pool: &AnyPool, url: &str) {
    set_elapsed(pool, url, 1000).await;
}

async fn set_elapsed(pool: &AnyPool, url: &str, millis: i64) {
    let code = url.strip_prefix(LOBBY).unwrap().trim_end_matches('/');
    let raw: String =
        sqlx::query_scalar("SELECT CAST(game AS TEXT) FROM core_linkrace WHERE code=$1")
            .bind(code)
            .fetch_one(pool)
            .await
            .unwrap();
    let mut game: Value = serde_json::from_str(&raw).unwrap();
    game["run"]["start_ms"] = (chrono::Utc::now().timestamp_millis() - millis).into();
    let sql = if pool.connect_options().database_url.scheme() == "sqlite" {
        "UPDATE core_linkrace SET game=$1 WHERE code=$2"
    } else {
        "UPDATE core_linkrace SET game=CAST($1 AS JSONB) WHERE code=$2"
    };
    sqlx::query(sql)
        .bind(game.to_string())
        .bind(code)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn private_duel_has_one_winner_and_requires_consent_to_rematch() {
    let (_dir, pool) = support::empty_sqlite().await;
    // Race the last two requests over independent database connections.
    let pool = sqlx::any::AnyPoolOptions::new()
        .min_connections(2)
        .max_connections(4)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let a = player(&app, &pool, "RaceHost").await;
    let b = player(&app, &pool, "RaceGuest").await;
    let c = player(&app, &pool, "RaceObserver").await;
    let pair = Pair::seed(&pool).await;
    let url = submit(&app, &a, LOBBY, &[("action", "invite")]).await;
    assert!(a.get(&app, &url).await.2.contains("Copy link"));
    assert!(b.get(&app, &url).await.2.contains("Join and get ready"));
    let poll = format!("{url}?state=1");
    assert_eq!(b.get(&app, &poll).await.0, StatusCode::NOT_FOUND);
    submit(&app, &b, &url, &[("action", "join")]).await;
    assert_eq!(
        c.submit(&app, &url, &[("action", "join")]).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(c.get(&app, &url).await.0, StatusCode::NOT_FOUND);
    let ready = [("round", "0"), ("action", "ready")];
    submit(&app, &b, &url, &[("round", "0"), ("action", "cancel")]).await;
    submit(&app, &a, &url, &ready).await;
    assert_eq!(state(&app, &b, &url).await["phase"], "waiting");
    submit(&app, &b, &url, &ready).await;
    let before = state(&app, &a, &url).await;
    assert_eq!(before["phase"], "countdown");
    assert_eq!(before["starts"], state(&app, &b, &url).await["starts"]);
    assert!(!a.get(&app, &url).await.2.contains("Racer"));
    // The recent 1v1 entry must also wait until the start.
    let lobby = Html::parse_document(&b.get(&app, LOBBY).await.2);
    let recent = lobby
        .select(&Selector::parse(".race-recent").unwrap())
        .next()
        .unwrap();
    assert!(!recent.inner_html().contains("Racer"));
    step(&app, &a, &url, 0, &format!("schools/{}", pair.schools[0])).await;
    assert_eq!(state(&app, &a, &url).await["clicks"], 0);
    end_countdown(&pool, &url).await;
    let board = a.get(&app, &url).await.2;
    let start = usize::from(board.contains("Find East Racer"));
    let [event, school, target] = pair.keys(start);
    assert_eq!(
        board.contains("Find East Racer"),
        b.get(&app, &url).await.2.contains("Find East Racer")
    );
    step(&app, &a, &url, 0, &event).await;
    let status = state(&app, &b, &url).await;
    assert_eq!(status["clicks"], 0);
    assert_eq!(status["other_clicks"], 1);
    assert!(!b.get(&app, &url).await.2.contains("RaceHost’s route"));
    step(&app, &b, &url, 0, &event).await;
    for p in [&a, &b] {
        step(&app, p, &url, 1, &school).await;
    }
    tokio::join!(
        step(&app, &a, &url, 2, &target),
        step(&app, &b, &url, 2, &target)
    );
    let one = state(&app, &a, &url).await;
    let two = state(&app, &b, &url).await;
    assert_eq!(one["phase"], "finished");
    assert_eq!(two["phase"], "finished");
    assert_eq!(
        one["clicks"].as_u64().unwrap() + two["clicks"].as_u64().unwrap(),
        5
    );
    let results = a.get(&app, &url).await.2;
    assert!(results.contains("RaceGuest’s route"));
    assert_ne!(
        results.contains("You won!"),
        b.get(&app, &url).await.2.contains("You won!")
    );
    let again = [("round", "1"), ("action", "ready")];
    submit(&app, &b, &url, &again).await;
    assert_eq!(state(&app, &a, &url).await["phase"], "finished");
    assert!(a.get(&app, &url).await.2.contains("Accept rematch"));
    submit(&app, &a, &url, &again).await;
    end_countdown(&pool, &url).await;
    step(&app, &a, &url, 0, &event).await;
    assert_eq!(state(&app, &a, &url).await["clicks"], 0);
    submit(
        &app,
        &b,
        &url,
        &[("round", "2"), ("clicks", "0"), ("action", "concede")],
    )
    .await;
    assert!(a.get(&app, &url).await.2.contains("RaceGuest conceded"));
    let scores = sqlx::query_as::<_, (String, String, i64)>(
        "SELECT category,mode,round_number FROM core_linkraceresult",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(scores, [("1v1".into(), "time".into(), 1)]);
}

#[tokio::test]
async fn private_records_are_excluded_from_moves_and_saved_routes() {
    let (_dir, pool) = support::empty_sqlite().await;
    let pair = Pair::seed(&pool).await;
    let [east, west] = pair.people;
    let [campus, _] = pair.schools;
    let temporary = profile(&pool, "Temporary Entry", campus, None).await;
    let synthetic = profile(&pool, "Synthetic Entry", campus, None).await;
    let recovered = profile(&pool, "Unconfirmed Entry", campus, None).await;
    sqlx::query("UPDATE core_debater SET temporary=(id=$1), synthetic=(id=$2), recovered=(id=$3)")
        .bind(temporary)
        .bind(synthetic)
        .bind(recovered)
        .execute(&pool)
        .await
        .unwrap();
    let alias = profile(&pool, "Earlier Name", campus, None).await;
    let partner = profile(&pool, "Active Partner", campus, None).await;
    let private = profile(&pool, "Private Partner", campus, None).await;
    let withheld = tournament(&pool, "Withheld Award", pair.schools[1]).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Active Partner')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(alias)
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,2,FALSE,TRUE,TRUE)")
        .bind(east).bind(withheld).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic)
        VALUES (1,'East AP','',FALSE),(2,'Private Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id)
        VALUES (1,$1),(1,$2),(2,$1),(2,$3)",
    )
    .bind(east)
    .bind(partner)
    .bind(private)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_teamresult (id,team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES (1,1,$1,1,1,FALSE,TRUE),(2,2,$2,1,1,FALSE,TRUE)")
        .bind(pair.events[0]).bind(withheld).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES (2,$1)",
    )
    .bind(private)
    .execute(&pool)
    .await
    .unwrap();

    support::create_staff(&pool).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, LOBBY).await;
    let racer = player(&app, &pool, "UndercoverPlayer").await;
    let url = submit(
        &app,
        &racer,
        LOBBY,
        &[
            ("action", "solo"),
            ("from", &east.to_string()),
            ("to", &west.to_string()),
        ],
    )
    .await;
    let page = racer.get(&app, &url).await.2;
    assert!(page.contains("Active Partner") && page.contains("East AP"));
    assert!(page.contains("Varsity team · 1st"));
    for hidden in ["Withheld Award", "Private Team", "Private Partner"] {
        assert!(!page.contains(hidden));
    }
    step(&app, &racer, &url, 0, "teams/2").await;
    step(&app, &racer, &url, 0, "teams/1").await;
    let team = racer.get(&app, &url).await.2;
    assert!(team.contains("Joint Open") && team.contains("Active Partner"));
    assert!(has_selector(
        &team,
        &format!(r#"button[value="debaters/{partner}"]"#)
    ));
    step(&app, &racer, &url, 1, &format!("debaters/{partner}")).await;
    step(&app, &racer, &url, 2, &format!("schools/{campus}")).await;
    let roster = racer.get(&app, &url).await.2;
    assert!(roster.contains("Earlier Name"));
    for excluded in ["Temporary Entry", "Synthetic Entry", "Unconfirmed Entry"] {
        assert!(!roster.contains(excluded));
    }

    // Exercise the real admin save and public-record cache invalidation. The
    // route keeps the click, but the name, alias, team and edges must vanish.
    submit(
        &app,
        &admin,
        &format!("/admin/core/debater/{alias}/change/"),
        &[
            ("first_name", "Earlier"),
            ("last_name", "Name"),
            ("status", "1"),
            ("alias_group", "1"),
            ("immaculate_hidden", "on"),
        ],
    )
    .await;
    let after = racer.get(&app, &url).await.2;
    assert!(after.contains("Unavailable record"));
    for hidden in ["Earlier Name", "Active Partner", "East AP"] {
        assert!(!after.contains(hidden));
    }
    step(&app, &racer, &url, 3, &format!("debaters/{partner}")).await;
    assert_eq!(state(&app, &racer, &url).await["clicks"], 3);
    assert!(
        racer
            .get(&app, &format!("{LOBBY}?from={east}&to={partner}"))
            .await
            .2
            .contains("pair is unavailable")
    );

    submit(
        &app,
        &racer,
        "/immaculate-grid/incognito/",
        &[("incognito", "on")],
    )
    .await;
    let invite = submit(&app, &racer, LOBBY, &[("action", "invite")]).await;
    let view = admin.get(&app, &invite).await.2;
    assert!(view.contains("Incognito invited you") && !view.contains("UndercoverPlayer"));
}

#[tokio::test]
async fn no_race_or_invitation_is_started_without_a_connected_pair() {
    let (_dir, pool) = support::empty_sqlite().await;
    let app = support::router(pool.clone());
    let racer = player(&app, &pool, "EarlyPlayer").await;
    let (status, _, page) = racer.get(&app, LOBBY).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("enough connected results"));
    for action in ["invite", "solo", "random"] {
        assert_eq!(
            submit(&app, &racer, LOBBY, &[("action", action)]).await,
            LOBBY
        );
    }
    assert!(!racer.get(&app, LOBBY).await.2.contains("Recent races"));
}
