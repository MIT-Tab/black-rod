use std::collections::BTreeMap;

use axum::http::{StatusCode, header};
use scraper::{Html, Selector};
use serde_json::Value;
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

async fn grant(pool: &AnyPool, user: i64, permissions: [&str; 2]) {
    sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
        SELECT $1,id FROM auth_permission WHERE codename IN ($2,$3)",
    )
    .bind(user)
    .bind(permissions[0])
    .bind(permissions[1])
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn standings_pages_use_the_selected_season_tab_and_online_qualification_rules() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Online Standings University").await;
    let qualified = profile(&pool, "At Threshold", campus, Some("2020")).await;
    let below = profile(&pool, "Below Threshold", campus, Some("2020")).await;
    let event = tournament(&pool, "Marker Invitational", campus).await;
    sqlx::query(
        "INSERT INTO core_onlinequal (season,place,points,tied,marker_one,marker_two,
                 marker_three,marker_four,marker_five,marker_six,debater_id)
                 VALUES ('2020',1,10,FALSE,0,0,0,0,0,0,$1),('2020',2,9.5,FALSE,0,0,0,0,0,0,$2)",
    )
    .bind(qualified)
    .bind(below)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_soty (season,place,points,tied,marker_one,marker_two,marker_three,
                 marker_four,marker_five,marker_six,debater_id,tournament_one_id)
                 VALUES ('2020',2,7.25,TRUE,7.25,0,0,0,0,0,$1,$3),
                        ('2020',3,2,FALSE,0,0,0,0,0,0,$2,NULL)",
    )
    .bind(qualified)
    .bind(below)
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool);
    let get = async |path: &str| {
        let (status, _, markup) = support::send(&app, "GET", path, &[], "").await;
        assert_eq!(status, StatusCode::OK, "{path}");
        Html::parse_document(&markup)
    };
    let selector = |pattern| Selector::parse(pattern).unwrap();
    let online = get("/?season=2020&default=coty").await;
    assert!(
        online
            .select(&selector("#coty_button.active"))
            .next()
            .is_some()
    );
    assert!(
        online
            .select(&selector("#online_qual_button"))
            .next()
            .is_some()
    );
    assert!(online.select(&selector("#noty_button")).next().is_some());
    let qualification_marks = online
        .select(&selector("#online_quals tbody td:nth-child(5)"))
        .map(|cell| cell.text().collect::<String>().trim().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(qualification_marks, ["*", ""]);
    let ranks = online
        .select(&selector("#soty tbody td:first-child"))
        .map(|cell| {
            cell.text()
                .collect::<String>()
                .split_whitespace()
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert_eq!(ranks, ["T-2", "3"]);
    let points = online
        .select(&selector("#soty tbody td:nth-child(4)"))
        .map(|cell| cell.text().collect::<String>().trim().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(points, ["7.25", "2"]);
    let marker_cells = selector("#soty tbody td:nth-child(5)");
    let mut markers = online.select(&marker_cells);
    let marker = markers.next().unwrap();
    assert!(marker.text().collect::<String>().trim().starts_with("7.25"));
    let marker_link = marker
        .select(&selector("a[href]"))
        .next()
        .unwrap()
        .attr("href")
        .unwrap();
    assert!(marker_link.ends_with(&format!("/core/tournaments/{event}")));
    assert!(
        markers
            .next()
            .unwrap()
            .text()
            .collect::<String>()
            .trim()
            .is_empty()
    );

    let fallback = get("/?season=1900&default=invalid").await;
    assert!(
        fallback
            .select(&selector("#toty_button.active"))
            .next()
            .is_some()
    );
    assert!(
        fallback
            .select(&selector("#online_qual_button, #noty_button"))
            .next()
            .is_none()
    );
    assert!(
        fallback
            .root_element()
            .text()
            .any(|text| text.contains("2026-27"))
    );

    let replay = get("/standings/replay/?season=2024&default=soty").await;
    assert!(
        replay
            .select(&selector("#replay-soty-tab.active"))
            .next()
            .is_some()
    );
    let root = replay
        .select(&selector("#standings-replay-root"))
        .next()
        .unwrap();
    assert_eq!(root.attr("data-season"), Some("2024"));
    assert_eq!(
        root.attr("data-api-url"),
        Some("/api/standings/replay/?season=2024")
    );
}

#[tokio::test]
async fn schedule_api_and_page_agree_on_grouping_and_use_season_specific_award_notes() {
    let (_directory, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Calendar University").await;
    for (name, date, season, qualification) in [
        ("Alpha Invitational", "2026-09-06", "2026", 0_i64),
        ("Expansion BP", "2026-10-09", "2026", 4),
        ("GM BIPOC Invitational", "2026-11-14", "2026", 10),
        ("Legacy BIPOC Invitational", "2024-11-15", "2024", 15),
    ] {
        let event = tournament(&pool, name, host).await;
        sqlx::query(
            "UPDATE core_tournament SET date=$1,season=$2,qual_type=$3,qual=TRUE WHERE id=$4",
        )
        .bind(date)
        .bind(season)
        .bind(qualification)
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    }
    let app = support::router(pool);
    let get = async |path: &str, format: &str| {
        let (status, _, body) = support::send(&app, "GET", path, &[("accept", format)], "").await;
        assert_eq!(status, StatusCode::OK, "{path}");
        body
    };
    let data: Value =
        serde_json::from_str(&get("/api/schedule/", "application/json").await).unwrap();
    assert_eq!(data["season"], "2026");
    let months = data["months"].as_array().unwrap();
    let labels: Vec<_> = months
        .iter()
        .map(|month| month["display"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["September", "October", "November"]);
    assert_eq!(months[0]["weeks"][0]["date"], 6);
    assert_eq!(months[0]["weeks"][0]["one_more"], 7);
    let regular = &months[0]["weeks"][0]["tournaments"][0]["otys"];
    for key in ["toty_points", "soty_points", "coty_points"] {
        assert_eq!(regular[key], true, "{key}");
    }
    let expansion = &months[1]["weeks"][0]["tournaments"][0]["otys"];
    for key in ["toty_points", "soty_points", "coty_points"] {
        assert_eq!(expansion[key], false, "{key}");
    }
    assert!(expansion["notes"][0].as_str().unwrap().contains("autoqual"));
    let points_and_qualification = &months[2]["weeks"][0]["tournaments"][0]["otys"];
    assert_eq!(points_and_qualification["coty_points"], true);
    assert!(
        points_and_qualification["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| {
                let note = note.as_str().unwrap();
                note.contains("BIPOC") && note.contains("autoqual finalists")
            })
    );

    let page = Html::parse_document(&get("/core/schedules/", "text/html").await);
    let headings = Selector::parse("#period option[data-month]").unwrap();
    let tournament_links = Selector::parse(".apda-sched-item .apda-sched-link").unwrap();
    let text = |element: scraper::ElementRef| element.text().collect::<String>().trim().to_owned();
    assert_eq!(page.select(&headings).map(text).collect::<Vec<_>>(), labels);
    let names: Vec<_> = months
        .iter()
        .map(|month| {
            month["weeks"][0]["tournaments"][0]["tournament"]["name"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(
        page.select(&tournament_links).map(text).collect::<Vec<_>>(),
        names
    );

    let prior: Value =
        serde_json::from_str(&get("/api/schedule/?season=2024", "application/json").await).unwrap();
    assert_eq!(prior["season"], "2024");
    assert_eq!(prior["months"].as_array().unwrap().len(), 1);
    assert_eq!(prior["months"][0]["display"], "November");
    let previous = &prior["months"][0]["weeks"][0]["tournaments"][0];
    assert_eq!(previous["tournament"]["name"], "Legacy BIPOC Invitational");
    assert_eq!(
        previous["otys"]["notes"],
        serde_json::json!(["BIPOC invitationals award COTY/qual points only"])
    );
}

#[tokio::test]
async fn unified_schedule_redirect_ics_and_staff_manage_flow() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    support::create_user(&pool, "schedule-viewer").await;
    let app = support::router(pool);

    // 1. Legacy /schedule and /schedule/ redirect permanently to /core/schedules/ preserving query.
    let (status, headers, _) = support::send(&app, "GET", "/schedule/?season=2025", &[], "").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(headers[header::LOCATION], "/core/schedules/?season=2025");

    // 2. Manage page redirects anonymous users to login and rejects non-staff with 403.
    let (anon_status, anon_headers, _) =
        support::send(&app, "GET", "/core/schedules/manage/", &[], "").await;
    assert_eq!(anon_status, StatusCode::FOUND);
    assert!(
        anon_headers[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/auth/login")
    );

    let (viewer, _) = Browser::signin_as(&app, "schedule-viewer", false, "/").await;
    let (forbidden_status, _, _) = viewer.get(&app, "/core/schedules/manage/").await;
    assert_eq!(forbidden_status, StatusCode::FORBIDDEN);

    // 3. Staff can create a tournament entry with invite URL + tags and a weekend APDA Meeting.
    let (staff, _) = Browser::signin(&app, false, "/").await;
    let (manage_status, _, manage_html) =
        staff.get(&app, "/core/schedules/manage/?season=2026").await;
    assert_eq!(manage_status, StatusCode::OK);
    assert!(manage_html.contains("Manage Schedule"));

    let (post_status, post_headers, _) = staff
        .submit(
            &app,
            "/core/schedules/manage/?season=2026",
            &[
                ("action", "create"),
                ("season", "2026"),
                ("name", "Columbia University"),
                ("start_date", "2027-02-05"),
                ("end_date", "2027-02-06"),
                ("entry_kind", "tournament"),
                ("invite_url", "https://www.facebook.com/events/columbia"),
                ("tags", "Open, Motions"),
                ("sort_order", "1"),
            ],
        )
        .await;
    assert_eq!(post_status, StatusCode::SEE_OTHER);
    assert_eq!(
        post_headers[header::LOCATION],
        "/core/schedules/manage/?season=2026&saved=added"
    );

    let (meeting_status, _, _) = staff
        .submit(
            &app,
            "/core/schedules/manage/?season=2026",
            &[
                ("action", "create"),
                ("season", "2026"),
                ("name", "APDA Meeting"),
                ("start_date", "2027-02-05"),
                ("end_date", "2027-02-06"),
                ("entry_kind", "weekend_event"),
                ("sort_order", "0"),
            ],
        )
        .await;
    assert_eq!(meeting_status, StatusCode::SEE_OTHER);

    // 4. Unified schedule HTML and .ics feed both render the new tournament and meeting.
    let (sched_status, _, sched_html) =
        support::send(&app, "GET", "/core/schedules/?season=2026", &[], "").await;
    assert_eq!(sched_status, StatusCode::OK);
    let doc = Html::parse_document(&sched_html);
    let hrefs: Vec<&str> = doc
        .select(&Selector::parse("a[href]").unwrap())
        .filter_map(|el| el.attr("href"))
        .collect();
    assert!(sched_html.contains("Columbia University"));
    assert!(hrefs.contains(&"https://www.facebook.com/events/columbia"));
    assert!(sched_html.contains("APDA Meeting"));
    assert!(hrefs.contains(&"/core/schedules/apda.ics?season=2026"));

    let (ics_status, ics_headers, ics_body) =
        support::send(&app, "GET", "/core/schedules/apda.ics?season=2026", &[], "").await;
    assert_eq!(ics_status, StatusCode::OK);
    assert!(
        ics_headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/calendar")
    );
    assert!(ics_body.contains("BEGIN:VCALENDAR\r\n"));
    assert!(ics_body.contains("SUMMARY:Columbia University\r\n"));
    assert!(ics_body.contains("SUMMARY:APDA Meeting\r\n"));
}

#[tokio::test]
async fn schedule_keeps_tournament_and_invitation_destinations_on_their_own_rows() {
    let (_directory, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Weekend Host").await;
    let id = tournament(&pool, "Weekend Open", host).await;
    sqlx::query("UPDATE core_tournament SET season='2026', date='2027-02-05' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    support::create_staff(&pool).await;
    let app = support::router(pool);
    let (staff, _) = Browser::signin(&app, false, "/").await;
    let tournament_id = id.to_string();
    for (name, linked, invite) in [
        (
            "Weekend Open",
            tournament_id.as_str(),
            "https://example.org/open?a=1&b=2",
        ),
        ("Invitation only", "", "https://example.org/novice"),
        ("Unpublished", "", ""),
    ] {
        let (status, _, _) = staff
            .submit(
                &app,
                "/core/schedules/manage/?season=2026",
                &[
                    ("action", "create"),
                    ("season", "2026"),
                    ("name", name),
                    ("start_date", "2027-02-05"),
                    ("end_date", "2027-02-06"),
                    ("entry_kind", "tournament"),
                    ("tournament_id", linked),
                    ("invite_url", invite),
                ],
            )
            .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }
    let (status, _, body) =
        support::send(&app, "GET", "/core/schedules/?season=2026", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    let doc = Html::parse_document(&body);
    let rows = Selector::parse("tr.apda-sched-item").unwrap();
    let links = Selector::parse("th[scope=row] a[href]").unwrap();
    let destinations = |name: &str| {
        doc.select(&rows)
            .find(|row| row.text().any(|text| text.trim() == name))
            .unwrap()
            .select(&links)
            .map(|link| link.attr("href").unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        destinations("Weekend Open"),
        [
            format!("/core/tournaments/{id}"),
            "https://example.org/open?a=1&b=2".to_owned(),
        ]
    );
    assert_eq!(
        destinations("Invitation only"),
        ["https://example.org/novice"]
    );
    assert!(destinations("Unpublished").is_empty());
}

#[tokio::test]
async fn tournament_directory_filters_reviewed_results_and_sorts_by_field_size() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Directory University").await;
    let first = profile(&pool, "Ada Alpha", campus, Some("2026")).await;
    let second = profile(&pool, "Bea Beta", campus, Some("2026")).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Directory Team','',FALSE)",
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
    for (name, season, size, published) in [
        ("Directory Small Open", "2026", 32_i64, true),
        ("Directory Large Open", "2026", 64, true),
        ("Directory Prior Open", "2025", 48, true),
        ("Directory Unreviewed Open", "2026", 40, false),
    ] {
        let event = tournament(&pool, name, campus).await;
        sqlx::query("UPDATE core_tournament SET season=$1,num_teams=$2,qual=TRUE WHERE id=$3")
            .bind(season)
            .bind(size)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        if published {
            sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
                VALUES ($1,1,1,1,TRUE,FALSE)").bind(event).execute(&pool).await.unwrap();
            sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
                VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)").bind(event).bind(second).execute(&pool).await.unwrap();
        }
    }
    let app = support::router(pool);
    let get = async |path: &str| {
        let (status, _, body) = support::send(&app, "GET", path, &[], "").await;
        assert_eq!(status, StatusCode::OK, "{path}");
        body
    };
    let rows = Selector::parse("table tbody tr").unwrap();
    let cells = Selector::parse("td").unwrap();
    let data = |markup: &str| {
        Html::parse_document(markup)
            .select(&rows)
            .map(|row| {
                row.select(&cells)
                    .map(|cell| cell.text().collect::<String>().trim().to_owned())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };

    let default = data(&get("/core/tournaments/").await);
    let mut names: Vec<_> = default.iter().map(|row| row[1].as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Directory Large Open", "Directory Small Open"]);
    let recent = data(&get("/core/tournaments/?season=2026&sort=-num_teams").await);
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0][1], "Directory Large Open");
    assert_eq!(recent[1][1], "Directory Small Open");
    let older = data(&get("/core/tournaments/?season=2025").await);
    assert_eq!(older.len(), 1);
    assert_eq!(older[0][1], "Directory Prior Open");
    let restricted = get("/core/tournaments/?num_teams_min=30&points_max=14").await;
    assert!(restricted.contains("Minimum number of teams"));
    assert!(restricted.contains("Maximum points"));
    let selected = data(&restricted);
    assert_eq!(selected.len(), 1);
    let row = &selected[0];
    assert_eq!(row[1], "Directory Small Open");
    assert_eq!(&row[4..6], ["32", "14"]);
    assert!(row[6].contains("Ada Alpha") && row[6].contains("Bea Beta"));
    assert_eq!(row[7], "Bea Beta");

    let unreviewed =
        serde_json::from_str::<Value>(&get("/core/tournaments/autocomplete?q=Directory").await)
            .unwrap();
    let results = unreviewed["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert!(
        results[0]["text"]
            .as_str()
            .unwrap()
            .contains("Directory Unreviewed Open")
    );
    let all: Value =
        serde_json::from_str(&get("/core/tournaments/all_autocomplete?q=large").await).unwrap();
    let results = all["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    let label = results[0]["text"].as_str().unwrap();
    assert!(label.starts_with('<'));
    assert!(label.contains("Directory Large Open"));
    let filtered = data(&get("/core/tournaments/?name__icontains=Directory+Small").await);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0][1], "Directory Small Open");
    assert_eq!(
        support::send(&app, "GET", "/core/tournaments/9999", &[], "")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn resources_require_a_claimed_author_and_enforce_edit_and_view_permissions() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let author = support::create_user(&pool, "resource-author").await;
    let reader = support::create_user(&pool, "resource-reader").await;
    let campus = school(&pool, "Resource Campus").await;
    let own_profile = profile(&pool, "Resource Author", campus, Some("2026")).await;
    let other_profile = profile(&pool, "Resource Coauthor", campus, Some("2026")).await;
    let app = support::router(pool.clone());
    let (writer, _) = Browser::signin_as(&app, "resource-author", false, "/").await;
    let (viewer, _) = Browser::signin_as(&app, "resource-reader", false, "/").await;
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let create = "/core/resources/create";
    let unclaimed = writer.get(&app, create).await;
    assert_eq!(unclaimed.0, StatusCode::FOUND);
    assert_eq!(
        unclaimed.1[header::LOCATION],
        "/core/claim-debater/request/"
    );
    assert_eq!(
        support::send(&app, "GET", create, &[], "").await.0,
        StatusCode::FOUND
    );

    sqlx::query("UPDATE core_debater SET user_id=$1 WHERE id=$2")
        .bind(author)
        .bind(own_profile)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(writer.get(&app, create).await.0, StatusCode::OK);
    let invalid = writer
        .submit(
            &app,
            create,
            &[
                ("content_link", "bad address"),
                ("resource_type", "unknown"),
                ("viewing_permission", "0"),
            ],
        )
        .await;
    assert_eq!(invalid.0, StatusCode::OK);
    for error in [
        "Enter a valid URL.",
        "This field is required.",
        "Select a valid choice.",
    ] {
        assert!(invalid.2.contains(error), "Missing {error}");
    }
    let own_id = own_profile.to_string();
    let coauthor_id = other_profile.to_string();
    let mut fields = vec![
        ("title", "Evidence and Argument Workshop"),
        ("resource_type", "lecture"),
        ("content_link", "example.invalid/handbook"),
        ("description", "Private workshop material"),
        ("viewing_permission", "1"),
        ("usage_permissions", "Practice use"),
        ("tags", "\"cross examination\", delivery, delivery"),
        ("authors", coauthor_id.as_str()),
    ];
    let no_author = writer.submit(&app, create, &fields).await;
    assert_eq!(no_author.0, StatusCode::OK);
    assert!(
        no_author
            .2
            .contains("You must include yourself as an author.")
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_resource")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    fields.push(("authors", &own_id));
    let created = writer.submit(&app, create, &fields).await;
    assert_eq!(created.0, StatusCode::FOUND);
    let detail = created.1[header::LOCATION].to_str().unwrap();
    let anonymous = support::send(&app, "GET", detail, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::FOUND);
    assert!(!anonymous.2.contains("Private workshop material"));
    assert_eq!(viewer.get(&app, detail).await.0, StatusCode::FORBIDDEN);
    let material = writer.get(&app, detail).await;
    assert_eq!(material.0, StatusCode::OK);
    assert_eq!(material.1[header::VARY], "Cookie");
    assert!(material.2.contains("Private workshop material"));
    assert!(material.2.contains("Resource Coauthor"));
    let browse = "/core/resources/?browse=1";
    let guest_index = support::send(&app, "GET", browse, &[], "").await;
    assert_eq!(guest_index.0, StatusCode::OK);
    assert_eq!(guest_index.1[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(guest_index.1[header::VARY], "Cookie");
    assert!(!guest_index.2.contains("Resource Coauthor"));
    assert!(
        !viewer
            .get(&app, browse)
            .await
            .2
            .contains("Resource Coauthor")
    );
    let writer_index = writer.get(&app, browse).await;
    assert!(writer_index.2.contains("Resource Coauthor"));
    assert!(writer_index.2.contains("cross examination"));
    assert!(!writer_index.2.contains("example.invalid/handbook"));
    assert!(!writer_index.2.contains("Private workshop material"));
    let page = Html::parse_document(&material.2);
    assert!(
        page.select(&Selector::parse("a[href='http://example.invalid/handbook']").unwrap())
            .next()
            .is_some()
    );
    let tags = sqlx::query_scalar::<_, String>("SELECT name FROM core_resourcetag ORDER BY name")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(tags, ["cross examination", "delivery"]);

    sqlx::query("UPDATE core_user SET can_view_private_videos=TRUE WHERE id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(viewer.get(&app, detail).await.0, StatusCode::OK);
    let edit = format!("{detail}/edit");
    let delete = format!("{detail}/delete");
    assert_eq!(writer.get(&app, &edit).await.0, StatusCode::FORBIDDEN);
    grant(&pool, reader, ["change_resource", "delete_resource"]).await;
    assert_eq!(viewer.get(&app, &edit).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        viewer.submit(&app, &delete, &[]).await.0,
        StatusCode::FORBIDDEN
    );
    grant(&pool, author, ["change_resource", "delete_resource"]).await;
    assert_eq!(writer.get(&app, &edit).await.0, StatusCode::OK);

    let updated = writer
        .submit(
            &app,
            &edit,
            &[
                ("title", "Revised Debate Workshop"),
                ("resource_type", "writeup"),
                ("content_link", "https://example.invalid/notes"),
                ("viewing_permission", "0"),
                ("authors", &own_id),
                ("tags", "practice"),
            ],
        )
        .await;
    assert_eq!(updated.0, StatusCode::FOUND);
    let public = support::send(&app, "GET", detail, &[], "").await;
    assert_eq!(public.0, StatusCode::OK);
    assert!(public.2.contains("Revised Debate Workshop"));
    let updated_index = support::send(&app, "GET", browse, &[], "").await;
    assert!(updated_index.2.contains("Revised Debate Workshop"));
    assert!(!updated_index.2.contains("Resource Coauthor"));
    assert!(!public.2.contains("Resource Coauthor"));
    let tags = sqlx::query_scalar::<_, String>(
        "SELECT t.name FROM core_resourcetag t JOIN core_taggedresource r ON r.tag_id=t.id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(tags, ["practice"]);
    assert_eq!(admin.get(&app, &delete).await.0, StatusCode::OK);
    assert_eq!(
        support::send(&app, "DELETE", &delete, &[("cookie", &writer.cookie)], "")
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let deleted = writer.submit(&app, &delete, &[]).await;
    assert_eq!(deleted.0, StatusCode::FOUND);
    assert_eq!(deleted.1[header::LOCATION], "/core/resources/");
    assert_eq!(admin.get(&app, detail).await.0, StatusCode::NOT_FOUND);
    let relations: (i64,i64) = sqlx::query_as("SELECT (SELECT COUNT(*) FROM core_resource_authors), (SELECT COUNT(*) FROM core_taggedresource)").fetch_one(&pool).await.unwrap();
    assert_eq!(relations, (0, 0));
}

#[tokio::test]
async fn tournament_forms_validate_and_apply_host_naming_and_scoring_rules() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let user = support::create_user(&pool, "tournament-manager").await;
    let host = school(&pool, "Fixture College (Main Campus)").await;
    sqlx::query("UPDATE core_school SET short_name='Fixture (FC)' WHERE id=$1")
        .bind(host)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin_as(&app, "tournament-manager", false, "/").await;
    let create = "/core/tournaments/create";
    assert_eq!(
        support::send(&app, "GET", create, &[], "").await.0,
        StatusCode::FOUND
    );
    assert_eq!(browser.get(&app, create).await.0, StatusCode::FORBIDDEN);
    grant(&pool, user, ["add_tournament", "change_tournament"]).await;
    let create_form = browser.get(&app, create).await;
    assert_eq!(create_form.0, StatusCode::OK);
    let document = Html::parse_document(&create_form.2);
    assert!(
        document
            .select(&Selector::parse("input[name='api_url']").unwrap())
            .next()
            .is_none()
    );
    let invalid = browser
        .submit(
            &app,
            create,
            &[
                ("host", "9999"),
                ("season", "2040"),
                ("date", "2026-02-30"),
                ("num_teams", "8.75"),
                ("num_novice_debaters", "2147483648"),
                ("qual_type", "999"),
                ("name_suffix", "0"),
            ],
        )
        .await;
    assert_eq!(invalid.0, StatusCode::OK);
    for error in [
        "Select a valid choice.",
        "Enter a valid date.",
        "Enter a whole number.",
        "2147483647",
    ] {
        assert!(invalid.2.contains(error), "Missing {error}");
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_tournament")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    let id = host.to_string();
    let mut fields = BTreeMap::from([
        ("host", id.as_str()),
        ("season", "2026"),
        ("date", "10/15/2026"),
        ("num_teams", "32.0"),
        ("num_novice_debaters", "16"),
        ("qual_type", "0"),
        ("name_suffix", "1"),
    ]);
    let first = browser
        .submit(
            &app,
            create,
            &fields.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>(),
        )
        .await;
    assert_eq!(first.0, StatusCode::FOUND);
    let first_detail = first.1[header::LOCATION].to_str().unwrap();
    fields.extend([("date", "2026-11-16"), ("name_suffix", "0")]);
    let second = browser
        .submit(
            &app,
            create,
            &fields.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>(),
        )
        .await;
    assert_eq!(second.0, StatusCode::FOUND);
    let second_detail = second.1[header::LOCATION].to_str().unwrap();
    let tournaments = sqlx::query_as::<_, (String, String, String)>(
        "SELECT name,short_name,CAST(date AS TEXT) FROM core_tournament ORDER BY date",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        tournaments,
        [
            (
                "Fixture College (Main Campus) (Elections)".into(),
                "Fixture".into(),
                "2026-10-15".into()
            ),
            (
                "Fixture College (Main Campus) II".into(),
                "Fixture II".into(),
                "2026-11-16".into()
            ),
        ]
    );

    let edit = format!("{second_detail}/edit");
    let form = browser.get(&app, &edit).await;
    assert_eq!(form.0, StatusCode::OK);
    assert!(form.2.contains("Fixture College (Main Campus) II"));
    fields.extend([
        ("qual_type", "15"),
        ("manual_name", "Debate Invitational"),
        ("short_name", "Debate Invite"),
    ]);
    let edited = browser
        .submit(&app, &edit, &fields.into_iter().collect::<Vec<_>>())
        .await;
    assert_eq!(edited.0, StatusCode::FOUND);
    assert_eq!(edited.1[header::LOCATION], second_detail);
    let scoring = sqlx::query_as::<_, (String, String, i64, i64)>(
        "SELECT name,short_name,CAST(autoqual_bar AS BIGINT),
         CAST(CASE WHEN qual AND NOT (toty OR soty OR noty OR online_qual_points) THEN 1 ELSE 0 END AS BIGINT)
         FROM core_tournament WHERE manual_name='Debate Invitational'",
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(
        scoring,
        ("Debate Invitational".into(), "Debate Invite".into(), 2, 1)
    );
    assert_eq!(
        browser.get(&app, "/core/tournaments/9999/edit").await.0,
        StatusCode::NOT_FOUND
    );
    assert!(
        browser
            .get(&app, first_detail)
            .await
            .2
            .contains("Fixture College (Main Campus) (Elections)")
    );
}

#[tokio::test]
async fn tournament_creation_persists_defaults_types_names_and_autoqual_cutoffs() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Fixture Host University").await;
    let host = campus.to_string();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let create = async |season: &str, day: &str, kind: &str, manual: &str| {
        let (status, headers, form) = admin
            .submit(
                &app,
                "/core/tournaments/create",
                &[
                    ("host", host.as_str()),
                    ("season", season),
                    ("date", day),
                    ("num_teams", "32"),
                    ("num_novice_debaters", "0"),
                    ("qual_type", kind),
                    ("name_suffix", "0"),
                    ("manual_name", manual),
                ],
            )
            .await;
        assert_eq!(status, StatusCode::FOUND, "{season} type {kind}: {form}");
        let location = headers[header::LOCATION].to_str().unwrap().to_owned();
        let id = location.rsplit('/').next().unwrap().parse::<i64>().unwrap();
        (location, id)
    };
    let read = async |id| {
        sqlx::query_as::<_, (String, String, i64, i64, String, i64, i64, i64)>(
            "SELECT name,manual_name,CAST(host_id AS BIGINT),CAST(num_rounds AS BIGINT),season,
                    CAST(qual_type AS BIGINT),CAST(autoqual_bar AS BIGINT),
                    CAST(CASE WHEN qual AND NOT (toty OR soty OR noty OR online_qual_points) THEN 1 ELSE 0 END AS BIGINT)
             FROM core_tournament WHERE id=$1",
        ).bind(id).fetch_one(&pool).await.unwrap()
    };
    let (detail, first) = create("2024", "2024-10-01", "0", "").await;
    assert_eq!(
        read(first).await,
        (
            "Fixture Host University".into(),
            String::new(),
            campus,
            5,
            "2024".into(),
            0,
            0,
            0
        )
    );
    let view = admin.get(&app, &detail).await;
    assert_eq!(view.0, StatusCode::OK);
    assert!(view.2.contains("2024-25"));
    let (_, second) = create("2024", "2024-10-02", "0", "").await;
    let (_, third) = create("2024", "2024-10-03", "0", "").await;
    assert_eq!(read(second).await.0, "Fixture Host University II");
    assert_eq!(read(third).await.0, "Fixture Host University III");

    let (_, brandeis) = create("2024", "2024-10-04", "1", "").await;
    let record = read(brandeis).await;
    assert_eq!(
        (record.0.as_str(), record.5, record.6),
        ("Fixture Host University IV", 1, 4)
    );
    let (_, nationals) = create("2024", "2024-10-05", "8", "Fixture Nationals").await;
    let record = read(nationals).await;
    assert_eq!(
        (record.0.as_str(), record.1.as_str(), record.2, record.5),
        ("Fixture Nationals", "Fixture Nationals", campus, 8)
    );
    for (season, expected_bar) in [("2024", 0), ("2025", 2)] {
        for (kind, day) in [("10", "06"), ("15", "07")] {
            let (_, event) = create(season, &format!("{season}-10-{day}"), kind, "").await;
            let record = read(event).await;
            assert_eq!(
                (record.4.as_str(), record.5, record.6, record.7),
                (season, kind.parse().unwrap(), expected_bar, 1)
            );
        }
    }
    let (_, backdated) = create("2024", "2024-09-30", "0", "").await;
    let (_, same_date) = create("2024", "2024-09-30", "0", "").await;
    assert_eq!(read(backdated).await.0, "Fixture Host University I");
    assert_eq!(read(same_date).await.0, "Fixture Host University I");
    let (_, automatic_nationals) = create("2025", "2025-10-11", "8", "").await;
    assert_eq!(
        read(automatic_nationals).await.0,
        "Fixture Host University Nationals"
    );
    let awards_disabled: i64 = sqlx::query_scalar(
        "SELECT CAST(NOT (qual OR toty OR soty OR noty OR online_qual_points) AS BIGINT)
         FROM core_tournament WHERE id=$1",
    )
    .bind(automatic_nationals)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(awards_disabled, 1);
}
