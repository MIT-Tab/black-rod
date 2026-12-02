use axum::http::{StatusCode, header};
use scraper::{Html, Selector};
use sqlx::AnyPool;

use crate::support::{self, Browser};

async fn school_id(pool: &AnyPool, name: &str) -> Option<i64> {
    sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_school WHERE name=$1")
        .bind(name)
        .fetch_optional(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn school_admin_validates_changes_and_previews_cascades_before_deleting() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let actor = support::create_staff(&pool).await;
    let app = support::router(pool.clone());
    let add = "/admin/core/school/add/";
    let anonymous = support::send(&app, "GET", add, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::FOUND);
    assert!(
        anonymous.1[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/admin/login/")
    );
    let (admin, _) = Browser::signin(&app, false, "/admin/").await;

    let form = admin.get(&app, add).await;
    assert_eq!(form.0, StatusCode::OK);
    let markup = Html::parse_document(&form.2);
    for name in ["name", "short_name", "included_in_oty"] {
        let field = Selector::parse(&format!("input[name='{name}']")).unwrap();
        assert!(markup.select(&field).next().is_some(), "missing {name}");
    }
    let name = "Coverage Cypress Academy";
    let invalid = admin.submit(&app, add, &[("name", name)]).await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(invalid.2.contains("This field is required."));
    assert_eq!(school_id(&pool, name).await, None);

    let form_fields = [
        ("name", name),
        ("short_name", "Coverage Cypress"),
        ("included_in_oty", "on"),
        ("_continue", "Save and continue editing"),
    ];
    let created = admin.submit(&app, add, &form_fields).await;
    assert_eq!(created.0, StatusCode::FOUND);
    let id = school_id(&pool, name).await.unwrap();
    let record = format!("/admin/core/school/{id}/");
    let change = format!("{record}change/");
    assert_eq!(created.1[header::LOCATION], change);

    let list = admin
        .get(&app, "/admin/core/school/?q=cypress+academy")
        .await;
    assert_eq!(list.0, StatusCode::OK);
    let markup = Html::parse_document(&list.2);
    let rows = Selector::parse("#result_list tbody tr").unwrap();
    let links = Selector::parse("a[href]").unwrap();
    assert!(markup.select(&rows).any(|row| {
        row.text().any(|label| label == name)
            && row.select(&links).any(|link| {
                link.attr("href")
                    .is_some_and(|href| href.starts_with(&change))
            })
    }));
    let missing = admin
        .get(&app, "/admin/core/school/?q=unmatchedcoveragefixture")
        .await;
    assert_eq!(missing.0, StatusCode::OK);
    assert!(
        Html::parse_document(&missing.2)
            .select(&rows)
            .next()
            .is_none()
    );
    assert_eq!(admin.get(&app, &change).await.0, StatusCode::OK);
    let renamed = "Coverage Revised Academy";
    let edit = admin
        .submit(
            &app,
            &change,
            &[("name", renamed), ("short_name", "Coverage Revised")],
        )
        .await;
    assert_eq!(edit.0, StatusCode::FOUND);
    assert_eq!(school_id(&pool, renamed).await, Some(id));
    let included: i64 = sqlx::query_scalar(
        "SELECT CAST(CASE WHEN included_in_oty THEN 1 ELSE 0 END AS BIGINT) FROM core_school WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(included, 0);

    let history = admin.get(&app, &format!("{record}history/")).await;
    assert_eq!(history.0, StatusCode::OK);
    assert!(
        history.2.contains("Added.") && history.2.contains("Changed"),
        "missing changes"
    );
    let lookup = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_schoollookup (server_name,school_id) VALUES ('Coverage lookup fixture',$1)
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let deletion = format!("{record}delete/");
    let preview = admin.get(&app, &deletion).await;
    assert_eq!(preview.0, StatusCode::OK);
    assert!(preview.2.contains(renamed) && preview.2.contains("School lookups: 1"));
    let markup = Html::parse_document(&preview.2);
    let entries = Selector::parse("#deleted-objects a[href]").unwrap();
    let related = format!("/admin/core/schoollookup/{lookup}/change/");
    assert!(
        markup
            .select(&entries)
            .any(|link| link.attr("href") == Some(&related))
    );
    assert_eq!(school_id(&pool, renamed).await, Some(id));
    assert_eq!(
        admin.submit(&app, &deletion, &[("post", "yes")]).await.0,
        StatusCode::FOUND
    );
    assert_eq!(school_id(&pool, renamed).await, None);
    let lookups: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM core_schoollookup WHERE id=$1")
        .bind(lookup)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(lookups, 0);
    let actions: Vec<i64> = sqlx::query_scalar(
        "SELECT CAST(action_flag AS BIGINT) FROM django_admin_log l
         JOIN django_content_type c ON l.content_type_id=c.id
         WHERE c.app_label='core' AND c.model='school' AND l.user_id=$1 AND l.object_id=$2
         ORDER BY l.id",
    )
    .bind(actor)
    .bind(id.to_string())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(actions, [1, 2, 3]);
}

#[tokio::test]
async fn model_permissions_allow_staff_to_read_schools_and_prevent_mutation() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let superuser = support::create_staff(&pool).await;
    let reader = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
          is_active,is_staff,is_superuser,can_view_private_videos)
         SELECT 'coverage-reader',password,'reader@example.invalid','','',CURRENT_TIMESTAMP,
          TRUE,TRUE,FALSE,FALSE FROM core_user WHERE id=$1 RETURNING CAST(id AS BIGINT)",
    )
    .bind(superuser)
    .fetch_one(&pool)
    .await
    .unwrap();
    let school: i64 = sqlx::query_scalar(
        "SELECT CAST(id AS BIGINT) FROM core_school WHERE NOT temporary ORDER BY id LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let granted = sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
         SELECT $1,p.id FROM auth_permission p JOIN django_content_type c ON p.content_type_id=c.id
         WHERE c.app_label='core' AND c.model='school' AND p.codename='view_school'",
    )
    .bind(reader)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(granted.rows_affected(), 1);

    let app = support::router(pool.clone());
    let (staff, _) = Browser::signin_as(&app, "coverage-reader", false, "/admin/").await;
    let dashboard = staff.get(&app, "/admin/").await;
    assert_eq!(dashboard.0, StatusCode::OK);
    let markup = Html::parse_document(&dashboard.2);
    let schools = Selector::parse("a[href='/admin/core/school/']").unwrap();
    let debaters = Selector::parse("a[href='/admin/core/debater/']").unwrap();
    assert!(markup.select(&schools).next().is_some());
    assert!(markup.select(&debaters).next().is_none());

    let change = format!("/admin/core/school/{school}/change/");
    let read_only = staff.get(&app, &change).await;
    assert_eq!(read_only.0, StatusCode::OK);
    let markup = Html::parse_document(&read_only.2);
    let save = Selector::parse("input[name='_save']").unwrap();
    assert!(markup.select(&save).next().is_none());
    let attempted = "Coverage Forbidden Rename";
    assert_eq!(
        staff.submit(&app, &change, &[("name", attempted)]).await.0,
        StatusCode::FORBIDDEN
    );
    for url in [
        "/admin/core/school/add/".to_owned(),
        format!("/admin/core/school/{school}/delete/"),
        "/admin/core/debater/".to_owned(),
    ] {
        assert_eq!(
            staff.get(&app, &url).await.0,
            StatusCode::FORBIDDEN,
            "{url}"
        );
    }
    assert_eq!(school_id(&pool, attempted).await, None);
}

