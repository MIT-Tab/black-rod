use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use black_rod::{AppState, Live, app, migrations};
use http_body_util::BodyExt;
use scraper::{Html, Selector};
use serde_json::Value;
use sqlx::{AnyPool, Connection};
use tower::ServiceExt;
use tracing::{
    Event, Metadata, Subscriber,
    span::{Attributes, Id, Record},
};

#[allow(dead_code, unused_imports)]
mod support;

struct StatementCounter(Arc<AtomicUsize>);

impl Subscriber for StatementCounter {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "sqlx::query"
    }

    fn event(&self, event: &Event<'_>) {
        if self.enabled(event.metadata()) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        unreachable!("the statement counter accepts only events")
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

async fn seed_standings(pool: &AnyPool, index: usize) -> i64 {
    let name = format!("Query Fixture School {index}");
    let campus = support::school(pool, &name).await;
    let event =
        support::tournament(pool, &format!("Query Fixture Tournament {index}"), campus).await;
    let first =
        support::profile(pool, &format!("First Speaker{index}"), campus, Some("2026")).await;
    let second = support::profile(
        pool,
        &format!("Second Speaker{index}"),
        campus,
        Some("2026"),
    )
    .await;
    let team: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic)
        VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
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
    sqlx::query(
        "INSERT INTO core_toty (season,points,marker_one,marker_two,marker_three,marker_four,
            marker_five,marker_six,place,tied,tournament_one_id,team_id)
        VALUES ('2026',4,4,0,0,0,0,0,1,FALSE,$1,$2)",
    )
    .bind(event)
    .bind(team)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
         VALUES ($1,$2,1,1,TRUE,FALSE)",
    )
    .bind(event)
    .bind(team)
    .execute(pool)
    .await
    .unwrap();
    campus
}

async fn measure<T>(
    pool: &AnyPool,
    statements: &AtomicUsize,
    request: impl Future<Output = T>,
) -> (usize, T) {
    // Drain the single SQLite connection's worker before reading its completed query events.
    pool.acquire().await.unwrap().ping().await.unwrap();
    let first = statements.load(Ordering::Relaxed);
    let result = request.await;
    pool.acquire().await.unwrap().ping().await.unwrap();
    (statements.load(Ordering::Relaxed) - first, result)
}

