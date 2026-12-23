use super::*;

#[tokio::test]
async fn schedule_page_preserves_day_qualification_and_legacy_month_order() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect("sqlite::memory:").await.unwrap();
    let rows = sqlx::query(
        "SELECT CAST(id AS BIGINT) AS id, name, date, CAST(qual_type AS BIGINT) AS qual_type
             FROM (
                 SELECT 1 AS id, 'First July' AS name, '2025-07-12' AS date, 0 AS qual_type
                 UNION ALL SELECT 2, 'Earlier November', '2025-11-15', 0
                 UNION ALL SELECT 3, 'Special', '2025-11-15', 2
                 UNION ALL SELECT 4, 'Second November', '2025-11-15', 0
                 UNION ALL SELECT 5, 'Second July', '2026-07-25', 0
             ) ORDER BY date, id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    let months = page_months(&rows).unwrap();
    assert_eq!(months.len(), 2);
    assert_eq!(months[0]["display"], "July");
    assert_eq!(
        months[0]["weeks"][0]["tournaments"][0]["name"],
        "First July"
    );
    assert_eq!(
        months[0]["weeks"][1]["tournaments"][0]["name"],
        "Second July"
    );
    assert_eq!(
        months[1]["weeks"][0]["tournaments"],
        json!([
            {"name": "Earlier November", "url": "/core/tournaments/2"},
            {"name": "Second November", "url": "/core/tournaments/4"},
            {"name": "Special", "url": "/core/tournaments/3"}
        ])
    );
}

#[test]
fn unified_schedule_merges_entries_tournaments_and_ics() {
    let entries = vec![
        ScheduleEntryRecord {
            id: 1,
            season: "2026".into(),
            start_date: "2026-09-11".into(),
            end_date: "2026-09-12".into(),
            date_label: String::new(),
            name: "Bates College".into(),
            entry_kind: "tournament".into(),
            tournament_id: None,
            invite_url: "https://www.facebook.com/events/123".into(),
            tags: "Open, Motions".into(),
            date_note: String::new(),
            sort_order: 1,
        },
        ScheduleEntryRecord {
            id: 2,
            season: "2026".into(),
            start_date: "2026-09-11".into(),
            end_date: "2026-09-12".into(),
            date_label: String::new(),
            name: "APDA Meeting".into(),
            entry_kind: "weekend_event".into(),
            tournament_id: None,
            invite_url: String::new(),
            tags: String::new(),
            date_note: String::new(),
            sort_order: 0,
        },
        ScheduleEntryRecord {
            id: 3,
            season: "2026".into(),
            start_date: "2026-12-27".into(),
            end_date: "2027-01-04".into(),
            date_label: "Dec 27 – Jan 4".into(),
            name: "WUDC Ottawa".into(),
            entry_kind: "non_sanctioned".into(),
            tournament_id: None,
            invite_url: "https://example.org/wudc".into(),
            tags: "BP".into(),
            date_note: String::new(),
            sort_order: 1,
        },
    ];
    let tournaments = vec![
        TournamentSummary {
            id: 42,
            name: "Bates".into(),
            hosts: vec!["Bates".into()],
            date: NaiveDate::from_ymd_opt(2026, 9, 12).unwrap(),
            qual_type: 0,
            num_teams: 38,
        },
        TournamentSummary {
            id: 99,
            name: "Harvard Novice".into(),
            hosts: vec!["Harvard".into()],
            date: NaiveDate::from_ymd_opt(2026, 10, 2).unwrap(),
            qual_type: 9,
            num_teams: 64,
        },
    ];

    let months = build_unified_months(&entries, &tournaments).unwrap();
    assert_eq!(months.len(), 3);
    assert_eq!(months[0].display, "September");
    assert_eq!(months[0].weeks[0].date_label, "Sep 11–12");
    assert_eq!(months[0].weeks[0].weekend_events, vec!["APDA Meeting"]);
    let bates = &months[0].weeks[0].tournaments[0];
    assert_eq!(bates.name, "Bates College");
    assert_eq!(bates.primary_url, "/core/tournaments/42");
    assert!(!bates.primary_external);
    assert_eq!(
        bates.secondary_invite_url,
        "https://www.facebook.com/events/123"
    );
    assert!(bates.has_results);
    assert_eq!(bates.num_teams, 38);
    assert_eq!(bates.tags.len(), 2);

    assert_eq!(months[1].display, "October");
    let harvard = &months[1].weeks[0].tournaments[0];
    assert_eq!(harvard.name, "Harvard Novice");
    assert_eq!(harvard.primary_url, "/core/tournaments/99");
    assert_eq!(harvard.tags[0].label, "Novice");

    assert_eq!(months[2].display, "December");
    assert_eq!(months[2].weeks[0].date_label, "Dec 27 – Jan 4");
    let wudc = &months[2].weeks[0].tournaments[0];
    assert!(wudc.is_non_sanctioned);
    assert!(wudc.primary_external);
    assert_eq!(wudc.primary_url, "https://example.org/wudc");

    let ics = render_ics(2026, "https://results.apda.online", &months);
    assert!(ics.starts_with("BEGIN:VCALENDAR\r\n"));
    assert!(ics.contains("X-WR-CALNAME:APDA Schedule 2026-27\r\n"));
    assert!(ics.contains("SUMMARY:APDA Meeting\r\n"));
    assert!(ics.contains("SUMMARY:Bates College\r\n"));
    assert!(ics.contains("SUMMARY:WUDC Ottawa (Non-Sanctioned)\r\n"));
    assert!(ics.contains("DTSTART;VALUE=DATE:20261227\r\nDTEND;VALUE=DATE:20270105\r\n"));
    assert!(ics.ends_with("END:VCALENDAR\r\n"));
}

