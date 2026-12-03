use std::{fs, process::Command};

use axum::{
    Router,
    http::{HeaderMap, StatusCode, header},
};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, cookie, profile, school};

const TOOLS: &str = "/core/admin-tools/";
const RESOLVE: &str = "/core/admin/synthetic-resolve/";
const SUGGESTIONS: &str = "/core/admin/synthetic-resolution-suggestions/";
const CLEANUP: &str = "/core/admin/synthetic-cleanup/";
const RECORDING_ASSERTION: &str = "BLACK_ROD_TEST_SYNTHETIC_AMENDMENT_REPORT";

pub(super) async fn assert_redirect_notices(
    app: &Router,
    browser: &Browser,
    headers: &HeaderMap,
    destination: &str,
    notices: &[&str],
) {
    assert_eq!(headers[header::LOCATION], destination);
    let (value, _) = cookie(headers, "messages").expect("the action should set a notice");
    let cookies = format!("{}; messages={value}", browser.cookie);
    let (status, headers, markup) =
        support::send(app, "GET", destination, &[("cookie", &cookies)], "").await;
    assert_eq!(status, StatusCode::OK);
    let page = Html::parse_document(&markup);
    let alerts = Selector::parse("[role=alert]").unwrap();
    for notice in notices {
        assert!(
            page.select(&alerts)
                .any(|alert| alert.text().collect::<String>().contains(notice)),
            "{notice}"
        );
    }
    assert!(
        cookie(&headers, "messages")
            .is_some_and(|(value, attributes)| value.is_empty() && attributes.contains("Max-Age=0"))
    );
}