async fn get(pool: &AnyPool, path: &str) -> String {
    let state = AppState::new(pool.clone(), 2026)
        .with_release_root(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
        .with_live(Live::new(None, Vec::new()).unwrap());
    let request = Request::get(path)
        .header("host", "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    let result = app(state).oneshot(request).await.unwrap();
    assert_eq!(result.status(), StatusCode::OK, "{path}");
    let bytes = result.into_body().collect().await.unwrap().to_bytes();
    std::str::from_utf8(&bytes).unwrap().to_owned()
}

async fn import_results_within_the_query_budget(statements: &AtomicUsize) {
    let (directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = support::school(&pool, "Bulk Import University").await;
    let manual = support::profile(&pool, "Standalone Qualifier", campus, Some("2026")).await;
    sqlx::query(
        "INSERT INTO core_qual (season,debater_id,qual_type,points,place,tied)
        VALUES ('2026',$1,4,-1,-1,FALSE)",
    )
    .bind(manual)
    .execute(&pool)
    .await
    .unwrap();
    let event = support::tournament(&pool, "Bulk Results Open", campus).await;
    sqlx::query("UPDATE core_tournament SET season='2026',date='2026-10-24',qual=TRUE WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();

    let mut fields = vec![("tournament".to_owned(), event.to_string())];
    for tab in [
        "varsity_teams",
        "novice_teams",
        "unplaced_teams",
        "varsity_speakers",
        "novice_speakers",
    ] {
        let total = if tab == "varsity_teams" { "32" } else { "0" };
        fields.push((format!("{tab}-TOTAL_FORMS"), total.to_owned()));
        fields.push((format!("{tab}-INITIAL_FORMS"), "0".to_owned()));
    }
    for index in 0..32 {
        let first = support::profile(
            &pool,
            &format!("Partner First{index}"),
            campus,
            Some("2026"),
        )
        .await;
        let second = support::profile(
            &pool,
            &format!("Partner Second{index}"),
            campus,
            Some("2026"),
        )
        .await;
        let prefix = format!("varsity_teams-{index}");
        fields.extend([
            (format!("{prefix}-debater_one"), first.to_string()),
            (format!("{prefix}-debater_two"), second.to_string()),
            (format!("{prefix}-ORDER"), (index + 1).to_string()),
            (format!("{prefix}-counts_for_points"), "on".to_owned()),
        ]);
    }
    let input: Vec<_> = fields
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let router = app(support::state(pool.clone()).with_release_root(directory.path()));
    let (admin, _) = support::Browser::signin(&router, false, "/").await;
    let (queries, (status, _, response)) = measure(
        &pool,
        statements,
        admin.submit(&router, "/core/tournaments/data_entry", &input),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FOUND,
        "{}",
        response.chars().take(500).collect::<String>()
    );
    assert!(
        (1..=1_200).contains(&queries),
        "32-team result entry used {queries} SQL statements"
    );
    let team_results: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM core_teamresult WHERE tournament_id=$1")
            .bind(event)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(team_results, 32);
    let qualification_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM core_qual WHERE season='2026'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(qualification_count, 3);
    let eligible = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_qual WHERE season='2026' AND debater_id=$1 AND qual_type=4",
    )
    .bind(manual)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(eligible, 1);
    let club_points: f64 =
        sqlx::query_scalar("SELECT points FROM core_coty WHERE season='2026' AND school_id=$1")
            .bind(campus)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(club_points, 92.0);
}

async fn bulk_qualification_rebuild_handles_a_hundred_members_and_corrected_results(
    statements: &AtomicUsize,
) {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = support::school(&pool, "Bulk Qualification University").await;
    let scored = support::tournament(&pool, "Qualification Correction Source", host).await;
    let trigger = support::tournament(&pool, "Qualification Rebuild Open", host).await;
    sqlx::query("UPDATE core_tournament SET season='2026',date='2026-10-24',num_teams=32,qual=TRUE WHERE id IN ($1,$2)")
        .bind(scored).bind(trigger).execute(&pool).await.unwrap();
    let manual = support::profile(&pool, "Standalone Member", host, Some("2026")).await;
    sqlx::query(
        "INSERT INTO core_qual (season,debater_id,qual_type,points,place,tied)
        VALUES ('2026',$1,4,-1,-1,FALSE)",
    )
    .bind(manual)
    .execute(&pool)
    .await
    .unwrap();
    let team: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ('Bulk Qualification Team','',FALSE)
         RETURNING CAST(id AS BIGINT)",
    ).fetch_one(&pool).await.unwrap();
    let result: i64 = sqlx::query_scalar(
        "INSERT INTO core_teamresult
        (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES ($1,$2,1,1,TRUE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(scored)
    .bind(team)
    .fetch_one(&pool)
    .await
    .unwrap();
    let add = async |range: std::ops::Range<usize>| {
        for index in range {
            let member =
                support::profile(&pool, &format!("Qual Member{index}"), host, Some("2026")).await;
            sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
                .bind(team)
                .bind(member)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    let app = support::router(pool.clone());
    let (admin, _) = support::Browser::signin(&app, false, "/").await;
    let value = trigger.to_string();
    let fields = [
        ("tournament", value.as_str()),
        ("varsity_teams-TOTAL_FORMS", "0"),
        ("varsity_teams-INITIAL_FORMS", "0"),
        ("varsity_speakers-TOTAL_FORMS", "0"),
        ("varsity_speakers-INITIAL_FORMS", "0"),
        ("novice_teams-TOTAL_FORMS", "0"),
        ("novice_teams-INITIAL_FORMS", "0"),
        ("novice_speakers-TOTAL_FORMS", "0"),
        ("novice_speakers-INITIAL_FORMS", "0"),
        ("unplaced_teams-TOTAL_FORMS", "0"),
        ("unplaced_teams-INITIAL_FORMS", "0"),
    ];
    let rebuild = async || {
        let (queries, (status, _, body)) = measure(
            &pool,
            statements,
            admin.submit(&app, "/core/tournaments/data_entry", &fields),
        )
        .await;
        assert_eq!(status, StatusCode::FOUND, "{body}");
        queries
    };
    let points = async || {
        sqlx::query_scalar::<_,f64>(
            "SELECT CAST(points AS DOUBLE PRECISION) FROM core_coty WHERE season='2026' AND school_id=$1")
            .bind(host).fetch_one(&pool).await.unwrap()
    };
    add(0..2).await;
    let small = rebuild().await;
    assert_eq!(points().await, 46.0);
    add(2..100).await;
    let large = rebuild().await;
    assert!(
        (1..=45).contains(&large),
        "bulk rebuild used {large} statements"
    );
    assert!(
        large <= small + 1,
        "rebuilding for 100 members took {large} statements after {small} for two"
    );
    let qualifiers: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM core_qual WHERE season='2026' AND qual_type=0")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(qualifiers, 100);
    let earned: Vec<f64> = sqlx::query_scalar(
        "SELECT CAST(points AS DOUBLE PRECISION) FROM core_qualpoints WHERE season='2026'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(earned, vec![14.0; 100]);
    assert_eq!(points().await, 2006.0);

    sqlx::query("DELETE FROM core_teamresult WHERE id=$1")
        .bind(result)
        .execute(&pool)
        .await
        .unwrap();
    rebuild().await;
    let remaining: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_qualpoints WHERE season='2026'),
                (SELECT COUNT(*) FROM core_qual WHERE season='2026' AND qual_type=0),
                (SELECT COUNT(*) FROM core_team WHERE id=$1)",
    )
    .bind(team)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, (0, 0, 1));
    let manual_qual: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM core_qual WHERE season='2026' AND debater_id=$1 AND qual_type=4",
    )
    .bind(manual)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(manual_qual, 1);
    assert_eq!(points().await, 6.0);
}

async fn recompute_awards_in_a_fixed_number_of_queries(statements: &AtomicUsize) {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = support::school(&pool, "Award Budget University").await;
    let add = async |range: std::ops::Range<i64>| {
        for index in range {
            let event =
                support::tournament(&pool, &format!("Award Budget Open {index}"), host).await;
            sqlx::query("UPDATE core_tournament SET season='2026',num_teams=128 WHERE id=$1")
                .bind(event)
                .execute(&pool)
                .await
                .unwrap();
            let person =
                support::profile(&pool, &format!("Budget Speaker{index}"), host, Some("2026"))
                    .await;
            let team: i64 = sqlx::query_scalar("INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)")
                .bind(format!("Budget Team {index}")).fetch_one(&pool).await.unwrap();
            for insert in [
                "INSERT INTO core_team_debaters (debater_id,team_id) VALUES ($1,$2)",
                "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points) VALUES ($1,$2,1,1,TRUE,FALSE)",
                "INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile) VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)",
            ] {
                let owner = if insert.contains("speakerresult") {
                    person
                } else {
                    team
                };
                let first = if insert.contains("team_debaters") {
                    person
                } else {
                    event
                };
                sqlx::query(insert)
                    .bind(first)
                    .bind(owner)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        }
    };
    let router = support::router(pool.clone());
    let (admin, _) = support::Browser::signin(&router, false, "/").await;
    let recompute = async |ranking: &str| {
        let fields = [("season", "2026"), ("ranking_type", ranking)];
        let request = admin.submit(&router, "/core/rankings-recompute/", &fields);
        let (queries, (_, _, body)) = measure(&pool, statements, request).await;
        assert!(body.contains("Successfully"), "{ranking}: {body}");
        queries
    };
    add(0..2).await;
    let small = [recompute("toty").await, recompute("soty").await];
    add(2..60).await;
    let large = [recompute("toty").await, recompute("soty").await];
    assert_eq!(
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM core_toty),(SELECT COUNT(*) FROM core_soty)"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        (60, 60)
    );
    assert!(
        large[0] <= small[0] + 1 && large[1] <= small[1] + 1,
        "60 owners took {large:?} statements after {small:?} for two"
    );
}

async fn rank_tied_awards_in_a_fixed_number_of_queries(statements: &AtomicUsize) {
    let (_directory, pool) = support::empty_sqlite().await;
    let state = AppState::new(pool.clone(), 2026);
    let add = async |name: &str, points: i64| {
        let school = support::school(&pool, name).await;
        sqlx::query(
            "INSERT INTO core_coty (season,school_id,points,place,tied)
            VALUES ('2026',$1,$2,-1,FALSE)",
        )
        .bind(school)
        .bind(points)
        .execute(&pool)
        .await
        .unwrap();
    };
    for (name, points) in [
        ("First Tie", 10),
        ("Second Tie", 10),
        ("Separate Place", 4),
        ("Zero Points", 0),
    ] {
        add(name, points).await;
    }
    let recalculate = async || {
        state
            .run_command("rerank_current_awards", &[])
            .await
            .unwrap()
    };
    let (small, _) = measure(&pool, statements, recalculate()).await;
    let placements =
        "SELECT CAST(place AS BIGINT),CAST(CASE WHEN tied THEN 1 ELSE 0 END AS BIGINT),COUNT(*)
         FROM core_coty WHERE season='2026' GROUP BY place,tied ORDER BY place";
    let ranks = sqlx::query_as::<_, (i64, i64, i64)>(placements)
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(ranks, [(1, 1, 2), (3, 0, 1)]);
    assert!(small > 0);

    for index in 3..=100 {
        add(&format!("Tie School {index}"), 10).await;
    }
    let (large, _) = measure(&pool, statements, recalculate()).await;
    let ranks = sqlx::query_as::<_, (i64, i64, i64)>(placements)
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(ranks, [(1, 1, 100), (101, 0, 1)]);
    assert_eq!(
        large, small,
        "ranking all ties should use the same number of statements"
    );
}

async fn doty_preview_is_read_only_and_keeps_the_same_query_count(statements: &AtomicUsize) {
    let (directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    support::create_user(&pool, "doty-query-spectator").await;
    let writer = support::router(pool.clone());
    let (admin, _) = support::Browser::signin(&writer, false, "/").await;
    let (spectator, _) =
        support::Browser::signin_as(&writer, "doty-query-spectator", false, "/").await;
    let database = format!(
        "sqlite://{}?mode=ro",
        directory.path().join("test.sqlite").display()
    );
    let reader = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect(&database)
        .await
        .unwrap();
    let preview = app(AppState::new(reader.clone(), 2024)
        .with_session_secret(support::SECRET.to_owned())
        .with_release_root(&support::root()));
    let (status, _, page) = admin.get(&preview, "/DOTY").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("No eligible DOTY results"));

    let campus = support::school(&pool, "DOTY Query School").await;
    let award_event = async |season: &str| {
        let event = support::tournament(&pool, &format!("Query Open {season}"), campus).await;
        sqlx::query("UPDATE core_tournament SET season=$1,num_teams=80 WHERE id=$2")
            .bind(season)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        event
    };
    let seed_speaker = async |index: usize, event: i64, season: &str| {
        let debater = support::profile(
            &pool,
            &format!("DOTY Speaker{index:02}"),
            campus,
            Some(season),
        )
        .await;
        sqlx::query(
            "INSERT INTO core_speakerresult
                (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
             VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)",
        )
        .bind(event).bind(debater).execute(&pool).await.unwrap();
        debater
    };
    let historic = award_event("2023").await;
    let future = award_event("2030").await;
    let first = seed_speaker(0, historic, "2023").await;
    seed_speaker(1, future, "2030").await;
    let options = Selector::parse("#doty-season option").unwrap();
    let seasons = |html: &str| {
        Html::parse_document(html)
            .select(&options)
            .map(|option| {
                (
                    option.attr("value").unwrap().to_owned(),
                    option.attr("selected").is_some(),
                )
            })
            .collect::<Vec<_>>()
    };
    let (status, _, page) = admin.get(&preview, "/DOTY").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        seasons(&page),
        [("2030".into(), true), ("2023".into(), false)]
    );
    award_event("2024").await;
    let (status, _, page) = admin.get(&preview, "/DOTY?season=invalid").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        seasons(&page),
        [
            ("2030".into(), false),
            ("2024".into(), true),
            ("2023".into(), false)
        ]
    );
    assert!(page.contains("No eligible DOTY results"));

    let path = "/DOTY?season=2023";
    let (small, (status, _, page)) = measure(&reader, statements, admin.get(&preview, path)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("DOTY Speaker00"));
    let (denied, (status, _, _)) =
        measure(&reader, statements, spectator.get(&preview, path)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        small >= denied + 4,
        "a denied request should skip the season lookup and three standings queries"
    );
    for index in 2..15 {
        let event = award_event("2023").await;
        seed_speaker(index, event, "2023").await;
    }
    let (large, (status, _, page)) = measure(&reader, statements, admin.get(&preview, path)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(small > 0, "expect SQLx to report the preview queries");
    assert_eq!(
        large, small,
        "DOTY query count should stay fixed at the larger field size"
    );
    let doc = Html::parse_document(&page);
    for (proposal, slots) in [("combined", 6), ("separate_9", 9), ("separate_12", 12)] {
        let rows = Selector::parse(&format!("#{proposal} tbody tr")).unwrap();
        assert_eq!(doc.select(&rows).count(), 14);
        let headings = Selector::parse(&format!("#{proposal} thead th")).unwrap();
        assert_eq!(doc.select(&headings).count(), slots + 4);
    }
    for label in [
        "Original: 6 combined markers",
        "Alternative: 9 separate markers",
        "Alternative: 12 separate markers",
        "2023-24",
        &format!("/core/debaters/{first}"),
        &format!("/core/tournaments/{historic}"),
    ] {
        assert!(page.contains(label), "{label}");
    }
    let (status, _, tools) = admin.get(&preview, "/core/admin-tools/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(tools.contains("href=\"/DOTY\""));
}

async fn denied_speaks_statistics_do_not_load_the_report(pool: &AnyPool, statements: &AtomicUsize) {
    support::create_user(pool, "stats-reader").await;
    let router = support::router(pool.clone());
    let (member, _) = support::Browser::signin_as(&router, "stats-reader", false, "/").await;
    let (authorization, control) =
        measure(pool, statements, member.get(&router, "/core/admin-tools/")).await;
    let (statistics, report) = measure(
        pool,
        statements,
        member.get(&router, "/core/admin/speaks-stats/"),
    )
    .await;
    assert_eq!(control.0, StatusCode::FORBIDDEN);
    assert_eq!(report.0, StatusCode::FORBIDDEN);
    assert!(
        authorization > 0,
        "expect SQLx to report the authorization queries"
    );
    assert_eq!(
        statistics, authorization,
        "a denied request should only check authorization"
    );
}

async fn elo_keeps_imported_ballot_provenance_reads_batched(statements: &AtomicUsize) {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = support::school(&pool, "ELO Query University").await;
    let event = support::tournament(&pool, "ELO Query Invitational", campus).await;
    let mut rosters = Vec::new();
    for label in ["Government", "Opposition"] {
        let name = format!("ELO {label}");
        let member = support::profile(&pool, &name, campus, Some("2025")).await;
        let roster = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_team (name,short_name,synthetic)
            VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)",
        )
        .bind(&name)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(roster)
            .bind(member)
            .execute(&pool)
            .await
            .unwrap();
        let alias = sqlx::query_scalar::<_,i64>("INSERT INTO core_debateralias
            (debater_id,source_name,normalized_name,created_at,updated_at)
            VALUES ($1,$2,LOWER($2),CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING CAST(id AS BIGINT)")
            .bind(member).bind(&name).fetch_one(&pool).await.unwrap();
        rosters.push((roster, alias));
    }
    let [(government, gov_alias), (opposition, opp_alias)] = rosters.as_slice() else {
        unreachable!("the fixture contains both sides");
    };
    let create = async |number| {
        let source = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_tournamentimport
            (tournament_id,import_type,original_file_name,source_hash,imported_at)
            VALUES ($1,'file_backup',$2,$2,CURRENT_TIMESTAMP) RETURNING CAST(id AS BIGINT)",
        )
        .bind(event)
        .bind(format!("elo-source-{number}.json"))
        .fetch_one(&pool)
        .await
        .unwrap();
        let round = sqlx::query_scalar::<_,i64>("INSERT INTO core_round
            (tournament_id,gov_id,opp_id,round_number,round_label,stage,victor,import_key,import_origin,metadata)
            VALUES ($1,$2,$3,$4,$5,'prelim',1,'','file_backup','{}') RETURNING CAST(id AS BIGINT)")
            .bind(event).bind(government).bind(opposition).bind(number).bind(format!("P{number}"))
            .fetch_one(&pool).await.unwrap();
        let metadata = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_importedroundmetadata
            (round_id,gov_1_alias_id,opp_1_alias_id,raw_result_code,raw_outcome_text)
            VALUES ($1,$2,$3,'G','Government') RETURNING CAST(id AS BIGINT)",
        )
        .bind(round)
        .bind(gov_alias)
        .bind(opp_alias)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id)
            VALUES ($1,$2)").bind(metadata).bind(source).execute(&pool).await.unwrap();
    };
    let small = support::router(pool.clone());
    let (admin, _) = support::Browser::signin(&small, false, "/").await;
    let form = [
        ("elo-season_start", "2025"),
        ("elo-season_end", "2025"),
        ("elo-active_season_start", "2025"),
        ("elo-active_season_end", "2025"),
        ("elo-min_rounds", "1"),
        ("elo-min_outrounds", "0"),
        ("elo-k_max", "40"),
        ("elo-k_min", "10"),
        ("elo-k_decay_scale", "75"),
        ("elo-initial_rating", "1500"),
        ("elo-higher_elo_win_share", "50"),
        ("elo-higher_elo_loss_share", "50"),
    ];
    let load = async |router: &axum::Router| {
        measure(&pool, statements, admin.submit(router, "/core/elo/", &form)).await
    };
    let check_page = |(status, _, html): (StatusCode, _, String), rounds: &str| {
        assert_eq!(status, StatusCode::OK);
        let page = Html::parse_document(&html);
        let selector = Selector::parse("#elo-rankings-table tbody tr").unwrap();
        let round_count = Selector::parse("td:nth-child(4)").unwrap();
        let entries: Vec<_> = page.select(&selector).collect();
        assert_eq!(entries.len(), 2);
        for row in entries {
            assert_eq!(
                row.select(&round_count)
                    .next()
                    .unwrap()
                    .attr("data-sort-value"),
                Some(rounds)
            );
        }
    };
    create(1_i64).await;
    let (few, response) = load(&small).await;
    check_page(response, "1");
    for number in 2..=12 {
        create(number).await;
    }
    let large = support::router(pool.clone());
    let (many, response) = load(&large).await;
    check_page(response, "12");
    assert!(few > 0);
    assert_eq!(
        many, few,
        "ELO imported ballots should use a bounded set of SQL reads"
    );
}

