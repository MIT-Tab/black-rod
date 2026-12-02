use axum::{Router, http::StatusCode};
use scraper::{Html, Selector};
use serde_json::Value;
use sqlx::AnyPool;

use super::people::{profile, school};
use crate::support::{self, Browser};

const SUGGESTIONS: &str = "/core/admin/synthetic-resolution-suggestions/";
const CLEANUP: &str = "/core/admin/synthetic-cleanup/";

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

#[tokio::test]
async fn synthetic_suggestions_match_selected_records_and_preserve_resolution_history() {
    let (_directory, pool) = support::empty_sqlite().await;
    let actor = support::create_staff(&pool).await;
    let campus = school(&pool, "Canonical Campus").await;
    let canonical = profile(&pool, "Casey Brown", campus, Some("2025")).await;
    let synthetic = imported_person(&pool, "Casey Browne", campus).await;
    let campus_alias = imported_school(&pool, "UCLA").await;
    let full_name = school(&pool, "University of California Los Angeles").await;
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
    assert!(unloaded.2.contains("No suggestions have been loaded yet"));
    assert!(!unloaded.2.contains("Casey Browne"));
    let scoped = format!(
        "{SUGGESTIONS}?run=1&synthetic_debaters={synthetic}&synthetic_schools={campus_alias}"
    );
    let suggested = admin.get(&app, &scoped).await;
    assert_eq!(suggested.0, StatusCode::OK);
    for name in [
        "Casey Browne",
        "Casey Brown",
        "UCLA",
        "University of California Los Angeles",
    ] {
        assert!(suggested.2.contains(name), "Missing {name}");
    }
    assert!(!suggested.2.contains("Unrelated Source Person"));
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
    let rejected_pair = Selector::parse(&format!(
        "tr.suggestion-row[data-entity-type='debater'][data-synthetic-id='{synthetic}'][data-target-id='{canonical}']"
    )).unwrap();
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
async fn synthetic_cleanup_deletes_isolated_records_and_rechecks_new_references() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = imported_school(&pool, "Disposable Imported Campus").await;
    let person = imported_person(&pool, "Disposable Imported Debater", campus).await;
    let roster = team(&pool, "Disposable Imported Team", Some(person)).await;
    let newly_used = imported_school(&pool, "Recently Linked Campus").await;
    let linked_person = imported_person(&pool, "Recently Linked Debater", newly_used).await;
    let linked_roster = team(&pool, "Recently Linked Team", Some(linked_person)).await;
    let permanent_campus = school(&pool, "Permanent Campus").await;
    let standalone = imported_person(&pool, "Unused Exported Debater", permanent_campus).await;
    let protected = imported_school(&pool, "Protected Imported Campus").await;
    profile(&pool, "Permanent Attached Debater", protected, None).await;

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let page = admin.get(&app, CLEANUP).await;
    assert_eq!(page.0, StatusCode::OK);
    for name in [
        "Disposable Imported Campus",
        "Disposable Imported Debater",
        "Disposable Imported Team",
        "Recently Linked Campus",
        "Unused Exported Debater",
    ] {
        assert!(page.2.contains(name), "Missing {name}");
    }
    assert!(!page.2.contains("Protected Imported Campus"));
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
        format!("team:{roster}"),
        format!("school:{newly_used}"),
        format!("team:{linked_roster}"),
        format!("debater:{standalone}"),
    ];
    let fields: Vec<_> = values
        .iter()
        .map(|id| ("selected_ids", id.as_str()))
        .collect();
    assert_eq!(
        admin.submit(&app, CLEANUP, &fields).await.0,
        StatusCode::FOUND
    );
    let schools = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_school WHERE synthetic ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(schools, [newly_used, protected]);
    let people =
        sqlx::query_scalar::<_, i64>("SELECT CAST(id AS BIGINT) FROM core_debater WHERE synthetic")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(people, [linked_person]);
    let teams =
        sqlx::query_scalar::<_, i64>("SELECT CAST(id AS BIGINT) FROM core_team WHERE synthetic")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(teams, [linked_roster]);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_schoollookup WHERE school_id=$1")
            .bind(newly_used)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
}