async fn imported_school(pool: &AnyPool, name: &str) -> i64 {
    let id = school(pool, name).await;
    sqlx::query("UPDATE core_school SET synthetic=TRUE,temporary=TRUE WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn imported_person(pool: &AnyPool, name: &str, school: i64) -> i64 {
    let id = profile(pool, name, school, None).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE,temporary=TRUE WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn team(pool: &AnyPool, name: &str, member: Option<i64>) -> i64 {
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_team (name,short_name,synthetic)
        VALUES ($1,'',TRUE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    if let Some(person) = member {
        sqlx::query("INSERT INTO core_team_debaters(team_id,debater_id) VALUES ($1,$2)")
            .bind(id)
            .bind(person)
            .execute(pool)
            .await
            .unwrap();
    }
    id
}

async fn review(
    app: &Router,
    admin: &Browser,
    action: &str,
    kind: &str,
    source: i64,
    target: i64,
) -> Value {
    let response = admin
        .submit(
            app,
            SUGGESTIONS,
            &[
                ("action", action),
                ("entity_type", kind),
                ("synthetic_id", &source.to_string()),
                ("target_id", &target.to_string()),
            ],
        )
        .await;
    assert_eq!(response.0, StatusCode::OK);
    serde_json::from_str(&response.2).unwrap()
}

fn suggestion_row(kind: &str, synthetic: i64, canonical: i64) -> Selector {
    Selector::parse(&format!(
        "tr.suggestion-row[data-entity-type='{kind}'][data-synthetic-id='{synthetic}'][data-target-id='{canonical}']"
    )).unwrap()
}

#[tokio::test]
async fn admin_tools_links_to_maintenance_and_configures_both_resolver_searches() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (status, _, html) = admin.get(&app, TOOLS).await;
    assert_eq!(status, StatusCode::OK);
    let doc = Html::parse_document(&html);
    for (kind, attribute, path, label) in [
        ("form", "action", RESOLVE, "Resolve"),
        (
            "form",
            "action",
            "/core/admin/elo-cache/invalidate/",
            "Invalidate ELO Cache",
        ),
        (
            "form",
            "action",
            "/core/admin/round-amendments/",
            "Upload and Apply",
        ),
        ("a", "href", SUGGESTIONS, "Synthetic Suggestions"),
        ("a", "href", CLEANUP, "Synthetic Cleanup"),
        (
            "a",
            "href",
            "/core/admin/scheduling/",
            "Scheduling Workspace",
        ),
        (
            "a",
            "href",
            "/core/admin/school-short-names/",
            "School Short Names",
        ),
        ("a", "href", "#round-amendments", "Round Amendments"),
    ] {
        let element = Selector::parse(&format!("{kind}[{attribute}='{path}']")).unwrap();
        assert!(
            doc.select(&element)
                .any(|node| { node.text().collect::<String>().contains(label) }),
            "{path}: {label}"
        );
    }
    for (id, target, synthetic) in [
        ("synthetic_search", "synthetic_id", "true"),
        ("target_search", "target_id", "false"),
    ] {
        let selector = Selector::parse(&format!(
            "#synthetic-resolution select#{id}[data-target-input='{target}'][data-synthetic='{synthetic}']"
        )).unwrap();
        assert_eq!(doc.select(&selector).count(), 1);
    }
    assert!(html.contains("Resolve Synthetic Entity"));
}

#[tokio::test]
async fn resolver_autocomplete_distinguishes_synthetic_and_canonical_records_by_text_and_id() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let home = school(&pool, "Resolver Home").await;
    let campus_alias = imported_school(&pool, "Resolver Imported College").await;
    let campus = school(&pool, "Resolver Canonical College").await;
    let synthetic = imported_person(&pool, "Search Imported", home).await;
    let canonical = profile(&pool, "Search Canonical", home, None).await;
    let synthetic_team = team(&pool, "Resolver Imported Team", Some(synthetic)).await;
    let canonical_team = team(&pool, "Resolver Canonical Team", Some(canonical)).await;
    sqlx::query("UPDATE core_team SET synthetic=FALSE WHERE id=$1")
        .bind(canonical_team)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    for (route, source, target, text, source_label, target_label) in [
        (
            "debaters",
            synthetic,
            canonical,
            "Resolver Home",
            "Search Imported",
            "Search Canonical",
        ),
        (
            "schools",
            campus_alias,
            campus,
            "College",
            "Resolver Imported College",
            "Resolver Canonical College",
        ),
        (
            "teams",
            synthetic_team,
            canonical_team,
            "Resolver Home",
            "Resolver Imported Team",
            "Resolver Canonical Team",
        ),
    ] {
        for (id, synthetic_only, label) in [
            (source, "true", source_label),
            (target, "false", target_label),
        ] {
            for query in [text, &id.to_string()] {
                let params = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("q", query)
                    .append_pair("synthetic", synthetic_only)
                    .finish();
                let response = admin
                    .get(&app, &format!("/core/{route}/autocomplete?{params}"))
                    .await;
                assert_eq!(response.0, StatusCode::OK, "{route}: {params}");
                let payload: Value = serde_json::from_str(&response.2).unwrap();
                let results = payload["results"].as_array().unwrap();
                assert_eq!(results.len(), 1, "{route}: {params}: {payload}");
                assert_eq!(results[0]["id"], id.to_string());
                assert!(
                    results[0]["text"].as_str().unwrap().contains(label),
                    "{payload}"
                );
            }
        }
    }
}

#[tokio::test]
async fn synthetic_school_scope_matches_canonical_debaters_outside_the_recent_slice() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let home = school(&pool, "Canonical Host").await;
    let canonical = profile(&pool, "Casey Brown", home, None).await;
    let imported = imported_school(&pool, "Synthetic Resolver School").await;
    let synthetic = imported_person(&pool, "Casey Browne", imported).await;
    sqlx::query(
        "INSERT INTO core_debater
            (first_name,last_name,status,school_id,first_season,latest_season,
            dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
         SELECT 'Recent', 'Filler' || sequence.n,1,$1,NULL,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE
         FROM (WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM numbers WHERE n<10001)
               SELECT n FROM numbers) sequence",
    ).bind(home).execute(&pool).await.unwrap();
    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (status, _, html) = admin
        .get(
            &app,
            &format!("{SUGGESTIONS}?run=1&synthetic_schools={imported}"),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let doc = Html::parse_document(&html);
    let matching = suggestion_row("debater", synthetic, canonical);
    let row = doc.select(&matching).next().expect("older canonical match");
    let text = row.text().collect::<String>();
    assert!(text.contains("Casey Browne") && text.contains("Casey Brown"));
}

#[tokio::test]
async fn synthetic_suggestions_match_selected_records_and_preserve_resolution_history() {
    let (_directory, pool) = support::empty_sqlite().await;
    let actor = support::create_staff(&pool).await;
    let campus = school(&pool, "Canonical Campus").await;
    let canonical = profile(&pool, "Casey Brown", campus, Some("2025")).await;
    let synthetic = imported_person(&pool, "Casey Browne", campus).await;
    let campus_alias = imported_school(&pool, "UCLA").await;
    let full_name = school(&pool, "University of California Los Angeles").await;
    let abbreviated = imported_school(&pool, "Resolver Univ").await;
    let university = school(&pool, "Resolver University Main").await;
    sqlx::query("UPDATE core_school SET short_name='RU' WHERE id IN ($1,$2)")
        .bind(abbreviated)
        .bind(university)
        .execute(&pool)
        .await
        .unwrap();
    let unrelated = imported_person(&pool, "Unrelated Source Person", campus_alias).await;
    let unlinked = team(&pool, "Synthetic Source Roster", Some(synthetic)).await;
    sqlx::query("INSERT INTO core_schoollookup (server_name,school_id) VALUES ('source-ucla',$1)")
        .bind(campus_alias)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    assert_eq!(
        support::send(&app, "GET", SUGGESTIONS, &[], "").await.0,
        StatusCode::FOUND
    );
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let unloaded = admin.get(&app, SUGGESTIONS).await;
    assert_eq!(unloaded.0, StatusCode::OK);
    assert!(unloaded.2.contains("Synthetic Resolution Suggestions"));
    assert!(unloaded.2.contains("No suggestions have been loaded yet"));
    assert!(!unloaded.2.contains("Casey Brown"));
    let school_only = admin
        .get(
            &app,
            &format!("{SUGGESTIONS}?run=1&synthetic_schools={abbreviated}"),
        )
        .await;
    assert_eq!(school_only.0, StatusCode::OK);
    assert!(school_only.2.contains("School Suggestions"));
    assert!(
        Html::parse_document(&school_only.2)
            .select(&suggestion_row("school", abbreviated, university))
            .next()
            .is_some()
    );
    let scoped = format!(
        "{SUGGESTIONS}?run=1&synthetic_debaters={synthetic}&synthetic_schools={campus_alias}"
    );
    let suggested = admin.get(&app, &scoped).await;
    assert_eq!(suggested.0, StatusCode::OK);
    assert!(suggested.2.contains("Debater Suggestions"));
    for name in [
        "Casey Browne",
        "Casey Brown",
        "UCLA",
        "University of California Los Angeles",
    ] {
        assert!(suggested.2.contains(name), "Missing {name}");
    }
    assert!(!suggested.2.contains("Unrelated Source Person"));
    assert!(
        Html::parse_document(&suggested.2)
            .select(&suggestion_row("school", campus_alias, full_name))
            .next()
            .is_some()
    );
    assert!(admin.get(&app, &scoped).await.2.contains("Casey Brown"));

    for _ in 0..2 {
        let rejected = review(&app, &admin, "reject", "debater", synthetic, canonical).await;
        assert_eq!(rejected["success"], true);
        assert_eq!(rejected["action"], "reject");
    }
    let hidden = admin
        .get(
            &app,
            &format!("{SUGGESTIONS}?run=1&synthetic_debaters={synthetic}&refresh=1"),
        )
        .await;
    assert_eq!(hidden.0, StatusCode::OK);
    let rejected_pair = suggestion_row("debater", synthetic, canonical);
    assert!(
        Html::parse_document(&suggested.2)
            .select(&rejected_pair)
            .next()
            .is_some()
    );
    assert!(
        Html::parse_document(&hidden.2)
            .select(&rejected_pair)
            .next()
            .is_none()
    );
    let invalid = review(&app, &admin, "resolve", "debater", synthetic, synthetic).await;
    assert_eq!(invalid["success"], false);
    let resolved = review(&app, &admin, "resolve", "debater", synthetic, canonical).await;
    assert_eq!(resolved["success"], true, "{resolved}");
    let affiliation = review(&app, &admin, "resolve", "school", campus_alias, full_name).await;
    assert_eq!(affiliation["success"], true, "{affiliation}");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_debater WHERE id=$1")
            .bind(synthetic)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0,
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(debater_id AS BIGINT) FROM core_team_debaters WHERE team_id=$1"
        )
        .bind(unlinked)
        .fetch_one(&pool)
        .await
        .unwrap(),
        canonical,
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(school_id AS BIGINT) FROM core_debater WHERE id=$1"
        )
        .bind(unrelated)
        .fetch_one(&pool)
        .await
        .unwrap(),
        full_name,
    );
    assert_eq!(
        sqlx::query_scalar::<_,i64>("SELECT CAST(school_id AS BIGINT) FROM core_schoollookup WHERE server_name='source-ucla'").fetch_one(&pool).await.unwrap(), full_name,
    );
    let audit = sqlx::query_as::<_, (String, String, String, i64)>("SELECT action,synthetic_name,resolved_to_name,CAST(actor_id AS BIGINT) FROM core_syntheticresolutionlog ORDER BY id")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(
        audit,
        [
            (
                "rejected".into(),
                "Casey Browne".into(),
                "Casey Brown".into(),
                actor
            ),
            (
                "resolved".into(),
                "Casey Browne".into(),
                "Casey Brown".into(),
                actor
            ),
            (
                "resolved".into(),
                "UCLA".into(),
                "University of California Los Angeles".into(),
                actor
            ),
        ]
    );
}

