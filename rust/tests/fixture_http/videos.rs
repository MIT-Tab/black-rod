use axum::http::{StatusCode, header};
use scraper::{Html, Selector};

use crate::support::{self, Browser, profile, school};

#[tokio::test]
async fn video_forms_and_public_directory_enforce_visibility_and_filters() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let staff = support::create_staff(&pool).await;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
          is_active,is_staff,is_superuser,can_view_private_videos)
         SELECT 'coverage-video-viewer',password,'video@example.invalid','','',CURRENT_TIMESTAMP,
                TRUE,FALSE,FALSE,FALSE FROM core_user WHERE id=$1 RETURNING CAST(id AS BIGINT)",
    )
    .bind(staff)
    .fetch_one(&pool)
    .await
    .unwrap();
    let campus = school(&pool, "Coverage Video School").await;
    let tournament = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_tournament (name,manual_name,short_name,host_id,date,season,num_rounds,
         num_teams,num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
         qual_type,autoqual_bar,name_suffix,online_qual_points)
         VALUES ('Coverage Video Invitational','Coverage Video Invitational','Coverage',$1,
         '2025-10-12','2025',5,32,0,64,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(campus)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut participants = Vec::new();
    for (role, name) in [
        ("pm", "Coverage Prime"),
        ("mg", "Coverage Government"),
        ("lo", "Coverage Opposition"),
        ("mo", "Coverage Member"),
    ] {
        participants.push((
            role,
            profile(&pool, name, campus, Some("2025")).await.to_string(),
        ));
    }
    let event = tournament.to_string();
    let mut fields: Vec<_> = participants
        .iter()
        .map(|(role, id)| (*role, id.as_str()))
        .collect();
    fields.push(("tournament", &event));

    let app = support::router(pool.clone());
    let (editor, _) = Browser::signin(&app, false, "/").await;
    let (viewer, _) = Browser::signin_as(&app, "coverage-video-viewer", false, "/").await;
    let create = "/core/videos/create";
    assert_eq!(editor.get(&app, create).await.0, StatusCode::OK);
    assert_eq!(viewer.get(&app, create).await.0, StatusCode::FORBIDDEN);
    let invalid = editor.submit(&app, create, &[("round", "99")]).await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(
        invalid.2.contains("This field is required.")
            && invalid.2.contains("Select a valid choice.")
    );

    let mut public = fields.clone();
    public.extend([
        ("round", "1"),
        ("permissions", "0"),
        ("link", "https://www.youtube.com/watch?v=coverage-fixture"),
        ("case", "Sample public motion"),
        ("description", "Coverage public round"),
        ("tags", "coveragefixture"),
    ]);
    let created = editor.submit(&app, create, &public).await;
    assert_eq!(created.0, StatusCode::FOUND);
    let public_path = created.1[header::LOCATION].to_str().unwrap();
    let video_id = public_path
        .rsplit('/')
        .next()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    let stored: (i64, i64, i64, i64, i64, i64, i64, String, String) = sqlx::query_as(
        "SELECT CAST(tournament_id AS BIGINT),CAST(pm_id AS BIGINT),CAST(mg_id AS BIGINT),CAST(lo_id AS BIGINT),CAST(mo_id AS BIGINT),
          CAST(round AS BIGINT),CAST(permissions AS BIGINT),link,description FROM core_video WHERE id=$1",
    ).bind(video_id).fetch_one(&pool).await.unwrap();
    assert_eq!(stored.0, tournament);
    let roster: Vec<i64> = participants
        .iter()
        .map(|(_, id)| id.parse().unwrap())
        .collect();
    assert_eq!([stored.1, stored.2, stored.3, stored.4], roster.as_slice());
    assert_eq!((stored.5, stored.6), (1, 0));
    assert_eq!(stored.7, "https://www.youtube.com/watch?v=coverage-fixture");
    assert_eq!(stored.8, "Coverage public round");
    let (status, _, listing) = editor
        .get(&app, "/admin/core/video/?q=Coverage+Video+Invitational")
        .await;
    assert_eq!(status, StatusCode::OK);
    let mark = Selector::parse(&format!(
        "#result_list input.action-select[value='{video_id}']"
    ))
    .unwrap();
    let page = Html::parse_document(&listing);
    let label = page
        .select(&mark)
        .next()
        .unwrap()
        .attr("aria-label")
        .unwrap();
    assert!(
        label.contains("Coverage Video Invitational / 2025-26 / 1"),
        "{label}"
    );
    let opened = support::send(&app, "GET", public_path, &[], "").await;
    assert_eq!(opened.0, StatusCode::OK);
    assert_eq!(opened.1[header::VARY], "Cookie");
    assert!(
        opened.2.contains("Sample public motion") && opened.2.contains("Coverage public round")
    );
    let html = Html::parse_document(&opened.2);
    let player =
        Selector::parse("iframe[src='https://www.youtube.com/embed/coverage-fixture']").unwrap();
    assert!(html.select(&player).next().is_some());

    let mut private = fields.clone();
    private.extend([
        ("round", "2"),
        ("permissions", "1"),
        ("link", "https://vimeo.com/8675309"),
        ("password", "coverage-fixture-password"),
        ("case", "Sample restricted motion"),
        ("tags", "coveragefixture"),
    ]);
    let created = editor.submit(&app, create, &private).await;
    assert_eq!(created.0, StatusCode::FOUND);
    let private_path = created.1[header::LOCATION].to_str().unwrap();
    let anonymous = support::send(&app, "GET", private_path, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::FOUND);
    assert!(!anonymous.2.contains("coverage-fixture-password"));
    assert_eq!(
        viewer.get(&app, private_path).await.0,
        StatusCode::FORBIDDEN
    );

    let list = support::send(
        &app,
        "GET",
        "/core/videos/?tags=coveragefixture&round=1",
        &[],
        "",
    )
    .await;
    assert_eq!(list.0, StatusCode::OK);
    let html = Html::parse_document(&list.2);
    let all_links = Selector::parse("a[href]").unwrap();
    assert!(
        html.select(&all_links)
            .any(|link| link.attr("href") == Some(public_path))
    );
    assert!(
        !html
            .select(&all_links)
            .any(|link| link.attr("href") == Some(private_path))
    );

    let open_filter = "/core/videos/random?tags=coveragefixture&round=1";
    let selected = support::send(&app, "GET", open_filter, &[], "").await;
    assert_eq!(selected.0, StatusCode::FOUND);
    assert_eq!(selected.1[header::LOCATION], public_path);
    let restricted_filter = "/core/videos/random?tags=coveragefixture&round=2";
    let empty = support::send(&app, "GET", restricted_filter, &[], "").await;
    assert_eq!(empty.0, StatusCode::FOUND);
    assert_eq!(
        empty.1[header::LOCATION],
        "/core/videos/?tags=coveragefixture&round=2"
    );
    sqlx::query("UPDATE core_user SET can_view_private_videos=TRUE WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let allowed = viewer.get(&app, private_path).await;
    assert_eq!(allowed.0, StatusCode::OK);
    assert!(allowed.2.contains("coverage-fixture-password"));
    assert!(allowed.2.contains("Sample restricted motion"));
    assert!(
        Html::parse_document(&allowed.2)
            .select(&Selector::parse("iframe").unwrap())
            .next()
            .is_none()
    );
    assert_eq!(
        viewer.get(&app, restricted_filter).await.1[header::LOCATION],
        private_path
    );

    let edit_path = format!("{private_path}/edit");
    assert_eq!(editor.get(&app, &edit_path).await.0, StatusCode::OK);
    fields.extend([
        ("round", "2"),
        ("permissions", "2"),
        ("link", "https://vimeo.com/8675309"),
        ("case", "Updated restricted motion"),
        ("tags", "coverageupdated"),
    ]);
    assert_eq!(
        editor.submit(&app, &edit_path, &fields).await.0,
        StatusCode::FOUND
    );
    assert_eq!(
        viewer.get(&app, private_path).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        support::send(&app, "GET", private_path, &[], "").await.0,
        StatusCode::FOUND
    );
    let moved = editor.get(&app, private_path).await;
    assert_eq!(moved.0, StatusCode::OK);
    assert!(moved.2.contains("Updated restricted motion"));
    assert!(moved.2.contains("coverageupdated") && !moved.2.contains("coveragefixture"));
    sqlx::query("UPDATE core_user SET can_view_private_videos=FALSE WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let granted = sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
         SELECT $1,p.id FROM auth_permission p JOIN django_content_type t ON t.id=p.content_type_id
         WHERE t.app_label='core' AND p.codename='view_video'",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(granted.rows_affected(), 1);
    let with_permission = viewer.get(&app, private_path).await;
    assert_eq!(with_permission.0, StatusCode::OK);
    assert!(with_permission.2.contains("Updated restricted motion"));

    let delete_path = format!("{private_path}/delete");
    assert_eq!(editor.get(&app, &delete_path).await.0, StatusCode::OK);
    assert_eq!(editor.get(&app, private_path).await.0, StatusCode::OK);
    let deleted = editor.submit(&app, &delete_path, &[]).await;
    assert_eq!(deleted.0, StatusCode::FOUND);
    assert_eq!(deleted.1[header::LOCATION], "/core/videos/");
    assert_eq!(
        editor.get(&app, private_path).await.0,
        StatusCode::NOT_FOUND
    );
}
