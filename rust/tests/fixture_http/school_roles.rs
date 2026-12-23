use axum::{
    Router,
    http::{StatusCode, header},
};
use scraper::{Html, Selector};
use serde_json::Value;
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school};

async fn add(app: &Router, browser: &Browser, school: i64, user: i64) -> Value {
    let (status, _, body) = browser
        .submit(
            app,
            "/core/manage-school-admins/add/",
            &[
                ("school_id", &school.to_string()),
                ("user_id", &user.to_string()),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

async fn modify(app: &Router, browser: &Browser, action: &str, role: i64) -> (StatusCode, Value) {
    let (status, _, body) = browser
        .submit(
            app,
            &format!("/core/manage-school-admins/{action}/"),
            &[("school_admin_id", &role.to_string())],
        )
        .await;
    (status, serde_json::from_str(&body).unwrap())
}

#[tokio::test]
async fn school_admin_roles_enforce_one_primary_and_allow_safe_self_removal() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let root_user = support::create_staff(&pool).await;
    let mut users = Vec::new();
    for name in ["coverage-primary", "coverage-member", "coverage-helper"] {
        let user: i64 = sqlx::query_scalar(
            "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
             is_active,is_staff,is_superuser,can_view_private_videos)
             SELECT $1,password,$2,'','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE
             FROM core_user WHERE id=$3 RETURNING CAST(id AS BIGINT)",
        )
        .bind(name)
        .bind(format!("{name}@example.invalid"))
        .bind(root_user)
        .fetch_one(&pool)
        .await
        .unwrap();
        users.push(user);
    }
    let [primary_id, member_id, helper_id]: [i64; 3] = users.try_into().unwrap();
    let campus = school(&pool, "Coverage Role University").await;
    let outside = school(&pool, "Coverage Outside University").await;
    profile(&pool, "Coverage RecentDebater", campus, Some("2026")).await;
    let old = profile(&pool, "Coverage OldDebater", campus, Some("2018")).await;

    let app = support::router(pool.clone());
    let dashboard = "/core/school-admin/";
    let management = "/core/manage-school-admins/";
    assert_eq!(
        support::send(&app, "GET", dashboard, &[], "").await.0,
        StatusCode::FOUND
    );
    let (root, _) = Browser::signin(&app, false, "/").await;
    let (primary, _) = Browser::signin_as(&app, "coverage-primary", false, "/").await;
    assert_eq!(root.get(&app, management).await.0, StatusCode::OK);
    assert_eq!(root.get(&app, dashboard).await.0, StatusCode::FORBIDDEN);
    assert_eq!(primary.get(&app, dashboard).await.0, StatusCode::FORBIDDEN);

    let created = add(&app, &root, campus, primary_id).await;
    assert_eq!(created["created"], true);
    assert_eq!(created["admin"]["primary"], true);
    let primary_role = created["admin"]["id"].as_i64().unwrap();
    let duplicate = add(&app, &root, campus, primary_id).await;
    assert_eq!(duplicate["created"], false);
    assert_eq!(duplicate["admin"]["id"], primary_role);

    let page = primary.get(&app, dashboard).await;
    assert_eq!(page.0, StatusCode::OK);
    assert!(page.2.contains("Coverage Role University"));
    assert!(page.2.contains("RecentDebater"));
    assert!(!page.2.contains("OldDebater"));
    assert_eq!(
        primary
            .get(&app, &format!("/core/school-admin/debater/{old}/edit/"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(primary.get(&app, management).await.0, StatusCode::FORBIDDEN);
    let denied = primary
        .submit(
            &app,
            "/core/manage-school-admins/add/",
            &[
                ("school_id", &outside.to_string()),
                ("user_id", &member_id.to_string()),
            ],
        )
        .await;
    assert_eq!(denied.0, StatusCode::FORBIDDEN);

    let nomination = add(&app, &primary, campus, member_id).await;
    let member_role = nomination["admin"]["id"].as_i64().unwrap();
    assert_eq!(nomination["admin"]["primary"], false);
    let (member, _) = Browser::signin_as(&app, "coverage-member", false, "/").await;

    let autocomplete = member
        .get(&app, "/core/user-autocomplete/?q=coverage-helper")
        .await;
    assert_eq!(autocomplete.0, StatusCode::OK);
    let matches: Value = serde_json::from_str(&autocomplete.2).unwrap();
    assert_eq!(matches["results"].as_array().unwrap().len(), 1);
    assert!(
        matches["results"][0]["text"]
            .as_str()
            .unwrap()
            .contains("coverage-helper")
    );

    let helper_role = add(&app, &member, campus, helper_id).await["admin"]["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        modify(&app, &member, "primary", member_role).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        modify(&app, &member, "remove", helper_role).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        modify(&app, &member, "remove", primary_role).await.0,
        StatusCode::FORBIDDEN
    );
    assert!(role_exists(&pool, primary_role).await);
    assert_eq!(
        modify(&app, &root, "remove", primary_role).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        modify(&app, &primary, "remove", primary_role).await.0,
        StatusCode::BAD_REQUEST
    );
    assert!(role_exists(&pool, primary_role).await);
    assert_eq!(
        modify(&app, &primary, "remove", helper_role).await.0,
        StatusCode::OK
    );
    assert!(!role_exists(&pool, helper_role).await);
    let helper_role = add(&app, &primary, campus, helper_id).await["admin"]["id"]
        .as_i64()
        .unwrap();

    assert_eq!(
        modify(&app, &member, "remove", member_role).await.0,
        StatusCode::OK
    );
    assert!(!role_exists(&pool, member_role).await);
    assert_eq!(member.get(&app, dashboard).await.0, StatusCode::FORBIDDEN);
    let (status, transferred) = modify(&app, &primary, "primary", helper_role).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(transferred["primary_admin_id"], helper_role);
    assert_eq!(transferred["demoted_admin_id"], primary_role);
    assert_eq!(
        assignments(&pool, campus).await,
        [(primary_id, 0), (helper_id, 1)]
    );
    assert_eq!(
        modify(&app, &primary, "remove", primary_role).await.0,
        StatusCode::OK
    );
    assert_eq!(primary.get(&app, dashboard).await.0, StatusCode::FORBIDDEN);

    assert_eq!(assignments(&pool, campus).await, [(helper_id, 1)]);

    let original = add(&app, &root, outside, primary_id).await;
    let original_role = original["admin"]["id"].as_i64().unwrap();
    assert_eq!(original["admin"]["primary"], true);
    let successor = add(&app, &root, outside, member_id).await;
    let successor_role = successor["admin"]["id"].as_i64().unwrap();
    assert_eq!(successor["admin"]["primary"], false);
    assert_eq!(
        modify(&app, &root, "remove", original_role).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        assignments(&pool, outside).await,
        [(primary_id, 1), (member_id, 0)]
    );
    assert_eq!(
        modify(&app, &root, "primary", successor_role).await.0,
        StatusCode::OK
    );
    assert_eq!(
        assignments(&pool, outside).await,
        [(primary_id, 0), (member_id, 1)]
    );
    assert_eq!(
        modify(&app, &root, "remove", original_role).await.0,
        StatusCode::OK
    );
    assert_eq!(assignments(&pool, outside).await, [(member_id, 1)]);
    assert_eq!(assignments(&pool, campus).await, [(helper_id, 1)]);
}

#[tokio::test]
async fn school_admin_creation_quota_counts_successful_submissions_per_user() {
    let (_directory, pool) = support::empty_sqlite().await;
    let first_id = support::create_user(&pool, "school-quota-first").await;
    let second_id = support::create_user(&pool, "school-quota-second").await;
    let campus = school(&pool, "Quota University").await;
    let outside = school(&pool, "Outside University").await;
    sqlx::query(
        "INSERT INTO core_schooladmin (created_at,school_id,user_id,\"primary\")
         VALUES (CURRENT_TIMESTAMP,$1,$2,TRUE),(CURRENT_TIMESTAMP,$1,$3,FALSE)",
    )
    .bind(campus)
    .bind(first_id)
    .bind(second_id)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool.clone());
    let (first, _) = Browser::signin_as(&app, "school-quota-first", false, "/").await;
    let (second, _) = Browser::signin_as(&app, "school-quota-second", false, "/").await;
    let path = format!("/core/school-admin/{campus}/debater/create/");
    let outside_id = outside.to_string();
    let submit = async |browser: &Browser, name: &str| {
        browser
            .submit(
                &app,
                &path,
                &[
                    ("first_name", name),
                    ("last_name", "Fixture"),
                    ("status", "1"),
                    ("first_season", "2026"),
                    ("latest_season", "2026"),
                    ("school", &outside_id),
                ],
            )
            .await
            .0
    };
    assert_eq!(submit(&first, "").await, StatusCode::OK);
    for name in ["Alex", "Blair", "Casey", "Drew", "Elliot"] {
        assert_eq!(submit(&first, name).await, StatusCode::FOUND, "{name}");
    }
    assert_eq!(submit(&first, "Finley").await, StatusCode::FORBIDDEN);
    assert_eq!(submit(&second, "Finley").await, StatusCode::FOUND);
    let saved: Vec<(String, i64)> = sqlx::query_as(
        "SELECT first_name,CAST(school_id AS BIGINT) FROM core_debater ORDER BY first_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(saved.len(), 6);
    assert!(saved.iter().all(|(_, school_id)| *school_id == campus));
    assert_eq!(saved.last().unwrap().0, "Finley");
}

async fn role_exists(pool: &AnyPool, id: i64) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_schooladmin WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
        == 1
}

async fn assignments(pool: &AnyPool, campus: i64) -> Vec<(i64, i64)> {
    sqlx::query_as(
        "SELECT CAST(user_id AS BIGINT),CAST(CASE WHEN \"primary\" THEN 1 ELSE 0 END AS BIGINT)
         FROM core_schooladmin WHERE school_id=$1 ORDER BY user_id",
    )
    .bind(campus)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn insert_role(
    pool: &AnyPool,
    user: i64,
    campus: i64,
    primary: bool,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO core_schooladmin (user_id,school_id,\"primary\",created_at)
         VALUES ($1,$2,$3,CURRENT_TIMESTAMP) RETURNING CAST(id AS BIGINT)",
    )
    .bind(user)
    .bind(campus)
    .bind(primary)
    .fetch_one(pool)
    .await
}

#[tokio::test]
async fn school_admin_roles_enforce_database_uniqueness_and_display_the_account_and_school() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let first = support::create_user(&pool, "campus-admin").await;
    let second = support::create_user(&pool, "campus-secondary").await;
    let campus = school(&pool, "Role Fixture University").await;
    let elsewhere = school(&pool, "Other Role University").await;

    let role = insert_role(&pool, first, campus, false).await.unwrap();
    let stored: (i64, i64, i64, String) = sqlx::query_as(
        "SELECT CAST(user_id AS BIGINT),CAST(school_id AS BIGINT),
                CAST(CASE WHEN \"primary\" THEN 1 ELSE 0 END AS BIGINT),CAST(created_at AS TEXT)
         FROM core_schooladmin WHERE id=$1",
    )
    .bind(role)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((stored.0, stored.1, stored.2), (first, campus, 0));
    assert!(chrono::NaiveDateTime::parse_from_str(&stored.3, "%Y-%m-%d %H:%M:%S").is_ok());

    let duplicate = insert_role(&pool, first, campus, false).await.unwrap_err();
    assert!(duplicate.as_database_error().unwrap().is_unique_violation());
    insert_role(&pool, first, elsewhere, true).await.unwrap();
    let second_role = insert_role(&pool, second, campus, true).await.unwrap();
    let duplicate_primary = sqlx::query("UPDATE core_schooladmin SET \"primary\"=TRUE WHERE id=$1")
        .bind(role)
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(
        duplicate_primary
            .as_database_error()
            .unwrap()
            .is_unique_violation()
    );
    assert!(role_exists(&pool, second_role).await);
    assert_eq!(assignments(&pool, campus).await, [(first, 0), (second, 1)]);
    assert_eq!(assignments(&pool, elsewhere).await, [(first, 1)]);

    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (status, _, listing) = admin.get(&app, "/admin/core/schooladmin/").await;
    assert_eq!(status, StatusCode::OK);
    let page = Html::parse_document(&listing);
    let label = Selector::parse("#result_list input.action-select[aria-label]").unwrap();
    let records: Vec<_> = page
        .select(&label)
        .map(|record| record.attr("aria-label").unwrap())
        .collect();
    for expected in [
        "campus-admin - Role Fixture University",
        "campus-admin - Other Role University",
        "campus-secondary - Role Fixture University",
    ] {
        assert!(
            records.iter().any(|record| record.contains(expected)),
            "{expected}: {records:?}"
        );
    }
}

fn roster_form<'a>(
    first: &'a str,
    last: &'a str,
    status: &'a str,
    first_season: &'a str,
    latest_season: &'a str,
    school: &'a str,
) -> [(&'static str, &'a str); 6] {
    [
        ("first_name", first),
        ("last_name", last),
        ("status", status),
        ("first_season", first_season),
        ("latest_season", latest_season),
        ("school", school),
    ]
}

async fn roster_record(pool: &AnyPool, debater: i64) -> (String, String, i64, String, String, i64) {
    sqlx::query_as(
        "SELECT first_name,last_name,CAST(status AS BIGINT),first_season,latest_season,CAST(school_id AS BIGINT)
         FROM core_debater WHERE id=$1",
    )
    .bind(debater).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn school_roster_routes_enforce_membership_and_preserve_school_and_season_bounds() {
    const DASHBOARD: &str = "/core/school-admin/";
    let (_directory, pool) = support::empty_sqlite().await;
    let root_user = support::create_staff(&pool).await;
    let member_id = support::create_user(&pool, "roster-member").await;
    support::create_user(&pool, "ordinary-user").await;
    let campus = school(&pool, "Managed University").await;
    let outside = school(&pool, "Outside University").await;
    let member_role = insert_role(&pool, member_id, campus, false).await.unwrap();
    let recent = profile(&pool, "Current Debater", campus, Some("2026")).await;
    let boundary = profile(&pool, "Boundary Debater", campus, Some("2020")).await;
    let archived = profile(&pool, "Archived Debater", campus, Some("2019")).await;
    let external = profile(&pool, "External Debater", outside, Some("2026")).await;
    let edit = format!("/core/school-admin/debater/{recent}/edit/");
    let outside_edit = format!("/core/school-admin/debater/{external}/edit/");
    let create = format!("/core/school-admin/{campus}/debater/create/");
    let outside_create = format!("/core/school-admin/{outside}/debater/create/");
    let app = support::router(pool.clone());
    let (member, _) = Browser::signin_as(&app, "roster-member", false, "/").await;
    let (ordinary, _) = Browser::signin_as(&app, "ordinary-user", false, "/").await;
    let (root, _) = Browser::signin(&app, false, "/").await;
    let guest = support::send(&app, "GET", DASHBOARD, &[], "").await;
    assert_eq!(guest.0, StatusCode::FOUND);
    assert!(
        guest.1[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/auth/login")
    );
    for path in [DASHBOARD, edit.as_str(), create.as_str()] {
        assert_eq!(
            ordinary.get(&app, path).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
        assert_eq!(
            root.get(&app, path).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }

    for (browser, shown) in [(&member, true), (&ordinary, false)] {
        let (status, _, home) = browser.get(&app, "/").await;
        assert_eq!(status, StatusCode::OK);
        let page = Html::parse_document(&home);
        let links = Selector::parse("nav a[href]").unwrap();
        assert_eq!(
            page.select(&links)
                .any(|link| link.attr("href") == Some(DASHBOARD)),
            shown
        );
    }
    let (status, _, dashboard) = member.get(&app, DASHBOARD).await;
    assert_eq!(status, StatusCode::OK);
    assert!(dashboard.contains("School Admin Dashboard"));
    let page = Html::parse_document(&dashboard);
    let links = Selector::parse("a[href]").unwrap();
    for (debater, visible) in [
        (recent, true),
        (boundary, true),
        (archived, false),
        (external, false),
    ] {
        let link = format!("/core/school-admin/debater/{debater}/edit/");
        assert_eq!(
            page.select(&links)
                .any(|anchor| anchor.attr("href") == Some(link.as_str())),
            visible
        );
        assert_eq!(
            member.get(&app, &link).await.0,
            if visible {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            }
        );
    }
    assert_eq!(member.get(&app, &create).await.0, StatusCode::OK);
    assert_eq!(
        member.get(&app, &outside_create).await.0,
        StatusCode::FORBIDDEN
    );

    let outside_id = outside.to_string();
    let payload = roster_form("Requested", "Change", "1", "2024", "2026", &outside_id);
    let before = roster_record(&pool, recent).await;
    let external_before = roster_record(&pool, external).await;
    for (browser, path, status) in [
        (&ordinary, edit.as_str(), StatusCode::FORBIDDEN),
        (&ordinary, create.as_str(), StatusCode::FORBIDDEN),
        (&member, outside_edit.as_str(), StatusCode::NOT_FOUND),
        (&member, outside_create.as_str(), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(
            browser.submit(&app, path, &payload).await.0,
            status,
            "{path}"
        );
    }
    assert_eq!(roster_record(&pool, recent).await, before);
    assert_eq!(roster_record(&pool, external).await, external_before);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_debater")
            .fetch_one(&pool)
            .await
            .unwrap(),
        4
    );

    let renamed = roster_form("Updated", "Name", "0", "2024", "2026", &outside_id);
    assert_eq!(
        member.submit(&app, &edit, &renamed).await.0,
        StatusCode::FOUND
    );
    assert_eq!(
        roster_record(&pool, recent).await,
        (
            "Updated".into(),
            "Name".into(),
            0,
            "2024".into(),
            "2026".into(),
            campus
        )
    );
    let varsity = roster_form("Updated", "Name", "1", "2024", "2026", &outside_id);
    assert_eq!(
        member.submit(&app, &edit, &varsity).await.0,
        StatusCode::FOUND
    );
    let valid = roster_record(&pool, recent).await;
    assert_eq!(
        valid,
        (
            "Updated".into(),
            "Name".into(),
            1,
            "2024".into(),
            "2026".into(),
            campus
        )
    );
    for (first, latest, error) in [
        ("2018", "2019", "Select a valid choice."),
        (
            "2025",
            "2024",
            "First season cannot be after latest season.",
        ),
    ] {
        let invalid = roster_form("Rejected", "Change", "0", first, latest, &outside_id);
        let (status, _, markup) = member.submit(&app, &edit, &invalid).await;
        assert_eq!(status, StatusCode::OK);
        assert!(markup.contains(error), "{error}");
        assert_eq!(roster_record(&pool, recent).await, valid);
    }

    let namesake = profile(&pool, "New Debater", campus, Some("1999")).await;
    sqlx::query("UPDATE core_debater SET recovered=TRUE WHERE id=$1")
        .bind(namesake)
        .execute(&pool)
        .await
        .unwrap();
    let new = roster_form("New", "Debater", "1", "2026", "2026", &outside_id);
    let created = member.submit(&app, &create, &new).await;
    assert_eq!(created.0, StatusCode::FOUND);
    assert_eq!(created.1[header::LOCATION], DASHBOARD);
    let duplicate = member.submit(&app, &create, &new).await;
    assert_eq!(duplicate.0, StatusCode::OK);
    assert!(
        duplicate
            .2
            .contains("A debater with this name already exists at this school.")
    );
    let new_schools: Vec<i64> = sqlx::query_scalar("SELECT CAST(school_id AS BIGINT) FROM core_debater WHERE first_name='New' AND last_name='Debater' AND NOT recovered")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(new_schools, [campus]);

    insert_role(&pool, root_user, campus, false).await.unwrap();
    assert_eq!(root.get(&app, DASHBOARD).await.0, StatusCode::OK);
    assert_eq!(root.get(&app, &edit).await.0, StatusCode::OK);
    assert_eq!(root.get(&app, &outside_edit).await.0, StatusCode::NOT_FOUND);
    insert_role(&pool, root_user, outside, false).await.unwrap();
    assert_eq!(root.get(&app, &outside_edit).await.0, StatusCode::OK);

    sqlx::query("DELETE FROM core_schooladmin WHERE id=$1")
        .bind(member_role)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(member.get(&app, &edit).await.0, StatusCode::FORBIDDEN);
    insert_role(&pool, member_id, outside, false).await.unwrap();
    assert_eq!(member.get(&app, &edit).await.0, StatusCode::NOT_FOUND);
    assert_eq!(member.get(&app, &outside_edit).await.0, StatusCode::OK);

    sqlx::query("UPDATE core_user SET is_active=FALSE WHERE id=$1")
        .bind(member_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(member.get(&app, &outside_edit).await.0, StatusCode::FOUND);
    let (_, headers, _) = support::send(&app, "GET", "/auth/login/", &[], "").await;
    let (token, _) = support::cookie(&headers, "csrftoken").unwrap();
    let guest = Browser {
        cookie: format!("csrftoken={token}"),
        csrf: token.to_owned(),
    };
    let declined = guest
        .submit(
            &app,
            "/auth/login/",
            &[
                ("username", "roster-member"),
                ("password", "password"),
                ("next", DASHBOARD),
            ],
        )
        .await;
    assert_eq!(declined.0, StatusCode::OK);
    assert!(
        declined
            .2
            .contains("Please enter a correct username and password")
    );
    assert!(support::cookie(&declined.1, "sessionid").is_none());
}