#[tokio::test]
async fn direct_synthetic_resolution_preserves_the_partner_and_records_the_admin_action() {
    let (_directory, pool) = support::empty_sqlite().await;
    let actor = support::create_staff(&pool).await;
    let campus = school(&pool, "Resolution Host").await;
    let source = imported_person(&pool, "Imported Debater", campus).await;
    let target = profile(&pool, "Canonical Debater", campus, None).await;
    let partner = profile(&pool, "Unaffiliated Partner", campus, None).await;
    sqlx::query("UPDATE core_debater SET school_id=NULL WHERE id=$1")
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();
    let roster = team(&pool, "Resolution Team", Some(source)).await;
    sqlx::query("UPDATE core_team SET synthetic=FALSE WHERE id=$1")
        .bind(roster)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
        .bind(roster)
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();
    let suggested_source = imported_person(&pool, "Suggested Imported", campus).await;
    let suggested_target = profile(&pool, "Suggested Canonical", campus, None).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let reason = "manual reconciliation";
    let (status, headers, _) = admin
        .submit(
            &app,
            RESOLVE,
            &[
                ("entity_type", "debater"),
                ("synthetic_id", &source.to_string()),
                ("target_id", &target.to_string()),
                ("reason", reason),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &admin,
        &headers,
        TOOLS,
        &["Synthetic entity resolved successfully."],
    )
    .await;
    let members = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(debater_id AS BIGINT)
        FROM core_team_debaters WHERE team_id=$1 ORDER BY debater_id",
    )
    .bind(roster)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(members, [target, partner]);
    let people = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_debater
        WHERE id IN ($1,$2) ORDER BY id",
    )
    .bind(source)
    .bind(target)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(people, [target]);
    let audit: (String, String, i64) = sqlx::query_as(
        "SELECT action,reason,CAST(actor_id AS BIGINT)
         FROM core_syntheticresolutionlog
         WHERE entity_type='debater' AND synthetic_id=$1 AND resolved_to_id=$2",
    )
    .bind(source)
    .bind(target)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, ("resolved".into(), reason.into(), actor));

    let response = review(
        &app,
        &admin,
        "resolve",
        "debater",
        suggested_source,
        suggested_target,
    )
    .await;
    assert_eq!(response["success"], true, "{response}");
    assert!(response["warning"].is_null(), "{response}");
    if let Some(path) = std::env::var_os(RECORDING_ASSERTION) {
        let document: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            document["actions"],
            json!([
                {"type":"resolve_synthetic","entity_type":"debater","synthetic_id":source,
                    "target_id":target,"reason":reason},
                {"type":"resolve_synthetic","entity_type":"debater","synthetic_id":suggested_source,
                    "target_id":suggested_target,"reason":"Suggested synthetic debater resolution"}
            ])
        );
    }
}