#[tokio::test]
async fn debater_admin_updates_grid_visibility_across_linked_names() {
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/admin/").await;
    let group: i64 = sqlx::query_scalar(
        "INSERT INTO core_debateraliasgroup (label) VALUES ('Coverage Grid Person')
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let group_value = group.to_string();
    let add = "/admin/core/debater/add/";
    for first in ["CoverageHidden", "CoverageLinked"] {
        let response = admin
            .submit(
                &app,
                add,
                &[
                    ("first_name", first),
                    ("last_name", "GridFixture"),
                    ("status", "1"),
                    ("alias_group", &group_value),
                ],
            )
            .await;
        assert_eq!(response.0, StatusCode::FOUND);
    }
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT CAST(id AS BIGINT) FROM core_debater WHERE alias_group_id=$1 ORDER BY id",
    )
    .bind(group)
    .fetch_all(&pool)
    .await
    .unwrap();
    let [hidden, linked]: [i64; 2] = ids.try_into().unwrap();
    let first = format!("/admin/core/debater/{hidden}/change/");
    let second = format!("/admin/core/debater/{linked}/change/");
    let set = admin
        .submit(
            &app,
            &first,
            &[
                ("first_name", "CoverageHidden"),
                ("last_name", "GridFixture"),
                ("status", "1"),
                ("alias_group", &group_value),
                ("immaculate_hidden", "on"),
            ],
        )
        .await;
    assert_eq!(set.0, StatusCode::FOUND);

    let other_form = admin.get(&app, &second).await;
    assert_eq!(other_form.0, StatusCode::OK);
    let markup = Html::parse_document(&other_form.2);
    let checked = Selector::parse("input[name='immaculate_hidden'][checked]").unwrap();
    assert!(markup.select(&checked).next().is_some());
    let lookup_widget = admin
        .get(&app, "/admin/core/immaculategridhiddendebater/add/")
        .await;
    assert_eq!(lookup_widget.0, StatusCode::OK);
    let markup = Html::parse_document(&lookup_widget.2);
    let raw_id = Selector::parse("input[name='debater'].vForeignKeyRawIdAdminField").unwrap();
    assert!(markup.select(&raw_id).next().is_some());

    let cleared = admin
        .submit(
            &app,
            &second,
            &[
                ("first_name", "CoverageLinked"),
                ("last_name", "GridFixture"),
                ("status", "1"),
                ("alias_group", &group_value),
            ],
        )
        .await;
    assert_eq!(cleared.0, StatusCode::FOUND);
    let still_hidden: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM core_immaculategridhiddendebater h
         JOIN core_debater d ON d.id=h.debater_id WHERE d.alias_group_id=$1",
    )
    .bind(group)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(still_hidden, 0);
}
