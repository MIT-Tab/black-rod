use axum::{Router, http::StatusCode};
use serde_json::Value;

use super::people::{profile, school};
use crate::support::{self, Browser};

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
    profile(&pool, "Coverage OldDebater", campus, Some("2018")).await;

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
        modify(&app, &root, "remove", primary_role).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        modify(&app, &primary, "remove", primary_role).await.0,
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        modify(&app, &member, "remove", member_role).await.0,
        StatusCode::OK
    );
    assert_eq!(member.get(&app, dashboard).await.0, StatusCode::FORBIDDEN);
    let (status, transferred) = modify(&app, &primary, "primary", helper_role).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(transferred["primary_admin_id"], helper_role);
    assert_eq!(transferred["demoted_admin_id"], primary_role);
    assert_eq!(
        modify(&app, &primary, "remove", primary_role).await.0,
        StatusCode::OK
    );
    assert_eq!(primary.get(&app, dashboard).await.0, StatusCode::FORBIDDEN);

    let remaining: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT CAST(user_id AS BIGINT), CAST(CASE WHEN \"primary\" THEN 1 ELSE 0 END AS BIGINT)
         FROM core_schooladmin WHERE school_id=$1",
    )
    .bind(campus)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, [(helper_id, 1)]);
}
