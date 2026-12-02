use std::collections::BTreeSet;

use axum::http::StatusCode;
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser};

pub(super) async fn school(pool: &AnyPool, name: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_school (name, short_name, included_in_oty, temporary, synthetic)
         VALUES ($1,'',TRUE,FALSE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub(super) async fn profile(pool: &AnyPool, name: &str, school: i64, season: Option<&str>) -> i64 {
    let (first, last) = name.split_once(' ').unwrap();
    sqlx::query_scalar(
        "INSERT INTO core_debater (first_name,last_name,status,school_id,first_season,latest_season,
          dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
         VALUES ($1,$2,1,$3,$4,$4,FALSE,FALSE,'[]',FALSE,'',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(first)
    .bind(last)
    .bind(school)
    .bind(season)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn proposed_aliases(markup: &str) -> Vec<BTreeSet<i64>> {
    let page = Html::parse_document(markup);
    let forms = Selector::parse("form:has(input[name='debater_one'])").unwrap();
    let people = Selector::parse("input[name='debater_one'], input[name='debater_two']").unwrap();
    page.select(&forms)
        .map(|form| {
            form.select(&people)
                .map(|input| input.attr("value").unwrap().parse().unwrap())
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn alias_suggestions_prioritize_known_seasons_and_combine_existing_groups() {
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let first = school(&pool, "Coverage North University").await;
    let second = school(&pool, "Coverage South University").await;
    let known_a = profile(&pool, "CoverageKnown AliasFixture", first, Some("2025")).await;
    let known_b = profile(&pool, "CoverageKnown AliasFixture", second, Some("2025")).await;
    let missing_a = profile(&pool, "CoverageMissing AliasFixture", first, None).await;
    let missing_b = profile(&pool, "CoverageMissing AliasFixture", second, None).await;
    let known_pair = BTreeSet::from([known_a, known_b]);
    let missing_pair = BTreeSet::from([missing_a, missing_b]);

    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/admin/").await;
    let path = "/core/admin/debater-aliases/";
    let list = browser.get(&app, path).await;
    assert_eq!(list.0, StatusCode::OK);
    let pairs = proposed_aliases(&list.2);
    let first_position = pairs.iter().position(|pair| pair == &known_pair).unwrap();
    let second_position = pairs.iter().position(|pair| pair == &missing_pair).unwrap();
    assert!(first_position < second_position);

    for [a, b] in [
        [known_a, known_b],
        [missing_a, missing_b],
        [known_a, missing_a],
    ] {
        let result = browser
            .submit(
                &app,
                path,
                &[
                    ("debater_one", &a.to_string()),
                    ("debater_two", &b.to_string()),
                ],
            )
            .await;
        assert_eq!(result.0, StatusCode::FOUND);
    }
    let groups: Vec<i64> = sqlx::query_scalar(
        "SELECT CAST(alias_group_id AS BIGINT) FROM core_debater WHERE id IN ($1,$2,$3,$4)
         ORDER BY id",
    )
    .bind(known_a)
    .bind(known_b)
    .bind(missing_a)
    .bind(missing_b)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(groups.len(), 4);
    assert!(groups.iter().all(|group| *group == groups[0]));
    let labels: Vec<String> = sqlx::query_scalar(
        "SELECT label FROM core_debateraliasgroup WHERE label LIKE 'Coverage% AliasFixture'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(labels, ["CoverageKnown AliasFixture"]);

    let list = browser.get(&app, path).await;
    assert_eq!(list.0, StatusCode::OK);
    let pairs = proposed_aliases(&list.2);
    assert!(!pairs.contains(&known_pair));
    assert!(!pairs.contains(&missing_pair));
}

#[tokio::test]
async fn school_admin_merge_request_requires_privileged_review_and_preserves_audit_names() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let reviewer = support::create_staff(&pool).await;
    let requester: i64 = sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
         is_active,is_staff,is_superuser,can_view_private_videos)
         SELECT 'coverage-requester',password,'merge@example.invalid','','',CURRENT_TIMESTAMP,
                TRUE,FALSE,FALSE,FALSE FROM core_user WHERE id=$1 RETURNING CAST(id AS BIGINT)",
    )
    .bind(reviewer)
    .fetch_one(&pool)
    .await
    .unwrap();
    let campus = school(&pool, "Coverage Merge School").await;
    sqlx::query(
        r#"INSERT INTO core_schooladmin (created_at,school_id,user_id,"primary")
           VALUES (CURRENT_TIMESTAMP,$1,$2,TRUE)"#,
    )
    .bind(campus)
    .bind(requester)
    .execute(&pool)
    .await
    .unwrap();
    let primary = profile(&pool, "CoverageMerge Keep", campus, Some("2026")).await;
    let duplicate = profile(&pool, "CoverageMerge Duplicate", campus, Some("2025")).await;
    profile(&pool, "CoverageMerge Archived", campus, Some("2024")).await;
    let synthetic = profile(&pool, "CoverageMerge Synthetic", campus, Some("2026")).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE,temporary=TRUE WHERE id=$1")
        .bind(synthetic)
        .execute(&pool)
        .await
        .unwrap();

    let app = support::router(pool.clone());
    let create = "/core/merge-debaters/request/";
    let review = "/core/merge-debaters/review/";
    let anonymous = support::send(&app, "GET", create, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::FOUND);
    let (school_admin, _) = Browser::signin_as(&app, "coverage-requester", false, "/").await;
    let form = school_admin.get(&app, create).await;
    assert_eq!(form.0, StatusCode::OK);
    assert!(!form.2.contains("CoverageMerge Keep"));
    assert_eq!(
        school_admin.get(&app, review).await.0,
        StatusCode::FORBIDDEN
    );

    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", "CoverageMerge")
        .append_pair("forward", &json!({"school": campus}).to_string())
        .finish();
    let search = school_admin
        .get(&app, &format!("/core/debaters/autocomplete/merge?{query}"))
        .await;
    assert_eq!(search.0, StatusCode::OK);
    let payload: Value = serde_json::from_str(&search.2).unwrap();
    let actual_ids: BTreeSet<&str> = payload["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["id"].as_str().unwrap())
        .collect();
    let primary_value = primary.to_string();
    let duplicate_value = duplicate.to_string();
    assert_eq!(
        actual_ids,
        BTreeSet::from([primary_value.as_str(), duplicate_value.as_str()])
    );

    let school_value = campus.to_string();
    let request_fields = [
        ("school_one", school_value.as_str()),
        ("school_two", school_value.as_str()),
        ("debater_one", primary_value.as_str()),
        ("debater_two", duplicate_value.as_str()),
        ("keep_debater", "debater_one"),
    ];
    assert_eq!(
        school_admin.submit(&app, create, &request_fields).await.0,
        StatusCode::FOUND
    );
    let repeated = school_admin.submit(&app, create, &request_fields).await;
    assert_eq!(repeated.0, StatusCode::OK);
    let pending: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT CAST(id AS BIGINT),primary_school_name,secondary_school_name
         FROM core_mergedebaterrequest WHERE requested_by_id=$1 AND status='pending'",
    )
    .bind(requester)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(pending.len(), 1);
    let (request, first_school, second_school) = &pending[0];
    assert_eq!(first_school, "Coverage Merge School");
    assert_eq!(second_school, first_school);
    let request_value = request.to_string();
    let approval = [
        ("action", "approve"),
        ("request_id", request_value.as_str()),
    ];
    assert_eq!(
        school_admin.submit(&app, review, &approval).await.0,
        StatusCode::FORBIDDEN
    );
    let (superuser, _) = Browser::signin(&app, false, "/").await;
    assert_eq!(superuser.get(&app, review).await.0, StatusCode::OK);
    assert_eq!(
        superuser.submit(&app, review, &approval).await.0,
        StatusCode::FOUND
    );

    let saved: (String, String, Option<i64>, i64) = sqlx::query_as(
        "SELECT status,secondary_name,CAST(secondary_debater_id AS BIGINT),
         CAST(processed_by_id AS BIGINT) FROM core_mergedebaterrequest WHERE id=$1",
    )
    .bind(request)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        saved,
        (
            "approved".into(),
            "CoverageMerge Duplicate".into(),
            None,
            reviewer
        )
    );
    let remaining: Vec<i64> =
        sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_debater WHERE id IN ($1,$2)")
            .bind(primary)
            .bind(duplicate)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, [primary]);
}
