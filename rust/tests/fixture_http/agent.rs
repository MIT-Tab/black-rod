#[path = "agent/record_workflows.rs"]
mod record_workflows;

use std::{fs, process::Command, time::Duration};

use axum::{
    Router,
    http::{StatusCode, header},
};
use ring::digest::{SHA256, digest};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;
use uuid::Uuid;

use crate::{
    qualification::{club_points, event, manual_sources, qualifications, rebuild, save},
    support::{self, Browser, profile, school, tournament},
};

const TOKEN: &str = "br_agent_disposable_fixture";

async fn request(
    router: &Router,
    path: &str,
    payload: Option<&Value>,
    expected: StatusCode,
) -> Value {
    let (status, _, body) = support::send(
        router,
        if payload.is_some() { "POST" } else { "GET" },
        &format!("/api/agent/v1/{path}"),
        &[
            ("accept", "application/json"),
            ("content-type", "application/json"),
            ("authorization", &format!("Bearer {TOKEN}")),
        ],
        &payload.map_or_else(String::new, Value::to_string),
    )
    .await;
    assert_eq!(status, expected, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

fn batch(operations: Vec<Value>) -> Value {
    json!({
        "request_id": Uuid::new_v4(),
        "reason": "Disposable correction fixture",
        "operations": operations,
    })
}

async fn create_write_credential(pool: &AnyPool) {
    let staff = support::create_staff(pool).await;
    let hash = hex::encode(digest(&SHA256, TOKEN.as_bytes()));
    sqlx::query(
        "INSERT INTO core_agentcredential (name, token_hash, created_by_id, expires_at, can_write, created_at)
         VALUES ('Fixture writer', $1, $2, '2099-01-01 00:00:00', TRUE, CURRENT_TIMESTAMP)",
    )
    .bind(hash)
    .bind(staff)
    .execute(pool)
    .await
    .unwrap();
}

pub(super) async fn exercise(pool: AnyPool) {
    create_write_credential(&pool).await;
    let school: i64 =
        sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_school ORDER BY id LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    let router = support::router(pool.clone());
    let path = format!("records/schools/{school}/");
    let read = || request(&router, &path, None, StatusCode::OK);
    let original = read().await;
    let revise = |revision: &Value| {
        json!({
            "op": "update",
            "resource": "schools",
            "id": school,
            "revision": revision,
            "data": {"short_name": "Fixture short name"},
        })
    };
    let operation = revise(&original["revision"]);
    let mut payload = batch(vec![operation.clone()]);
    payload["dry_run"] = json!(true);
    let preview = request(&router, "batches/", Some(&payload), StatusCode::OK).await;
    assert_eq!(read().await, original);

    let invalid = batch(vec![operation.clone(), json!({"op":"unknown"})]);
    request(&router, "batches/", Some(&invalid), StatusCode::BAD_REQUEST).await;
    assert_eq!(read().await, original);

    payload["dry_run"] = json!(false);
    payload["expected_change_hash"] = json!("wrong");
    request(&router, "batches/", Some(&payload), StatusCode::CONFLICT).await;
    assert_eq!(read().await, original);

    payload["expected_change_hash"] = preview["change_hash"].clone();
    let left = request(&router, "batches/", Some(&payload), StatusCode::OK);
    let right = request(&router, "batches/", Some(&payload), StatusCode::OK);
    let (committed, repeated) = tokio::join!(left, right);
    assert_eq!(committed, repeated);
    assert_eq!(read().await["short_name"], "Fixture short name");

    let stale = batch(vec![operation]);
    request(&router, "batches/", Some(&stale), StatusCode::CONFLICT).await;

    let undo = format!("batches/{}/undo/", committed["id"]);
    let payload = json!({"request_id": Uuid::new_v4(), "reason": "Restore the original value"});
    request(&router, &undo, Some(&payload), StatusCode::OK).await;
    assert_eq!(read().await, original);
    exercise_merge(&pool, &router, school).await;
    correct_hostless_tournament(&pool, &router, school).await;
    if matches!(
        pool.connect_options().database_url.scheme(),
        "postgres" | "postgresql"
    ) {
        correction_waits_for_postgres_writer(&pool, &router, school).await;
        correction_rechecks_revoked_credentials(&pool, &router, school).await;
    }
}

async fn correct_hostless_tournament(pool: &AnyPool, router: &Router, host: i64) {
    let name = "Hostless Correction Fixture";
    let id = tournament(pool, name, host).await;
    sqlx::query("UPDATE core_tournament SET host_id=NULL WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    let path = format!("records/tournaments/{id}/");
    let original = request(router, &path, None, StatusCode::OK).await;
    assert!(original["host_id"].is_null());
    assert_eq!(original["num_rounds"], 5);
    let matching = request(
        router,
        "records/tournaments/?name=Hostless+Correction+Fixture&host_id=null&date=2025-10-12",
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        matching["results"].as_array().unwrap().as_slice(),
        std::slice::from_ref(&original)
    );
    request(
        router,
        "records/tournaments/?date=not-a-date",
        None,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let change = batch(vec![json!({"op":"update","resource":"tournaments","id":id,
        "revision":original["revision"],"data":{"date":"2025-10-02","num_rounds":3}})]);
    let applied = request(router, "batches/", Some(&change), StatusCode::OK).await;
    let after = request(router, &path, None, StatusCode::OK).await;
    assert_eq!(after["date"], "2025-10-02");
    assert_eq!(after["num_rounds"], 3);
    assert!(after["host_id"].is_null());
    assert_ne!(after["revision"], original["revision"]);
    let undo = format!("batches/{}/undo/", applied["id"]);
    let payload =
        json!({"request_id":Uuid::new_v4(),"reason":"Restore the tournament date and rounds"});
    request(router, &undo, Some(&payload), StatusCode::OK).await;
    assert_eq!(request(router, &path, None, StatusCode::OK).await, original);
}

async fn wait_for_postgres_correction_lock(
    observer: &mut sqlx::AnyConnection,
    table: &str,
) -> bool {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let waiting = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE relation=CAST(CAST($1 AS TEXT) AS REGCLASS)
                    AND mode='ShareRowExclusiveLock' AND NOT granted)",
            )
            .bind(table)
            .fetch_one(&mut *observer)
            .await
            .unwrap();
            if waiting {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok()
}

async fn correction_waits_for_postgres_writer(pool: &AnyPool, router: &Router, school: i64) {
    let path = format!("records/schools/{school}/");
    let before = request(router, &path, None, StatusCode::OK).await;
    let options = pool.connect_options();
    let url = options.database_url.as_str();
    let writer = black_rod::migrations::connect_for_migration(url)
        .await
        .unwrap();
    let observer = black_rod::migrations::connect_for_migration(url)
        .await
        .unwrap();
    let mut observer = observer.acquire().await.unwrap();
    let mut ordinary = writer.begin().await.unwrap();
    sqlx::query("UPDATE core_school SET short_name='Ordinary writer' WHERE id=$1")
        .bind(school)
        .execute(&mut *ordinary)
        .await
        .unwrap();

    let change = batch(vec![json!({"op":"update","resource":"schools","id":school,
        "revision":before["revision"],"data":{"short_name":"Correction writer"}})]);
    let app = router.clone();
    let correction = tokio::spawn(async move {
        request(&app, "batches/", Some(&change), StatusCode::CONFLICT).await
    });
    let blocked = wait_for_postgres_correction_lock(&mut observer, "core_school").await;
    ordinary.commit().await.unwrap();
    correction.await.unwrap();
    assert!(blocked, "correction should await the ordinary writer");
    assert_eq!(
        request(router, &path, None, StatusCode::OK).await["short_name"],
        "Ordinary writer"
    );
}

async fn correction_rechecks_revoked_credentials(pool: &AnyPool, router: &Router, school: i64) {
    let path = format!("records/schools/{school}/");
    let before = request(router, &path, None, StatusCode::OK).await;
    let options = pool.connect_options();
    let writer = black_rod::migrations::connect_for_migration(options.database_url.as_str())
        .await
        .unwrap();
    let mut revoke = writer.begin().await.unwrap();
    // The table lock permits the HTTP authentication update but delays the correction transaction.
    sqlx::query("LOCK TABLE core_agentcredential IN ROW EXCLUSIVE MODE")
        .execute(&mut *revoke)
        .await
        .unwrap();

    let change = batch(vec![json!({"op":"update","resource":"schools","id":school,
        "revision":before["revision"],"data":{"short_name":"Revoked credential update"}})]);
    let app = router.clone();
    let correction = tokio::spawn(async move {
        request(&app, "batches/", Some(&change), StatusCode::FORBIDDEN).await
    });
    let observer = black_rod::migrations::connect_for_migration(options.database_url.as_str())
        .await
        .unwrap();
    let mut observer = observer.acquire().await.unwrap();
    let blocked = wait_for_postgres_correction_lock(&mut observer, "core_agentcredential").await;
    let hash = hex::encode(digest(&SHA256, TOKEN.as_bytes()));
    sqlx::query("UPDATE core_agentcredential SET revoked_at=CURRENT_TIMESTAMP WHERE token_hash=$1")
        .bind(hash)
        .execute(&mut *revoke)
        .await
        .unwrap();
    revoke.commit().await.unwrap();
    let denied = correction.await.unwrap();
    assert!(
        blocked,
        "correction should await the credential transaction"
    );
    assert_eq!(
        denied["detail"],
        "Credential is no longer authorized to write."
    );
    let short_name =
        sqlx::query_scalar::<_, String>("SELECT short_name FROM core_school WHERE id=$1")
            .bind(school)
            .fetch_one(&mut *observer)
            .await
            .unwrap();
    assert_eq!(short_name, before["short_name"].as_str().unwrap());
}

async fn exercise_merge(pool: &AnyPool, router: &Router, school: i64) {
    let person = |name: &'static str, synthetic| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_debater (first_name,last_name,school_id,status,first_season,latest_season,
             dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
             VALUES ($1,'Native fixture',$2,1,'2024','2025',FALSE,FALSE,'[]',FALSE,'',$3)
             RETURNING CAST(id AS BIGINT)",
        ).bind(name).bind(school).bind(synthetic).fetch_one(pool)
    };
    let source = person("Synthetic", true).await.unwrap();
    let target = person("Canonical", false).await.unwrap();
    let team = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_team (name,short_name,synthetic)
         VALUES ('Native merge fixture','',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
        .bind(team)
        .bind(source)
        .execute(pool)
        .await
        .unwrap();
    let membership = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(debater_id AS BIGINT) FROM core_team_debaters WHERE team_id=$1",
        )
        .bind(team)
        .fetch_one(pool)
    };
    let source_path = format!("records/debaters/{source}/");
    let target_path = format!("records/debaters/{target}/");
    let source_record = request(router, &source_path, None, StatusCode::OK).await;
    let target_record = request(router, &target_path, None, StatusCode::OK).await;
    let data = batch(vec![json!({
        "op":"merge_synthetic", "entity_type":"debater", "source_id":source, "target_id":target,
        "source_revision":source_record["revision"], "target_revision":target_record["revision"],
    })]);
    let mut dry_run = data.clone();
    dry_run["dry_run"] = json!(true);
    let preview = request(router, "batches/", Some(&dry_run), StatusCode::OK).await;
    assert_eq!(preview["results"][0]["target_id"], target);
    assert_eq!(membership().await.unwrap(), source);

    let merged = request(router, "batches/", Some(&data), StatusCode::OK).await;
    assert_eq!(merged["results"][0]["target_id"], target);
    request(router, &source_path, None, StatusCode::NOT_FOUND).await;
    assert_eq!(membership().await.unwrap(), target);

    let undo = format!("batches/{}/undo/", merged["id"]);
    let payload = json!({"request_id":Uuid::new_v4(),"reason":"Restore the original debater"});
    request(router, &undo, Some(&payload), StatusCode::OK).await;
    assert_eq!(membership().await.unwrap(), source);
    assert_eq!(
        request(router, &source_path, None, StatusCode::OK).await,
        source_record
    );
    assert_eq!(
        request(router, &target_path, None, StatusCode::OK).await,
        target_record
    );
}