#[tokio::test]
async fn schedule_entries_match_any_host_of_a_co_hosted_tournament() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
         VALUES (1,'University of Virginia','',TRUE,FALSE,FALSE),(2,'Johns Hopkins','',TRUE,FALSE,FALSE);
         INSERT INTO core_tournament (id,name,short_name,manual_name,host_id,season,date,num_rounds,num_teams,
            num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,qual_type,autoqual_bar,
            name_suffix,online_qual_points)
         VALUES (1,'Spring Finale','','Spring Finale',1,'2026','2027-04-24',5,32,0,64,0,FALSE,FALSE,TRUE,TRUE,
            0,0,0,FALSE);
         INSERT INTO core_tournament_co_hosts (tournament_id,school_id) VALUES (1,2);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let tournaments = load_tournaments(&pool, "2026").await.unwrap();
    assert_eq!(
        tournaments[0].hosts,
        ["University of Virginia", "Johns Hopkins"]
    );
    for (entry, expected) in [
        ("University of Virginia", true),
        ("Johns Hopkins University", true),
        ("Bates College", false),
    ] {
        assert_eq!(names_match(entry, &tournaments[0]), expected, "{entry}");
    }
}

#[tokio::test]
async fn ensure_schedule_table_and_redirect_work() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    ensure_schedule_table(&pool).await.unwrap();
    // Idempotent second call
    ensure_schedule_table(&pool).await.unwrap();

    sqlx::query(
        "INSERT INTO core_scheduleentry
         (season, start_date, end_date, date_label, name, entry_kind, invite_url, tags, sort_order)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind("2026")
    .bind("2027-04-23")
    .bind("2027-04-25")
    .bind("")
    .bind("APDA Nationals at Swarthmore College")
    .bind("tournament")
    .bind("https://example.org/nationals")
    .bind("Nationals")
    .bind(1_i64)
    .execute(&pool)
    .await
    .unwrap();

    let loaded = load_schedule_entries(&pool, "2026").await.unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].name, "APDA Nationals at Swarthmore College");

    let uri: axum::http::Uri = "/schedule/?season=2025".parse().unwrap();
    let resp = redirect_schedule(OriginalUri(uri)).await;
    assert_eq!(resp.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        resp.headers().get(header::LOCATION).unwrap(),
        "/core/schedules/?season=2025"
    );
}
