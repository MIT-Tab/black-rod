use axum::http::{StatusCode, header};
use scraper::{Html, Selector};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

async fn school_id(pool: &AnyPool, name: &str) -> Option<i64> {
    sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM core_school WHERE name=$1")
        .bind(name)
        .fetch_optional(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn result_visibility_edits_require_change_permission_and_a_team_member() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let viewer = support::create_user(&pool, "results-viewer").await;
    support::create_user(&pool, "ordinary-viewer").await;
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(viewer)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
        SELECT $1,id FROM auth_permission WHERE codename='view_teamresult'",
    )
    .bind(viewer)
    .execute(&pool)
    .await
    .unwrap();
    let campus = school(&pool, "Visibility University").await;
    let first = profile(&pool, "Casey Member", campus, Some("2025")).await;
    let second = profile(&pool, "Morgan Member", campus, Some("2025")).await;
    let outsider = profile(&pool, "Unrelated Entrant", campus, Some("2025")).await;
    let event = tournament(&pool, "Visibility Open", campus).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Visible Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2)")
        .bind(first)
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    let award = sqlx::query_scalar::<_, i64>("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES ($1,1,1,1,TRUE,FALSE) RETURNING CAST(id AS BIGINT)").bind(event).fetch_one(&pool).await.unwrap();
    let speaker = sqlx::query_scalar::<_, i64>("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,1,FALSE,TRUE,FALSE) RETURNING CAST(id AS BIGINT)").bind(event).bind(first).fetch_one(&pool).await.unwrap();
    let app = support::router(pool.clone());
    let path = format!("/admin/core/teamresult/{award}/change/");
    let event_id = event.to_string();
    let first_id = first.to_string();
    let fields = [
        ("team", "1"),
        ("tournament", event_id.as_str()),
        ("type_of_place", "1"),
        ("place", "1"),
        ("counts_for_points", "on"),
        ("_save", "Save"),
    ];
    let edit = async |browser: &Browser, hidden: Option<&str>| {
        let mut input = fields.to_vec();
        input.extend(hidden.into_iter().map(|id| ("hidden_from_debaters", id)));
        browser.submit(&app, &path, &input).await
    };
    let stored = || {
        sqlx::query_scalar::<_, i64>("SELECT CAST(debater_id AS BIGINT) FROM core_teamresult_hidden_from_debaters WHERE teamresult_id=$1 ORDER BY debater_id")
        .bind(award).fetch_all(&pool)
    };
    let (regular, _) = Browser::signin_as(&app, "ordinary-viewer", false, "/").await;
    assert_eq!(edit(&regular, Some(&first_id)).await.0, StatusCode::FOUND);
    let (read_only, _) = Browser::signin_as(&app, "results-viewer", false, "/").await;
    assert_eq!(read_only.get(&app, &path).await.0, StatusCode::OK);
    assert_eq!(
        edit(&read_only, Some(&first_id)).await.0,
        StatusCode::FORBIDDEN
    );
    assert!(stored().await.unwrap().is_empty());

    let (admin, _) = Browser::signin(&app, false, "/").await;
    let form = admin.get(&app, &path).await;
    assert_eq!(form.0, StatusCode::OK);
    assert!(form.2.contains("Casey Member") && form.2.contains("Morgan Member"));
    assert!(!form.2.contains("Unrelated Entrant"));
    let invalid = edit(&admin, Some(&outsider.to_string())).await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(invalid.2.contains("is not one of the available choices"));
    assert!(stored().await.unwrap().is_empty());
    for hidden in [Some(first), Some(second), None] {
        let input = hidden.map(|id| id.to_string());
        assert_eq!(edit(&admin, input.as_deref()).await.0, StatusCode::FOUND);
        assert_eq!(
            stored().await.unwrap(),
            hidden.into_iter().collect::<Vec<_>>()
        );
    }

    let path = format!("/admin/core/speakerresult/{speaker}/change/");
    for hidden in [true, false] {
        let mut input = vec![
            ("debater", first_id.as_str()),
            ("tournament", event_id.as_str()),
            ("type_of_place", "1"),
            ("place", "1"),
            ("counts_for_points", "on"),
        ];
        if hidden {
            input.push(("hidden_from_profile", "on"));
        }
        assert_eq!(admin.submit(&app, &path, &input).await.0, StatusCode::FOUND);
        let actual = sqlx::query_scalar::<_, i64>(
            "SELECT CAST(hidden_from_profile AS BIGINT) FROM core_speakerresult WHERE id=$1",
        )
        .bind(speaker)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(actual, i64::from(hidden));
    }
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

    let (status, _, public_form) = admin.get(&app, "/core/schools/create").await;
    assert_eq!(status, StatusCode::OK);
    let checked = Selector::parse("input[name=included_in_oty][checked]").unwrap();
    assert!(
        Html::parse_document(&public_form)
            .select(&checked)
            .next()
            .is_some()
    );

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
    let stored: (String, i64) =
        sqlx::query_as("SELECT name,CAST(included_in_oty AS BIGINT) FROM core_school WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, (name.into(), 1));
    let repeated = admin
        .submit(&app, "/core/schools/create", &form_fields)
        .await;
    assert_eq!(repeated.0, StatusCode::OK);
    assert!(repeated.2.contains("School with this Name already exists."));
    let duplicate = sqlx::query("INSERT INTO core_school (name,short_name,included_in_oty,temporary,synthetic) VALUES ($1,'',TRUE,FALSE,FALSE)")
        .bind(name).execute(&pool).await.unwrap_err();
    assert!(duplicate.as_database_error().unwrap().is_unique_violation());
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
        "INSERT INTO core_schoollookup (server_name,school_id) VALUES ('campus.example.invalid',$1)
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let affiliated = profile(&pool, "Fixture Affiliate", id, Some("2025")).await;
    let hosted = tournament(&pool, "Fixture Hosted Open", id).await;
    let other = school(&pool, "Coverage Alternate School").await;
    for (included, expected) in [(true, other), (false, id)] {
        let selected: Vec<i64> = sqlx::query_scalar(
            "SELECT CAST(id AS BIGINT) FROM core_school WHERE included_in_oty=$1 AND id IN ($2,$3)",
        )
        .bind(included)
        .bind(id)
        .bind(other)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(selected, [expected]);
    }
    let duplicate_lookup = sqlx::query("INSERT INTO core_schoollookup (server_name,school_id) VALUES ('campus.example.invalid',$1)")
        .bind(other).execute(&pool).await.unwrap_err();
    assert!(
        duplicate_lookup
            .as_database_error()
            .unwrap()
            .is_unique_violation()
    );
    let related_records = async || {
        sqlx::query_as::<_, (Option<i64>, Option<i64>, Option<i64>)>(
            "SELECT (SELECT CAST(school_id AS BIGINT) FROM core_debater WHERE id=$1),
                    (SELECT CAST(host_id AS BIGINT) FROM core_tournament WHERE id=$2),
                    (SELECT CAST(school_id AS BIGINT) FROM core_schoollookup WHERE id=$3 AND server_name='campus.example.invalid')",
        ).bind(affiliated).bind(hosted).bind(lookup).fetch_one(&pool).await.unwrap()
    };
    assert_eq!(related_records().await, (Some(id), Some(id), Some(id)));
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
    assert_eq!(related_records().await, (Some(id), Some(id), Some(id)));
    assert_eq!(
        admin.submit(&app, &deletion, &[("post", "yes")]).await.0,
        StatusCode::FOUND
    );
    assert_eq!(school_id(&pool, renamed).await, None);
    assert_eq!(related_records().await, (None, None, None));
    let retained: (String, String) = sqlx::query_as(
        "SELECT d.first_name,t.name FROM core_debater d CROSS JOIN core_tournament t WHERE d.id=$1 AND t.id=$2",
    ).bind(affiliated).bind(hosted).fetch_one(&pool).await.unwrap();
    assert_eq!(retained, ("Fixture".into(), "Fixture Hosted Open".into()));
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

#[tokio::test]
async fn site_setting_forms_write_read_and_update_one_record_per_key() {
    const LIST: &str = "/admin/core/sitesetting/";
    const ADD: &str = "/admin/core/sitesetting/add/";
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/admin/").await;
    let key = "fixture-display-setting";
    let read = async || {
        sqlx::query_as::<_, (i64, String)>(
            "SELECT CAST(id AS BIGINT),value FROM core_sitesetting WHERE key=$1",
        )
        .bind(key)
        .fetch_optional(&pool)
        .await
        .unwrap()
    };
    assert!(read().await.is_none());
    let saved = admin
        .submit(
            &app,
            ADD,
            &[
                ("key", key),
                ("value", "initial value"),
                ("_continue", "Save and continue editing"),
            ],
        )
        .await;
    assert_eq!(saved.0, StatusCode::FOUND, "{}", saved.2);
    let (id, value) = read().await.unwrap();
    assert_eq!(value, "initial value");
    let change = format!("{LIST}{id}/change/");
    assert_eq!(saved.1[header::LOCATION], change);
    let fields = [("key", key), ("value", "revised value")];
    let duplicate = admin.submit(&app, ADD, &fields).await;
    assert_eq!(duplicate.0, StatusCode::OK);
    assert!(duplicate.2.contains("already exists"));
    assert_eq!(read().await, Some((id, "initial value".into())));
    assert_eq!(
        admin.submit(&app, &change, &fields).await.0,
        StatusCode::FOUND
    );
    assert_eq!(read().await, Some((id, "revised value".into())));

    let (status, _, listing) = admin.get(&app, LIST).await;
    assert_eq!(status, StatusCode::OK);
    let page = Html::parse_document(&listing);
    let labels = Selector::parse("#result_list input.action-select[aria-label]").unwrap();
    assert!(page.select(&labels).any(|field| {
        field
            .attr("aria-label")
            .unwrap()
            .ends_with("fixture-display-setting: revised value")
    }));
    let (status, _, form) = admin.get(&app, &change).await;
    assert_eq!(status, StatusCode::OK);
    let values = Selector::parse("input[name=value][value='revised value']").unwrap();
    assert!(Html::parse_document(&form).select(&values).next().is_some());
}