async fn round_history_pages_read_every_team_in_a_fixed_number_of_queries(
    statements: &AtomicUsize,
) {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let home = support::school(&pool, "Home University").await;
    let away = support::school(&pool, "Away University").await;
    let event = support::tournament(&pool, "Round History Open", home).await;
    let other = support::tournament(&pool, "Unrelated Open", home).await;
    let create_team = async |id: i64| {
        sqlx::query("INSERT INTO core_team (id,name,short_name,synthetic) VALUES ($1,$2,'',FALSE)")
            .bind(id)
            .bind(format!("Team {id}"))
            .execute(&pool)
            .await
            .unwrap();
        let first = support::profile(&pool, &format!("First Speaker{id}"), home, None).await;
        let second = support::profile(&pool, &format!("Second Speaker{id}"), away, None).await;
        // The higher debater id joins first, so roster order cannot come from insertion.
        for person in [second, first] {
            sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
                .bind(id)
                .bind(person)
                .execute(&pool)
                .await
                .unwrap();
        }
        [first, second]
    };
    let create_round = async |tournament: i64, number: i64, victor: i64, gov: i64, opp: i64| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,
            import_origin,metadata,round_label,stage) VALUES ($1,$2,$3,$4,$5,'','','{}','','prelim')
            RETURNING CAST(id AS BIGINT)",
        )
        .bind(number)
        .bind(victor)
        .bind(gov)
        .bind(opp)
        .bind(tournament)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let speakers = [create_team(1).await, create_team(2).await];
    let later = create_round(event, 2, 1, 2, 1).await;
    let opener = create_round(event, 1, 1, 1, 2).await;
    // A bad import can list one team on both sides. It is still one round.
    let repeated = create_round(event, 3, 2, 1, 1).await;
    create_round(other, 1, 1, 1, 2).await;
    let [first, second] = speakers[0];
    for (round, person, role, speaks, index) in [
        (opener, first, Some("pm"), 25.5, 0),
        (opener, first, Some("lo"), 20.0, 1),
        (opener, second, None, 26.0, 0),
        (opener, speakers[1][0], Some("lo"), 24.0, 0),
    ] {
        sqlx::query(
            "INSERT INTO core_roundstats (round_id,debater_id,debater_role,speaks,ranks,
            score_index,metadata,source_status,stage) VALUES ($1,$2,$3,$4,1,$5,'{}','','prelim')",
        )
        .bind(round)
        .bind(person)
        .bind(role)
        .bind(speaks)
        .bind(index)
        .execute(&pool)
        .await
        .unwrap();
    }
    let router = || {
        app(support::state(pool.clone())
            .with_tournament_tab_card_search(true)
            .with_debater_profile_features(false, true))
    };
    let paths = [
        format!("/api/tournaments/{event}/detail/"),
        format!("/core/tournaments/{event}"),
        format!("/core/debaters/{first}"),
    ];
    let load = async || {
        let router = router();
        let (viewer, _) = support::Browser::signin(&router, false, "/").await;
        let mut results = Vec::new();
        for path in &paths {
            let (count, (status, _, body)) =
                measure(&pool, statements, viewer.get(&router, path)).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            results.push((count, body));
        }
        results
    };
    let few = load().await;
    let detail: Value = serde_json::from_str(&few[0].1).unwrap();
    let entries = detail["team_tab_cards"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let roster = |entry: &Value| {
        entry["team"]["debaters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|person| person["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(roster(&entries[0]), speakers[0]);
    assert_eq!(roster(&entries[1]), speakers[1]);
    let summary = |entry: &Value| {
        entry["tab_card"]
            .as_array()
            .unwrap()
            .iter()
            .map(|round| {
                (
                    round["round_id"].as_i64().unwrap(),
                    round["opponent"]["id"].as_i64().unwrap(),
                    round["opponent_side"].as_str().unwrap().to_owned(),
                    round["result"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };
    let round =
        |id, opponent, side: &str, result: &str| (id, opponent, side.to_owned(), result.to_owned());
    assert_eq!(
        summary(&entries[0]),
        [
            round(opener, 2, "OPP", "W"),
            round(later, 2, "GOV", "L"),
            round(repeated, 1, "OPP", "W"),
        ]
    );
    assert_eq!(
        summary(&entries[1]),
        [round(opener, 1, "GOV", "L"), round(later, 1, "OPP", "W")]
    );
    let opening = &entries[0]["tab_card"][0];
    assert_eq!(opening["opponent"]["name"], "Team 2");
    assert_eq!(opening["opponent"]["hybrid"], true);
    assert_eq!(opening["stats"][0]["role"], "PM");
    assert_eq!(opening["stats"][0]["speaks"], 25.5);
    assert_eq!(opening["stats"][0]["debater"]["id"], first);
    assert_eq!(opening["stats"][1]["role"], "");
    assert!(few[1].1.contains("Team 2"));
    assert!(few[2].1.contains("Total partnered rounds: 4"));

    for id in 3..=12 {
        create_team(id).await;
        create_round(event, id + 1, 1, 1, id).await;
    }
    let many = load().await;
    assert!(many[2].1.contains("Total partnered rounds: 14"));
    for (path, (before, after)) in paths.iter().zip(few.iter().zip(&many)) {
        assert!(before.0 > 0);
        assert_eq!(after.0, before.0, "{path} should not query per team");
    }
}

#[tokio::test]
async fn standings_directories_and_result_entry_keep_database_queries_bounded() {
    // This integration test has its own process so unrelated SQLx events cannot affect the count.
    let statements = Arc::new(AtomicUsize::new(0));
    tracing::subscriber::set_global_default(StatementCounter(Arc::clone(&statements))).unwrap();
    sqlx::any::install_default_drivers();
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("query-test.sqlite").display()
    );
    let pool = migrations::connect_for_migration(&url).await.unwrap();
    migrations::migrate(&pool).await.unwrap();
    let campus = seed_standings(&pool, 0).await;
    let roster = format!("/api/debaters/{campus}/");
    let (small, board) = measure(&pool, &statements, get(&pool, "/live")).await;
    assert!(small > 0, "expect SQLx to report the standings queries");
    assert!(board.contains("Query Fixture School 0"));
    for (path, queries, count) in [("/api/schools/all/", 1, 1), (&roster, 2, 2)] {
        let (actual, body) = measure(&pool, &statements, get(&pool, path)).await;
        assert_eq!(actual, queries, "{path}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["count"],
            count
        );
    }
    for index in 1..8 {
        let rival = seed_standings(&pool, index).await;
        support::profile(
            &pool,
            &format!("Additional Member{index}"),
            campus,
            Some("2026"),
        )
        .await;
        assert_ne!(campus, rival);
    }
    let (large, board) = measure(&pool, &statements, get(&pool, "/live")).await;
    assert!(board.contains("Query Fixture School 7"));
    assert_eq!(large, small, "standings reads should stay batched");
    for (path, queries, count) in [("/api/schools/all/", 1, 8), (&roster, 2, 9)] {
        let (actual, body) = measure(&pool, &statements, get(&pool, path)).await;
        assert_eq!(actual, queries, "{path}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["count"],
            count
        );
    }
    import_results_within_the_query_budget(&statements).await;
    bulk_qualification_rebuild_handles_a_hundred_members_and_corrected_results(&statements).await;
    recompute_awards_in_a_fixed_number_of_queries(&statements).await;
    rank_tied_awards_in_a_fixed_number_of_queries(&statements).await;
    doty_preview_is_read_only_and_keeps_the_same_query_count(&statements).await;
    denied_speaks_statistics_do_not_load_the_report(&pool, &statements).await;
    elo_keeps_imported_ballot_provenance_reads_batched(&statements).await;
    round_history_pages_read_every_team_in_a_fixed_number_of_queries(&statements).await;
}