#[test]
fn development_records_direct_and_suggested_synthetic_resolutions_for_replay() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("synthetic-amendments.json");
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "synthetic::direct_synthetic_resolution_preserves_the_partner_and_records_the_admin_action"])
        .env("ENV", "development")
        .env("ROUND_AMENDMENTS_FILE", &path)
        .env(RECORDING_ASSERTION, &path)
        .output().unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(path.is_file(), "the child must execute a resolution test");
}

#[tokio::test]
async fn development_backfill_recovers_only_missing_synthetic_resolution_actions() {
    let (sandbox, pool) = support::empty_sqlite().await;
    let actor = support::create_staff(&pool).await;
    let suggested = "synthetic_resolution_suggestions";
    for (kind, source, target, status, origin, date) in [
        ("school", 601, 88, "resolved", suggested, "2026-01-02"),
        ("debater", 501, 77, "resolved", suggested, "2026-01-01"),
        ("debater", 502, 79, "rejected", suggested, "2026-01-03"),
        ("debater", 504, 80, "resolved", "admin_tools", "2026-01-04"),
    ] {
        sqlx::query(
            "INSERT INTO core_syntheticresolutionlog
            (entity_type,synthetic_id,resolved_to_id,synthetic_name,resolved_to_name,reason,
             source_context,synthetic_snapshot,created_at,actor_id,action)
            VALUES ($1,$2,$3,'Source','Target',$4,$5,'{}',$6,$7,$8)",
        )
        .bind(kind)
        .bind(source)
        .bind(target)
        .bind(format!("Suggested synthetic {kind} resolution"))
        .bind(json!({"source":origin}).to_string())
        .bind(date)
        .bind(actor)
        .bind(status)
        .execute(&pool)
        .await
        .unwrap();
    }
    let path = sandbox.path().join("recovered-amendments.json");
    let config = sandbox.path().join("empty.env");
    fs::write(&config, "").unwrap();
    let existing = json!({
        "type":"resolve_synthetic","entity_type":"debater","synthetic_id":501,
        "target_id":77,"reason":"Suggested synthetic debater resolution"
    });
    let missing = json!({
        "type":"resolve_synthetic","entity_type":"school","synthetic_id":601,
        "target_id":88,"reason":"Suggested synthetic school resolution"
    });
    let original = json!({"source_note":"Preserve this metadata", "actions":[existing]});
    fs::write(&path, original.to_string()).unwrap();
    let start = |mode: &str, args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_black-rod"));
        command
            .env("ENV", mode)
            .env("DOT_ENV_FILE", &config)
            .env("BLACK_ROD_CURRENT_SEASON", "2026")
            .env(
                "BLACK_ROD_DATABASE_URL",
                pool.connect_options().database_url.as_str(),
            )
            .env("LIVE_MITTAB_DIRECTORY_URL", "")
            .env("LIVE_MITTAB_SOURCES", "")
            .env("ROUND_AMENDMENTS_FILE", &path)
            .arg("backfill_synthetic_resolution_actions")
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let report = |child: std::process::Child| {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let disabled = report(start("test", &[]));
    assert!(disabled.contains("Recorded 0 synthetic resolution actions and skipped 0 duplicates."));
    assert_eq!(fs::read_to_string(&path).unwrap(), original.to_string());

    let one = start("development", &[]);
    let two = start("development", &[]);
    let mut outcomes = [report(one), report(two)];
    outcomes.sort();
    assert_eq!(
        outcomes,
        [
            "Recorded 0 synthetic resolution actions and skipped 2 duplicates.\n",
            "Recorded 1 synthetic resolution actions and skipped 1 duplicates.\n",
        ]
    );
    let document: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(document["actions"], json!([existing, missing]));
    assert_eq!(document["source_note"], original["source_note"]);
    assert!(document["last_updated_at"].as_str().is_some());

    let other = report(start("development", &["--source", "admin_tools"]));
    assert!(other.contains("Recorded 1 synthetic resolution actions and skipped 0 duplicates."));
    let refreshed: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(
        refreshed["actions"],
        json!([existing, missing, {
            "type":"resolve_synthetic","entity_type":"debater","synthetic_id":504,
            "target_id":80,"reason":"Suggested synthetic debater resolution",
        }])
    );
}

#[tokio::test]
async fn synthetic_cleanup_deletes_isolated_records_and_rechecks_new_references() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = imported_school(&pool, "Disposable Imported Campus").await;
    let person = imported_person(&pool, "Disposable Imported Debater", campus).await;
    let roster = team(&pool, "Disposable Imported Team", Some(person)).await;
    let partner = imported_person(&pool, "Disposable Imported Partner", campus).await;
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
        .bind(roster)
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();
    let newly_used = imported_school(&pool, "Recently Linked Campus").await;
    let linked_person = imported_person(&pool, "Recently Linked Debater", newly_used).await;
    let linked_roster = team(&pool, "Recently Linked Team", Some(linked_person)).await;
    let permanent_campus = school(&pool, "Permanent Campus").await;
    let standalone = imported_person(&pool, "Unused Exported Debater", permanent_campus).await;
    let free_school = imported_school(&pool, "Unused Exported Campus").await;
    let free_team = team(&pool, "Unused Exported Team", None).await;
    let partial = imported_school(&pool, "Partially Selected Campus").await;
    let partial_member = imported_person(&pool, "Partially Selected Debater", partial).await;
    let partial_team = team(&pool, "Partially Selected Team", Some(partial_member)).await;
    let protected = imported_school(&pool, "Protected Imported Campus").await;
    profile(&pool, "Permanent Attached Debater", protected, None).await;
    let protected_member = imported_person(&pool, "Protected Attached Debater", protected).await;
    let protected_team = team(&pool, "Protected Linked Team", Some(protected_member)).await;
    let used_school = imported_school(&pool, "Mapped Imported Campus").await;
    sqlx::query(
        "INSERT INTO core_schoollookup (server_name,school_id) VALUES ('known-reference',$1)",
    )
    .bind(used_school)
    .execute(&pool)
    .await
    .unwrap();

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let page = admin.get(&app, CLEANUP).await;
    assert_eq!(page.0, StatusCode::OK);
    for name in [
        "Disposable Imported Campus",
        "Disposable Imported Debater",
        "Disposable Imported Partner",
        "Disposable Imported Team",
        "Recently Linked Campus",
        "Unused Exported Debater",
        "Unused Exported Campus",
        "Unused Exported Team",
    ] {
        assert!(page.2.contains(name), "Missing {name}");
    }
    for name in [
        "Mapped Imported Campus",
        "Protected Imported Campus",
        "Protected Attached Debater",
        "Protected Linked Team",
    ] {
        assert!(!page.2.contains(name), "{name} has a retained reference");
    }
    sqlx::query(
        "INSERT INTO core_schoollookup (server_name,school_id) VALUES ('new-live-reference',$1)",
    )
    .bind(newly_used)
    .execute(&pool)
    .await
    .unwrap();
    let values = [
        format!("school:{campus}"),
        format!("debater:{person}"),
        format!("debater:{partner}"),
        format!("team:{roster}"),
        format!("school:{free_school}"),
        format!("team:{free_team}"),
        format!("school:{newly_used}"),
        format!("team:{linked_roster}"),
        format!("debater:{standalone}"),
        format!("school:{partial}"),
        format!("team:{partial_team}"),
    ];
    let fields: Vec<_> = values
        .iter()
        .map(|id| ("selected_ids", id.as_str()))
        .collect();
    let (status, headers, _) = admin.submit(&app, CLEANUP, &fields).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &admin,
        &headers,
        CLEANUP,
        &[
            "Deleted 7 synthetic cleanup entities.",
            "Skipped 4 selections",
        ],
    )
    .await;
    let schools = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_school WHERE synthetic ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(schools, [newly_used, partial, protected, used_school]);
    let people = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_debater WHERE synthetic ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(people, [linked_person, partial_member, protected_member]);
    let teams = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_team WHERE synthetic ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(teams, [linked_roster, partial_team, protected_team]);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_schoollookup WHERE school_id=$1")
            .bind(newly_used)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
}