#[tokio::test]
async fn sqlite_agent_batches_preview_apply_repeat_and_undo_atomically() {
    let (_directory, pool) = support::sqlite_fixture().await;
    exercise(pool).await;
}

#[tokio::test]
async fn browser_issued_agent_credentials_are_shown_once_read_only_and_revocable() {
    let (_directory, pool) = support::empty_sqlite().await;
    let actor = support::create_staff(&pool).await;
    let ordinary_user = support::create_user(&pool, "ordinary-operator").await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (ordinary, _) = Browser::signin_as(&app, "ordinary-operator", false, "/").await;
    let console = "/admin/core/agentcredential/";
    let add = format!("{console}add/");
    assert_eq!(ordinary.get(&app, &add).await.0, StatusCode::FOUND);
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(ordinary_user)
        .execute(&pool)
        .await
        .unwrap();
    for path in [console, &add, "/admin/core/agentchangeset/"] {
        assert_eq!(
            ordinary.get(&app, path).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let readable = "/api/agent/v1/";
    let anonymous = support::send(&app, "GET", readable, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.1[header::WWW_AUTHENTICATE], "Bearer");
    assert_eq!(admin.get(&app, readable).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        support::send(
            &app,
            "GET",
            readable,
            &[("authorization", "Bearer br_agent_fixture_incorrect")],
            ""
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    let invalid = admin
        .submit(
            &app,
            &add,
            &[
                ("name", "Expired fixture"),
                ("expires_at_0", "2000-01-01"),
                ("expires_at_1", "12:00:00"),
                ("_save", "Save"),
            ],
        )
        .await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(invalid.2.contains("Expiration must be in the future."));
    let issued = admin
        .submit(
            &app,
            &add,
            &[
                ("name", "Browser Reader"),
                ("expires_at_0", "2099-01-01"),
                ("expires_at_1", "12:00:00"),
                ("_save", "Save"),
            ],
        )
        .await;
    assert_eq!(issued.0, StatusCode::OK);
    let caching = issued.1[header::CACHE_CONTROL].to_str().unwrap();
    assert!(caching.contains("no-store") && caching.contains("private"));
    let token = {
        let document = Html::parse_document(&issued.2);
        document
            .select(&Selector::parse("code").unwrap())
            .map(|element| element.text().collect::<String>())
            .find(|value| value.starts_with("br_agent_"))
            .unwrap()
    };
    let (id, hash) = sqlx::query_as::<_, (i64, String)>("SELECT CAST(id AS BIGINT),token_hash FROM core_agentcredential WHERE name='Browser Reader' AND NOT can_write AND created_by_id=$1")
        .bind(actor).fetch_one(&pool).await.unwrap();
    assert_eq!(hash, hex::encode(digest(&SHA256, token.as_bytes())));
    let detail = admin.get(&app, &format!("{console}{id}/change/")).await;
    assert_eq!(detail.0, StatusCode::OK);
    assert!(!detail.2.contains(&token));
    assert_eq!(
        ordinary
            .get(&app, &format!("{console}{id}/change/"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let authorization = format!("Bearer {token}");
    let headers = [
        ("authorization", authorization.as_str()),
        ("accept", "application/json"),
        ("content-type", "application/json"),
    ];
    let response = support::send(&app, "GET", readable, &headers, "").await;
    assert_eq!(response.0, StatusCode::OK);
    assert_eq!(response.1[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(
        serde_json::from_str::<Value>(&response.2).unwrap()["can_write"],
        false
    );
    for path in ["/api/agent/v1/batches/", "/api/agent/v1/batches/1/undo/"] {
        assert_eq!(
            support::send(&app, "POST", path, &headers, "{}").await.0,
            StatusCode::FORBIDDEN
        );
    }
    for (expires, expected) in [
        ("2000-01-01 00:00:00", StatusCode::UNAUTHORIZED),
        ("2099-01-01 00:00:00", StatusCode::OK),
    ] {
        sqlx::query("UPDATE core_agentcredential SET expires_at=$1 WHERE id=$2")
            .bind(expires)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            support::send(&app, "GET", readable, &headers, "").await.0,
            expected
        );
    }
    let journal = admin.get(&app, "/admin/core/agentchangeset/").await;
    assert_eq!(journal.0, StatusCode::OK);
    assert!(!journal.2.contains("Add agent change set"));
    assert_eq!(
        admin.get(&app, "/admin/core/agentchangeset/add/").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        admin.get(&app, &format!("{console}{id}/delete/")).await.0,
        StatusCode::FORBIDDEN
    );
    sqlx::query("UPDATE core_user SET is_superuser=FALSE WHERE id=$1")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        support::send(&app, "GET", readable, &headers, "").await.0,
        StatusCode::UNAUTHORIZED
    );
    sqlx::query("UPDATE core_user SET is_superuser=TRUE WHERE id=$1")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
    let revoked = admin
        .submit(
            &app,
            console,
            &[
                ("action", "revoke_credentials"),
                ("_selected_action", &id.to_string()),
                ("index", "0"),
            ],
        )
        .await;
    assert_eq!(revoked.0, StatusCode::FOUND);
    assert_eq!(
        support::send(&app, "GET", readable, &headers, "").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM core_agentcredential WHERE id=$1 AND revoked_at IS NOT NULL"
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
}

#[tokio::test]
async fn agent_credential_cli_requires_an_active_superuser_and_can_revoke_a_reader() {
    let (sandbox, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let ordinary = support::create_user(&pool, "fixture-staff").await;
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(ordinary)
        .execute(&pool)
        .await
        .unwrap();
    let config = sandbox.path().join("empty.env");
    fs::write(&config, "").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_black-rod"))
            .env("ENV", "test")
            .env("DOT_ENV_FILE", &config)
            .env(
                "BLACK_ROD_DATABASE_URL",
                pool.connect_options().database_url.as_str(),
            )
            .env("LIVE_MITTAB_DIRECTORY_URL", "")
            .env("LIVE_MITTAB_SOURCES", "")
            .args(["agent_credential"])
            .args(args)
            .output()
            .unwrap()
    };
    for username in ["missing-fixture", "fixture-staff"] {
        let denied = run(&["--admin", username, "--name", "Unavailable"]);
        assert!(!denied.status.success());
        assert!(
            String::from_utf8_lossy(&denied.stderr).contains("An active superuser is required.")
        );
    }
    let invalid = run(&["--admin", "tab", "--name", "Expired", "--days", "0"]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("between 1 and 90"));

    let issued = run(&["--admin", "tab", "--name", "CLI Reader"]);
    assert!(
        issued.status.success(),
        "{}",
        String::from_utf8_lossy(&issued.stderr)
    );
    let stdout = String::from_utf8(issued.stdout).unwrap();
    let token = stdout
        .lines()
        .find(|line| line.starts_with("br_agent_"))
        .unwrap();
    let (id, hash, write) = sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT CAST(id AS BIGINT),token_hash,CAST(can_write AS BIGINT)
         FROM core_agentcredential WHERE name='CLI Reader'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(hash, hex::encode(digest(&SHA256, token.as_bytes())));
    assert_eq!(write, 0);
    let app = support::router(pool.clone());
    let authorization = format!("Bearer {token}");
    let headers = [("authorization", authorization.as_str())];
    let path = "/api/agent/v1/";
    assert_eq!(
        support::send(&app, "GET", path, &headers, "").await.0,
        StatusCode::OK
    );
    let revoked = run(&["--admin", "tab", "--revoke", &id.to_string()]);
    assert!(
        revoked.status.success(),
        "{}",
        String::from_utf8_lossy(&revoked.stderr)
    );
    assert_eq!(
        support::send(&app, "GET", path, &headers, "").await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn canonical_merge_keeps_each_individual_qualification_and_one_club_bonus() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let campus = school(&pool, "Autoqual Merge University").await;
    let first = profile(&pool, "Retained Recipient", campus, Some("2026")).await;
    let second = profile(&pool, "Merged Recipient", campus, Some("2026")).await;
    let bp = event(&pool, campus, "USUDC", 16, 2026, 9).await;
    let later = event(&pool, campus, "Gender Minority Invitational", 10, 2026, 10).await;
    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    save(&router, &browser, bp, &[first], None).await;
    save(&router, &browser, later, &[second], None).await;
    assert_eq!(qualifications(&pool, first, "2026").await, [(16, Some(bp))]);
    assert_eq!(
        qualifications(&pool, second, "2026").await,
        [(10, Some(later))]
    );
    assert_eq!(club_points(&pool, campus, "2026").await, 6.0);

    let source = format!("records/debaters/{second}/");
    let target = format!("records/debaters/{first}/");
    let before_source = request(&router, &source, None, StatusCode::OK).await;
    let before_target = request(&router, &target, None, StatusCode::OK).await;
    let change = batch(vec![json!({
        "op":"merge_debaters", "source_id":second, "target_id":first,
        "source_revision":before_source["revision"],"target_revision":before_target["revision"]
    })]);
    request(&router, "batches/", Some(&change), StatusCode::OK).await;
    for award in ["coty", "soty"] {
        rebuild(&router, &browser, "2026", award).await;
    }
    request(&router, &target, None, StatusCode::OK).await;
    request(&router, &source, None, StatusCode::NOT_FOUND).await;
    assert_eq!(manual_sources(&pool, first).await, [bp, later]);
    assert_eq!(
        qualifications(&pool, first, "2026").await,
        [(10, Some(later)), (16, Some(bp))]
    );
    assert_eq!(club_points(&pool, campus, "2026").await, 6.0);
}

#[tokio::test]
async fn canonical_merge_preserves_qualification_details_and_uses_historical_thresholds() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let campus = school(&pool, "Qualification Merge Campus").await;
    let retained = profile(&pool, "Retained Debater", campus, Some("2025")).await;
    let removed = profile(&pool, "Merged Debater", campus, Some("2026")).await;
    let historical = tournament(&pool, "Historical Qualifier", campus).await;
    let other = tournament(&pool, "Other Qualifier", campus).await;
    let prior_affiliation = profile(&pool, "Prior Affiliation", campus, Some("2021")).await;
    sqlx::query("UPDATE core_debater SET first_season='2022',elo_manual_opt='opt_out' WHERE id=$1")
        .bind(removed)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_reaff (season,reaff_date,new_debater_id,old_debater_id)
                 VALUES ('2023','2023-02-01',$1,$2)",
    )
    .bind(removed)
    .bind(prior_affiliation)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_video (round,\"case\",description,link,password,permissions,
                                         lo_id,mg_id,mo_id,pm_id,tournament_id)
                 VALUES (1,'','','https://example.invalid/merge-video','',0,$1,$1,$1,$2,$3)",
    )
    .bind(prior_affiliation)
    .bind(removed)
    .bind(historical)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_qualpoints (season,debater_id,points)
         VALUES ('2023',$1,4),('2023',$2,6),('2025',$1,6),('2025',$2,7)",
    )
    .bind(retained)
    .bind(removed)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_qual (season,debater_id,qual_type,tournament_id,points,place,tied)
         VALUES ('2023',$1,0,NULL,-1,-1,FALSE),('2023',$2,0,$3,10,2,TRUE),
                ('2022',$1,0,$3,9,3,FALSE),('2022',$2,0,$4,7,5,FALSE),
                ('2025',$1,4,NULL,-1,-1,FALSE),('2025',$2,4,$3,-1,-1,FALSE)",
    )
    .bind(retained)
    .bind(removed)
    .bind(historical)
    .bind(other)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool.clone());
    let retained_record = request(
        &app,
        &format!("records/debaters/{retained}/"),
        None,
        StatusCode::OK,
    )
    .await;
    let removed_record = request(
        &app,
        &format!("records/debaters/{removed}/"),
        None,
        StatusCode::OK,
    )
    .await;
    let same = batch(vec![json!({
        "op":"merge_debaters", "source_id":retained, "target_id":retained,
        "source_revision":retained_record["revision"], "target_revision":retained_record["revision"]
    })]);
    request(&app, "batches/", Some(&same), StatusCode::BAD_REQUEST).await;
    let change = batch(vec![json!({
        "op":"merge_debaters", "source_id":removed, "target_id":retained,
        "source_revision":removed_record["revision"], "target_revision":retained_record["revision"]
    })]);
    request(&app, "batches/", Some(&change), StatusCode::OK).await;
    request(
        &app,
        &format!("records/debaters/{removed}/"),
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    let profile: (String, String, String) = sqlx::query_as(
        "SELECT first_season,latest_season,elo_manual_opt FROM core_debater WHERE id=$1",
    )
    .bind(retained)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(profile, ("2022".into(), "2026".into(), "opt_out".into()));
    let related: (i64, i64) = sqlx::query_as(
        "SELECT CAST(v.pm_id AS BIGINT),CAST(r.new_debater_id AS BIGINT)
         FROM core_video v CROSS JOIN core_reaff r WHERE v.tournament_id=$1 AND r.old_debater_id=$2",
    )
    .bind(historical).bind(prior_affiliation).fetch_one(&pool).await.unwrap();
    assert_eq!(related, (retained, retained));
    let points: Vec<(String, f64)> = sqlx::query_as(
        "SELECT season,CAST(points AS DOUBLE PRECISION) FROM core_qualpoints
         WHERE debater_id=$1 ORDER BY season",
    )
    .bind(retained)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(points, [("2023".into(), 10.0), ("2025".into(), 13.0)]);
    let qualifications = sqlx::query_as::<_, (String, i64, Option<i64>, f64, i64, i64)>(
        "SELECT season,CAST(qual_type AS BIGINT),CAST(tournament_id AS BIGINT),
                CAST(points AS DOUBLE PRECISION),CAST(place AS BIGINT),CAST(tied AS BIGINT)
         FROM core_qual WHERE debater_id=$1 ORDER BY season,qual_type",
    )
    .bind(retained)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        qualifications,
        [
            ("2022".into(), 0, Some(historical), 9.0, 3, 0),
            ("2023".into(), 0, Some(historical), 10.0, 2, 1),
            ("2025".into(), 0, None, -1.0, -1, 0),
            ("2025".into(), 4, Some(historical), -1.0, -1, 0),
        ]
    );
}

#[tokio::test]
async fn canonical_merge_rebuilds_rankings_and_undo_restores_the_prior_awards() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let campus = school(&pool, "Canonical Merge Campus").await;
    let first = profile(&pool, "Primary Entrant", campus, Some("2025")).await;
    let second = profile(&pool, "Secondary Entrant", campus, Some("2026")).await;
    let partner_a = profile(&pool, "Partner North", campus, Some("2026")).await;
    let partner_b = profile(&pool, "Partner South", campus, Some("2026")).await;
    for (index, (person, partner, historic)) in [(first, partner_a, 5_i64), (second, partner_b, 7)]
        .into_iter()
        .enumerate()
    {
        let event = tournament(&pool, &format!("Merge Test Event {index}"), campus).await;
        sqlx::query("UPDATE core_tournament SET season='2026',num_teams=10,qual=TRUE WHERE id=$1")
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        let team = sqlx::query_scalar::<_, i64>("INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)")
            .bind(format!("Qualified Partnership {index}")).fetch_one(&pool).await.unwrap();
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
            .bind(team)
            .bind(person)
            .bind(partner)
            .execute(&pool)
            .await
            .unwrap();
        let award: i64 = sqlx::query_scalar("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES ($1,$2,1,1,FALSE,TRUE) RETURNING CAST(id AS BIGINT)").bind(team).bind(event).fetch_one(&pool).await.unwrap();
        if person == second {
            sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES ($1,$2)")
                .bind(award).bind(second).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES ($1,$2,1,1,FALSE,TRUE,$3)").bind(person).bind(event).bind(person == second).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO core_qualpoints (season,debater_id,points) VALUES ('2026',$1,8),('2025',$1,$2)")
            .bind(person).bind(historic).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO core_immaculategridhiddendebater (debater_id) VALUES ($1)")
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_qualpoints (season,debater_id,points) VALUES ('2020',$1,5)")
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_coty (season,school_id,points,place,tied) VALUES ('2020',$1,12,1,FALSE)",
    )
    .bind(campus)
    .execute(&pool)
    .await
    .unwrap();
    let online_club_award = || async {
        sqlx::query_scalar::<_, f64>(
            "SELECT CAST(points AS DOUBLE PRECISION) FROM core_coty WHERE school_id=$1 AND season='2020'",
        )
        .bind(campus)
        .fetch_optional(&pool)
        .await
        .unwrap()
    };
    assert_eq!(online_club_award().await, Some(12.0));
    let hidden_award_owners = || async {
        let mut owners = Vec::new();
        for statement in [
            "SELECT CAST(debater_id AS BIGINT) FROM core_immaculategridhiddendebater ORDER BY debater_id",
            "SELECT CAST(debater_id AS BIGINT) FROM core_teamresult_hidden_from_debaters ORDER BY debater_id",
            "SELECT CAST(debater_id AS BIGINT) FROM core_speakerresult WHERE hidden_from_profile ORDER BY debater_id",
        ] {
            owners.push(
                sqlx::query_scalar::<_, i64>(statement)
                    .fetch_all(&pool)
                    .await
                    .unwrap(),
            );
        }
        owners
    };
    let excluded = tournament(&pool, "Event Without Qualification Points", campus).await;
    sqlx::query("UPDATE core_tournament SET season='2024',qual_type=1 WHERE id=$1")
        .bind(excluded)
        .execute(&pool)
        .await
        .unwrap();
    let excluded_team: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ('No Qualification Points','',FALSE)
         RETURNING CAST(id AS BIGINT)",
    ).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
        .bind(excluded_team)
        .bind(second)
        .bind(partner_b)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
                 VALUES ($1,$2,1,1,FALSE,TRUE)")
        .bind(excluded_team).bind(excluded).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_qualpoints (season,debater_id,points) VALUES ('2024',$1,30),('2026',$2,7)")
        .bind(first).bind(partner_a).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_qual (season,debater_id,qual_type,points,place,tied)
                 VALUES ('2024',$1,0,-1,-1,FALSE)",
    )
    .bind(first)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_soty (season,debater_id,place,points,tied,marker_one,
                 marker_two,marker_three,marker_four,marker_five,marker_six)
                 VALUES ('2026',$1,1,12,FALSE,12,0,0,0,0,0)",
    )
    .bind(partner_a)
    .execute(&pool)
    .await
    .unwrap();

    let ballots = tournament(&pool, "Ballot Merge Test", campus).await;
    let mut sides = [0; 2];
    for (index, members) in [[first, second], [partner_a, partner_b]]
        .into_iter()
        .enumerate()
    {
        let team = sqlx::query_scalar::<_, i64>("INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)")
            .bind(format!("Ballot side {index}")).fetch_one(&pool).await.unwrap();
        sides[index] = team;
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
            .bind(team)
            .bind(members[0])
            .bind(members[1])
            .execute(&pool)
            .await
            .unwrap();
    }
    let ballot = sqlx::query_scalar::<_, i64>("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,$1,$2,$3,'','manual','{}','P1','prelim') RETURNING CAST(id AS BIGINT)").bind(sides[0]).bind(sides[1]).bind(ballots).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_role,debater_id,round_id,metadata,score_index,source_status,stage)
        VALUES (30,1,'PM',$1,$3,'{}',1,'','prelim'),(29,2,'MG',$2,$3,'{}',1,'','prelim')")
        .bind(first).bind(second).bind(ballot).execute(&pool).await.unwrap();
    let stats = || async {
        sqlx::query_as::<_, (i64, i64, i64, String, f64)>("SELECT CAST(id AS BIGINT),CAST(debater_id AS BIGINT),CAST(score_index AS BIGINT),debater_role,CAST(speaks AS DOUBLE PRECISION)
            FROM core_roundstats WHERE round_id=$1 ORDER BY id").bind(ballot).fetch_all(&pool).await.unwrap()
    };
    let prior_scores = stats().await;

    let router = support::router(pool.clone());
    let source = format!("records/debaters/{second}/");
    let target = format!("records/debaters/{first}/");
    let before_source = request(&router, &source, None, StatusCode::OK).await;
    let before_target = request(&router, &target, None, StatusCode::OK).await;
    let change = batch(vec![
        json!({"op":"merge_debaters", "source_id":second, "target_id":first,
        "source_revision":before_source["revision"],"target_revision":before_target["revision"]}),
    ]);
    let points = || async {
        sqlx::query_as::<_, (String, i64, f64)>(
            "SELECT season,CAST(debater_id AS BIGINT),CAST(points AS DOUBLE PRECISION)
            FROM core_qualpoints WHERE debater_id IN ($1,$2) ORDER BY season,debater_id",
        )
        .bind(first)
        .bind(second)
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    let before_points = points().await;
    assert_eq!(
        hidden_award_owners().await,
        [vec![second], vec![second], vec![second]]
    );
    let merged = request(&router, "batches/", Some(&change), StatusCode::OK).await;
    request(&router, &source, None, StatusCode::NOT_FOUND).await;
    assert_eq!(
        hidden_award_owners().await,
        [vec![first], vec![first], vec![first]]
    );
    assert_eq!(
        stats().await,
        [
            (prior_scores[0].0, first, 1, "PM".into(), 30.),
            (prior_scores[1].0, first, 2, "MG".into(), 29.)
        ]
    );
    assert_eq!(
        points().await,
        [
            ("2020".into(), first, 5.),
            ("2025".into(), first, 12.),
            ("2026".into(), first, 16.)
        ]
    );
    assert_eq!(online_club_award().await, None);
    let qualifications = sqlx::query_scalar::<_, String>(
        "SELECT season FROM core_qual WHERE debater_id=$1 AND qual_type=0 ORDER BY season",
    )
    .bind(first)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(qualifications, ["2025", "2026"]);
    let speaker = sqlx::query_as::<_, (i64,f64,i64)>("SELECT CAST(debater_id AS BIGINT),
        CAST(points AS DOUBLE PRECISION),CAST(place AS BIGINT) FROM core_soty WHERE season='2026' ORDER BY place")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(speaker, [(first, 16., 1), (partner_a, 12., 2)]);
    let untouched_points: f64 = sqlx::query_scalar(
        "SELECT CAST(points AS DOUBLE PRECISION) FROM core_qualpoints WHERE season='2026' AND debater_id=$1",
    ).bind(partner_a).fetch_one(&pool).await.unwrap();
    assert_eq!(untouched_points, 7.0);

    let undo = format!("batches/{}/undo/", merged["id"]);
    let revert = json!({"request_id":Uuid::new_v4(),"reason":"Restore the ranking fixture"});
    request(&router, &undo, Some(&revert), StatusCode::OK).await;
    assert_eq!(stats().await, prior_scores);
    assert_eq!(points().await, before_points);
    assert_eq!(online_club_award().await, Some(12.0));
    assert_eq!(
        hidden_award_owners().await,
        [vec![second], vec![second], vec![second]]
    );
    assert_eq!(
        request(&router, &source, None, StatusCode::OK).await,
        before_source
    );
    assert_eq!(
        request(&router, &target, None, StatusCode::OK).await,
        before_target
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_soty")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT season FROM core_qual ORDER BY season")
            .fetch_all(&pool)
            .await
            .unwrap(),
        ["2024"]
    );
}
