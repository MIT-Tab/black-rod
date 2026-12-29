use axum::http::{StatusCode, header};
use scraper::{ElementRef, Html, Selector};
use serde_json::{Value, json};

use crate::support::{self, Browser, profile, school, tournament};

#[tokio::test]
async fn doty_preview_caps_each_proposal_and_transfers_only_the_selected_season() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    support::create_user(&pool, "preview-spectator").await;
    let staff = support::create_user(&pool, "preview-staff").await;
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(staff)
        .execute(&pool)
        .await
        .unwrap();
    let campus = school(&pool, "Awards University").await;
    let original = profile(&pool, "Alex Original", campus, Some("2025")).await;
    let reaffirmed = profile(&pool, "Alex Reaffirmed", campus, Some("2025")).await;
    let partner = profile(&pool, "Blair Partner", campus, Some("2025")).await;
    let other = profile(&pool, "Casey Speaker", campus, Some("2025")).await;
    let excluded_school = school(&pool, "Excluded University").await;
    sqlx::query("UPDATE core_school SET included_in_oty=FALSE WHERE id=$1")
        .bind(excluded_school)
        .execute(&pool)
        .await
        .unwrap();
    let excluded = profile(&pool, "Excluded Speaker", excluded_school, Some("2025")).await;
    sqlx::query(
        "INSERT INTO core_reaff (season,reaff_date,new_debater_id,old_debater_id)
        VALUES ('2025','2025-11-01',$1,$2)",
    )
    .bind(reaffirmed)
    .bind(original)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Awards Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2)")
        .bind(original)
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();

    for index in 1..=7 {
        let event = tournament(&pool, &format!("Awards Open {index}"), campus).await;
        sqlx::query("UPDATE core_tournament SET num_teams=80,qual=TRUE WHERE id=$1")
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
            VALUES ($1,1,1,1,TRUE,FALSE)").bind(event).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES ($1,$2,1,2,TRUE,TRUE,FALSE),($1,$3,1,1,FALSE,TRUE,FALSE),
                   ($1,$4,0,1,FALSE,TRUE,FALSE),($1,$4,1,3,FALSE,FALSE,FALSE)")
            .bind(event).bind(original).bind(excluded).bind(other).execute(&pool).await.unwrap();
    }
    let historic = tournament(&pool, "Prior Open", campus).await;
    sqlx::query("UPDATE core_tournament SET season='2024',date='2024-10-12' WHERE id=$1")
        .bind(historic)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)").bind(historic).bind(original).execute(&pool).await.unwrap();

    let app = support::router(pool.clone());
    let path = "/DOTY?season=2025";
    assert_eq!(
        support::send(&app, "GET", path, &[], "").await.0,
        StatusCode::FOUND
    );
    let (spectator, _) = Browser::signin_as(&app, "preview-spectator", false, "/").await;
    assert_eq!(spectator.get(&app, path).await.0, StatusCode::FORBIDDEN);
    let (staff, _) = Browser::signin_as(&app, "preview-staff", false, "/").await;
    assert_eq!(staff.get(&app, path).await.0, StatusCode::FORBIDDEN);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (status, headers, body) = admin.get(&app, path).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert!(!body.contains("Alex Original"));
    assert!(!body.contains("Excluded Speaker"));
    assert!(!body.contains("Casey Speaker"));
    let page = Html::parse_document(&body);
    let cells = Selector::parse("th,td").unwrap();
    let text = |element: ElementRef| element.text().collect::<String>().trim().to_owned();
    for (id, slots, total) in [
        ("combined", 6, "240"),
        ("separate_9", 9, "180"),
        ("separate_12", 12, "240"),
    ] {
        let rows = Selector::parse(&format!("#{id} tbody tr")).unwrap();
        let rows: Vec<Vec<_>> = page
            .select(&rows)
            .map(|row| row.select(&cells).map(text).collect())
            .collect();
        assert_eq!(rows.len(), 2, "{id}");
        assert_eq!(
            &rows[0][0..4],
            ["1", "Alex Reaffirmed", "Awards University", total]
        );
        assert_eq!(
            &rows[1][0..4],
            [
                "2",
                "Blair Partner",
                "Awards University",
                if slots == 6 { "120" } else { "140" }
            ]
        );
        assert_eq!(rows[0].len(), 4 + slots);
        if slots == 6 {
            assert!(rows[0][4..].iter().all(|cell| cell.contains("20 + 20")));
        } else {
            assert!(rows[0][4..].iter().any(|cell| cell.ends_with("SOTY")));
            assert!(rows[0][4..].iter().any(|cell| cell.ends_with("Qual")));
        }
    }
    let (_, _, prior) = admin.get(&app, "/DOTY?season=2024").await;
    assert!(prior.contains("Alex Original"));
    assert!(!prior.contains("Alex Reaffirmed"));
    let persisted: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_soty),(SELECT COUNT(*) FROM core_qualpoints)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted, (0, 0));
}

#[tokio::test]
async fn doty_ranks_each_marker_budget_independently_and_skips_places_after_ties() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Marker Budget University").await;
    let alex = profile(&pool, "Alex Speaker", campus, Some("2025")).await;
    let blair = profile(&pool, "Blair Speaker", campus, Some("2025")).await;
    let casey = profile(&pool, "Casey Speaker", campus, Some("2025")).await;
    for (debater, events, place) in [(alex, 9, 1_i64), (blair, 10, 1), (casey, 1, 2)] {
        for index in 0..events {
            let event =
                tournament(&pool, &format!("Speaking Open {debater}-{index}"), campus).await;
            sqlx::query("UPDATE core_tournament SET num_teams=80,qual=TRUE WHERE id=$1")
                .bind(event)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
                 VALUES ($1,$2,1,$3,FALSE,TRUE,FALSE)",
            )
            .bind(event)
            .bind(debater)
            .bind(place)
            .execute(&pool)
            .await
            .unwrap();
        }
    }

    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (status, _, body) = admin.get(&app, "/DOTY?season=2025").await;
    assert_eq!(status, StatusCode::OK);
    let page = Html::parse_document(&body);
    let cells = Selector::parse("td:first-child, th[scope=row], td:nth-child(4)").unwrap();
    for (id, expected) in [
        (
            "combined",
            [
                ["T-1", "Alex Speaker", "120"],
                ["T-1", "Blair Speaker", "120"],
                ["3", "Casey Speaker", "17.50"],
            ],
        ),
        (
            "separate_9",
            [
                ["T-1", "Alex Speaker", "180"],
                ["T-1", "Blair Speaker", "180"],
                ["3", "Casey Speaker", "17.50"],
            ],
        ),
        (
            "separate_12",
            [
                ["1", "Blair Speaker", "200"],
                ["2", "Alex Speaker", "180"],
                ["3", "Casey Speaker", "17.50"],
            ],
        ),
    ] {
        let selector = Selector::parse(&format!("#{id} tbody tr")).unwrap();
        let rows: Vec<_> = page
            .select(&selector)
            .map(|row| {
                row.select(&cells)
                    .map(|cell| cell.text().collect::<String>().trim().to_owned())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(rows, expected, "{id}");
    }
}

#[tokio::test]
async fn standings_replay_uses_only_scoring_results_through_the_requested_date() {
    let (_directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Replay University").await;
    let rival_school = school(&pool, "Replay Rival College").await;
    let speaker = profile(&pool, "Casey Replay", campus, Some("2025")).await;
    let partner = profile(&pool, "Morgan Replay", campus, Some("2025")).await;
    let first_rival = profile(&pool, "Alex Rival", rival_school, Some("2025")).await;
    let second_rival = profile(&pool, "Blair Rival", rival_school, Some("2025")).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Replay Team','',FALSE),(2,'Replay Rival','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3),(2,$4)",
    )
    .bind(speaker)
    .bind(partner)
    .bind(first_rival)
    .bind(second_rival)
    .execute(&pool)
    .await
    .unwrap();

    for (date, name, place, scoring) in [
        ("2025-09-14", "First Open", 1_i64, true),
        ("2025-10-19", "Second Open", 2, true),
        ("2025-11-16", "Non-scoring Open", 1, false),
    ] {
        let event = tournament(&pool, name, campus).await;
        sqlx::query("UPDATE core_tournament SET date=$1,qual=TRUE WHERE id=$2")
            .bind(date)
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
            VALUES ($1,1,1,$2,$3,FALSE)").bind(event).bind(place).bind(scoring).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
            VALUES ($1,$2,1,$3,FALSE,$4,FALSE)").bind(event).bind(speaker).bind(place).bind(scoring).execute(&pool).await.unwrap();
        if place == 2 {
            sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
                VALUES ($1,2,1,3,TRUE,FALSE)")
                .bind(event).execute(&pool).await.unwrap();
        }
    }
    sqlx::query("INSERT INTO core_toty (season,points,marker_one,marker_two,marker_three,marker_four,marker_five,marker_six,place,tied,team_id)
        VALUES ('2025',24,14,10,0,0,0,0,1,FALSE,1),('2025',4.5,4.5,0,0,0,0,0,2,FALSE,2),
               ('2024',12,12,0,0,0,0,0,3,FALSE,1)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_soty (season,points,marker_one,marker_two,marker_three,marker_four,marker_five,marker_six,place,tied,debater_id)
        VALUES ('2025',25.5,14,11.5,0,0,0,0,1,FALSE,$1)").bind(speaker).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_coty (season,school_id,points,place,tied)
         VALUES ('2025',$1,531,7,TRUE)",
    )
    .bind(campus)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_qual (season,qual_type,debater_id,points,place,tied)
         VALUES ('2025',0,$1,19,3,FALSE)",
    )
    .bind(speaker)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_qualpoints (season,debater_id,points) VALUES ('2025',$1,17)")
        .bind(speaker)
        .execute(&pool)
        .await
        .unwrap();
    let persisted = async || {
        sqlx::query_as::<_, (String, String, String)>(
            "SELECT
              (SELECT json_group_array(json_array(id,season,school_id,points,place,tied)) FROM core_coty),
              (SELECT json_group_array(json_array(id,season,debater_id,qual_type,points,place,tied,tournament_id)) FROM core_qual),
              (SELECT json_group_array(json_array(id,season,debater_id,points)) FROM core_qualpoints)",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let before = persisted().await;
    let app = support::router(pool.clone());
    let get = async |path: &str| {
        let (status, _, body) =
            support::send(&app, "GET", path, &[("accept", "application/json")], "").await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        serde_json::from_str::<Value>(&body).unwrap()
    };

    let replay = get("/api/standings/replay/?season=2025").await;
    assert_eq!(replay["season"], "2025");
    assert_eq!(replay["standings"]["toty"].as_array().unwrap().len(), 2);
    assert_eq!(
        replay["timeline_dates"],
        json!(["2025-09-14", "2025-10-19"])
    );
    assert_eq!(replay["marker_limits"], json!({"toty":5,"soty":6,"coty":0}));
    let first = get("/api/standings/through-date/?season=2025&through=2025-09-14").await;
    let last = get("/api/standings/through-date/?season=2025&through=2025-11-16").await;
    assert_eq!(first["through"], "2025-09-14");
    for (board, total) in [("toty", 24.0), ("soty", 25.5)] {
        let markers = replay["standings"][board][0]["all_markers"]
            .as_array()
            .unwrap();
        let dates: Vec<_> = markers
            .iter()
            .map(|marker| marker["earned_on"].as_str().unwrap())
            .collect();
        assert_eq!(dates, ["2025-09-14", "2025-10-19"], "{board}");
        let early = &first["standings"][board][0];
        assert_eq!(early["points"].as_f64(), Some(14.0), "{board}");
        assert_eq!(early["markers"].as_array().unwrap().len(), 1, "{board}");
        assert_eq!(early["markers"][0]["earned_on"], "2025-09-14", "{board}");
        assert_eq!(
            last["standings"][board][0]["points"].as_f64(),
            Some(total),
            "{board}"
        );
    }
    let club = &replay["standings"]["coty"][0];
    assert_eq!(club["school"]["id"], campus);
    assert_eq!(club["points"].as_f64(), Some(60.0));
    let markers: Vec<_> = club["all_markers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|marker| {
            (
                marker["earned_on"].as_str().unwrap(),
                marker["marker_type"].as_str().unwrap(),
                marker["points"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        markers,
        [
            ("2025-09-14", "qual_points", 14.0),
            ("2025-09-14", "qual_bonus", 6.0),
            ("2025-09-14", "qual_points", 14.0),
            ("2025-09-14", "qual_bonus", 6.0),
            ("2025-10-19", "qual_points", 10.0),
            ("2025-10-19", "qual_points", 10.0),
        ]
    );
    let first_club = &first["standings"]["coty"][0];
    assert_eq!(first_club["points"].as_f64(), Some(40.0));
    assert_eq!(first_club["markers"].as_array().unwrap().len(), 4);
    let limited = get("/api/standings/replay/?season=2025&board=toty&limit=1").await;
    let boards = limited["standings"].as_object().unwrap();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards["toty"].as_array().unwrap().len(), 1);
    assert_eq!(boards["toty"][0]["team"]["id"], 1);
    let clubs = get("/api/standings/replay/?season=2025&board=coty&limit=1").await;
    assert_eq!(clubs["standings"].as_object().unwrap().len(), 1);
    assert_eq!(clubs["standings"]["coty"][0]["school"]["id"], campus);
    for through in ["", "&through=not-a-date", "&through=2025-02-29"] {
        let path = format!("/api/standings/through-date/?season=2025{through}");
        let (status, _, _) =
            support::send(&app, "GET", &path, &[("accept", "application/json")], "").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
    }
    let team = get("/api/teams/1/detail/").await;
    assert_eq!(team["tournaments"].as_array().unwrap().len(), 3);
    assert_eq!(team["toty_history"].as_array().unwrap().len(), 2);
    let limited = get("/api/teams/1/detail/?limit=1").await;
    assert_eq!(limited["tournaments"], json!([team["tournaments"][0]]));
    assert_eq!(limited["toty_history"], json!([team["toty_history"][0]]));
    assert_eq!(persisted().await, before);
}

#[tokio::test]
async fn attendance_counts_distinct_tournaments_from_rounds_and_awards() {
    let (_directory, pool) = support::empty_sqlite().await;
    let home = school(&pool, "Attendance School").await;
    let debater = profile(&pool, "Alex Attendee", home, Some("2025")).await;
    let partner = profile(&pool, "Jamie Partner", home, Some("2025")).await;
    let placeholder = profile(&pool, "Synthetic Placeholder", home, None).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(placeholder)
        .execute(&pool)
        .await
        .unwrap();
    let rounds = tournament(&pool, "With Only Rounds", home).await;
    let speaker = tournament(&pool, "With Speaker Awards", home).await;
    let team = tournament(&pool, "With Team Awards", home).await;
    sqlx::raw_sql(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Attendance Partnership','',FALSE),(2,'Opponent','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3)")
        .bind(debater)
        .bind(partner)
        .bind(placeholder)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,1,2,$1,'','manual','{}','P1','prelim'), (2,2,1,2,$1,'','manual','{}','P2','prelim')")
        .bind(rounds).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$3,1,1,FALSE,TRUE,FALSE), ($2,$3,1,2,FALSE,TRUE,FALSE), ($1,$4,1,1,FALSE,TRUE,FALSE)")
        .bind(debater).bind(placeholder).bind(speaker).bind(team).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES (1,$1,1,1,TRUE,FALSE),(2,$1,1,2,TRUE,FALSE)")
        .bind(team).execute(&pool).await.unwrap();
    let app = support::router(pool);
    let report = support::send(&app, "GET", "/stats/", &[], "").await;
    assert_eq!(report.0, StatusCode::OK);
    let html = Html::parse_document(&report.2);
    let headings = Selector::parse("section > h3").unwrap();
    let heading = html
        .select(&headings)
        .find(|label| label.text().collect::<String>().trim() == "Most tournaments by a debater")
        .unwrap();
    let table = ElementRef::wrap(heading.parent().unwrap()).unwrap();
    let rows = Selector::parse("tbody tr").unwrap();
    let cells = Selector::parse("td").unwrap();
    let attendance: Vec<Vec<String>> = table
        .select(&rows)
        .map(|row| {
            row.select(&cells)
                .map(|cell| cell.text().collect::<String>().trim().to_owned())
                .collect()
        })
        .collect();
    assert_eq!(
        attendance,
        [
            ["1", "Alex Attendee", "Attendance School", "3"],
            ["2", "Jamie Partner", "Attendance School", "2"],
        ]
    );
}

#[tokio::test]
async fn career_csv_exports_linked_debaters_imported_outrounds_and_unscored_results() {
    let (_directory, pool) = support::empty_sqlite().await;
    let owner = support::create_user(&pool, "career-owner").await;
    let north = school(&pool, "North School").await;
    let south = school(&pool, "South University").await;
    let primary = profile(&pool, "Ada Example", north, Some("2025")).await;
    let linked = profile(&pool, "Ada Example", south, Some("2025")).await;
    let prime_partner = profile(&pool, "Pat Primary", north, Some("2025")).await;
    let linked_partner = profile(&pool, "Pat Linked", south, Some("2025")).await;
    let opp_one = profile(&pool, "Opp First", north, Some("2025")).await;
    let opp_two = profile(&pool, "Opp Second", south, Some("2025")).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Ada Example')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(primary)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET user_id=$1 WHERE id=$2")
        .bind(owner)
        .bind(primary)
        .execute(&pool)
        .await
        .unwrap();
    for (team, name, a, b) in [
        (1_i64, "Main Team", primary, prime_partner),
        (2, "Linked Team", linked, linked_partner),
        (3, "Opposition", opp_one, opp_two),
    ] {
        sqlx::query("INSERT INTO core_team (id,name,short_name,synthetic) VALUES ($1,$2,'',FALSE)")
            .bind(team)
            .bind(name)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2),($1,$3)")
            .bind(team)
            .bind(a)
            .bind(b)
            .execute(&pool)
            .await
            .unwrap();
    }
    let event = tournament(&pool, "Invitational, \"Final Edition\"", north).await;
    let mut rounds = Vec::new();
    for (number, gov, opp, victor, label, stage) in [
        (1_i64, 1_i64, 3_i64, 1_i64, "", "prelim"),
        (2, 2, 3, 1, "", "prelim"),
        (3, 1, 3, 3, "", "prelim"),
        (4, 3, 1, 3, "", "prelim"),
        (5, 1, 3, 7, "", "prelim"),
        (6, 2, 3, 2, "V04", "outround"),
    ] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,
            import_key,import_origin,metadata,round_label,stage)
            VALUES ($1,$2,$3,$4,$5,'','','{}',$6,$7) RETURNING CAST(id AS BIGINT)",
        )
        .bind(number)
        .bind(victor)
        .bind(gov)
        .bind(opp)
        .bind(event)
        .bind(label)
        .bind(stage)
        .fetch_one(&pool)
        .await
        .unwrap();
        rounds.push(id);
    }
    sqlx::query("INSERT INTO core_roundstats (round_id,debater_id,speaks,ranks,debater_role,metadata,score_index,source_status,stage)
        VALUES ($1,$3,28,1,'PM','{\"speaker_name\":\"Ada Typed\"}',1,'','prelim'),($2,$4,27,2,'PM','{}',1,'','prelim')")
        .bind(rounds[0]).bind(rounds[1]).bind(primary).bind(linked).execute(&pool).await.unwrap();
    for (id, debater, name) in [
        (1_i64, linked, "Ada Imported"),
        (2, linked_partner, "Pat Imported"),
        (3, opp_one, "Opp Imported First"),
        (4, opp_two, "Opp Imported Second"),
    ] {
        sqlx::query("INSERT INTO core_debateralias (id,debater_id,source_name,normalized_name,created_at,updated_at)
            VALUES ($1,$2,$3,LOWER($3),CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)")
            .bind(id).bind(debater).bind(name).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO core_importedroundmetadata (round_id,raw_result_code,raw_outcome_text,gov_1_alias_id,gov_2_alias_id,opp_1_alias_id,opp_2_alias_id)
        VALUES ($1,'','',1,2,3,4)").bind(rounds[5]).execute(&pool).await.unwrap();

    let router = support::router(pool);
    let (browser, _) = Browser::signin_as(&router, "career-owner", false, "/").await;
    let (status, headers, body) = browser
        .get(&router, &format!("/core/debaters/{primary}/tab-cards-csv"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/csv");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"ada-example-career-tab-cards.csv\""
    );
    let mut csv = csv::Reader::from_reader(body.as_bytes());
    let fields = csv.headers().unwrap().clone();
    assert!(!fields.iter().any(|field| field == "debater_role"));
    let rows: Vec<_> = csv.records().collect::<Result<_, _>>().unwrap();
    let column = |name: &str| {
        let index = fields.iter().position(|field| field == name).unwrap();
        rows.iter().map(|row| &row[index]).collect::<Vec<_>>()
    };
    assert_eq!(column("round_label"), ["1", "2", "3", "4", "5", "V04"]);
    assert_eq!(
        column("partner_name"),
        [
            "Pat Primary",
            "Pat Linked",
            "Pat Primary",
            "Pat Primary",
            "Pat Primary",
            "Pat Linked"
        ]
    );
    assert_eq!(column("opponent_1_name"), ["Opp First"; 6]);
    assert_eq!(
        column("opponent_school"),
        ["North School / South University"; 6]
    );
    assert_eq!(column("side"), ["GOV", "GOV", "GOV", "OPP", "GOV", "GOV"]);
    assert_eq!(column("result"), ["W", "W", "WF", "LF", "BYE", "L"]);
    assert_eq!(column("speaks"), ["28.0", "27.0", "NA", "NA", "NA", "NA"]);
    assert_eq!(column("ranks"), ["1.0", "2.0", "NA", "NA", "NA", "NA"]);
    assert_eq!(
        column("tournament_name"),
        ["Invitational, \"Final Edition\""; 6]
    );
    assert_eq!(column("stage")[5], "Outround");
    assert_eq!(column("debater_name"), ["Ada Example"; 6]);
}

#[tokio::test]
async fn tournament_tab_cards_print_profile_names_over_typed_ones() {
    let (_directory, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Card Names School").await;
    let event = tournament(&pool, "Card Names Open", host).await;
    sqlx::raw_sql(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'One','',FALSE),(2,'Two','',FALSE);
         INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Sam')",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (name, season) in [
        ("Sam Current", "2026"),
        ("Kit Active", "2025"),
        ("Jo Past", "2020"),
    ] {
        profile(&pool, name, host, Some(season)).await;
    }
    // Lee's entry carries the wrong ID: Kit has a profile that is just as recent. Jo's old profile
    // is older than the linked one, so the linked profile has the current name.
    for (alias, team, name, typed) in [
        (1_i64, 1_i64, "Robin Profile", "Robin Typed"),
        (2, 1, "Sam Earlier", "Sam Earlier"),
        (3, 2, "Lee Opponent", "Kit Active"),
        (4, 2, "Jo Second", "jo  past"),
    ] {
        let debater = profile(&pool, name, host, Some("2025")).await;
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(team)
            .bind(debater)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO core_debateralias (id,debater_id,source_name,normalized_name,created_at,updated_at)
            VALUES ($1,$2,$3,LOWER($3),CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)")
            .bind(alias).bind(debater).bind(typed).execute(&pool).await.unwrap();
    }
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE first_name='Sam'")
        .execute(&pool)
        .await
        .unwrap();
    let round: i64 = sqlx::query_scalar("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,
        import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,1,2,$1,'fixture:1','mittab_bundle','{}','','prelim') RETURNING CAST(id AS BIGINT)")
        .bind(event).fetch_one(&pool).await.unwrap();
    let metadata: i64 = sqlx::query_scalar("INSERT INTO core_importedroundmetadata
        (round_id,raw_result_code,raw_outcome_text,gov_1_alias_id,gov_2_alias_id,opp_1_alias_id,opp_2_alias_id)
        VALUES ($1,'','',1,2,3,4) RETURNING CAST(id AS BIGINT)").bind(round).fetch_one(&pool).await.unwrap();
    let import: i64 = sqlx::query_scalar(
        "INSERT INTO core_tournamentimport
        (import_type,original_file_name,source_hash,imported_at,tournament_id)
        VALUES ('mittab_bundle','cards.json','cards',CURRENT_TIMESTAMP,$1) RETURNING CAST(id AS BIGINT)",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id) VALUES ($1,$2)")
        .bind(metadata).bind(import).execute(&pool).await.unwrap();

    let app = support::router(pool.clone());
    let path = format!("/core/tournaments/{event}/tab-cards/");
    let names = async || {
        let (status, _, body) = support::send(&app, "GET", &path, &[], "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let document = Html::parse_document(&body);
        [
            ".tab-cards__card h2",
            "tbody tr:first-child td:nth-child(4)",
        ]
        .map(|selector| {
            document
                .select(&Selector::parse(selector).unwrap())
                .map(|element| {
                    let text = element.text().collect::<String>();
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                })
                .collect::<Vec<_>>()
        })
    };
    let [main, other] = ["Robin Profile & Sam Current", "Kit Active & Jo Second"];
    assert_eq!(names().await, [[main, other], [other, main]]);

    // Cards finished by Mit-Tab arrive with the typed names already in them.
    let finished = json!({"cards":[{
        "speakers":[{"name":"Robin Typed","status":"V"},{"name":"Not Imported","status":"N"}],
        "rounds":[{"side":"G","result":"W","opponents":["Kit Active","jo  past"],
            "judges":"Robin Typed","scores":[null,null,null]}],
        "totals":[null,null,null]
    }]});
    sqlx::query("UPDATE core_tournamentimport SET tab_cards=$1")
        .bind(finished.to_string())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(names().await, [["Robin Profile & Not Imported"], [other]]);
}

#[tokio::test]
async fn tab_cards_count_wins_on_both_sides_and_preserve_missing_ballot_scores() {
    let (_directory, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Tab Card School").await;
    let first = profile(&pool, "Ballot Prime", host, Some("2025")).await;
    let second = profile(&pool, "Ballot Member", host, Some("2025")).await;
    let opponent = profile(&pool, "Ballot Opponent", host, Some("2025")).await;
    sqlx::raw_sql(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Fixture Card Partnership','',FALSE),(2,'Solo Opponent','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3)")
        .bind(first)
        .bind(second)
        .bind(opponent)
        .execute(&pool)
        .await
        .unwrap();
    let played = tournament(&pool, "Played Tournament", host).await;
    let unrecorded = tournament(&pool, "Tournament Without Ballots", host).await;
    sqlx::query("UPDATE core_tournament SET num_rounds=4 WHERE id=$1")
        .bind(played)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES ($1,1,1,1,TRUE,FALSE),($2,1,1,1,TRUE,FALSE)").bind(played).bind(unrecorded).execute(&pool).await.unwrap();

    for (number, gov, opp, victor) in [
        (1_i64, 1_i64, 2_i64, 1_i64),
        (2, 2, 1, 2),
        (3, 1, 2, 3),
        (4, 2, 1, 1),
    ] {
        let round = sqlx::query_scalar::<_, i64>("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
            VALUES ($1,$2,$3,$4,$5,'','manual','{}',$6,'prelim') RETURNING CAST(id AS BIGINT)")
            .bind(number).bind(victor).bind(gov).bind(opp).bind(played).bind(format!("P{number}")).fetch_one(&pool).await.unwrap();
        if number == 1 {
            sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_role,debater_id,round_id,metadata,score_index,source_status,stage)
                VALUES (27.5,1,'PM',$1,$3,'{}',1,'','prelim'),(NULL,2,'MG',$2,$3,'{}',1,'','prelim')")
                .bind(first).bind(second).bind(round).execute(&pool).await.unwrap();
        }
    }
    support::create_staff(&pool).await;
    let reader_id = support::create_user(&pool, "tab-card-reader").await;
    let app = support::router(pool.clone());
    let response = support::send(
        &app,
        "GET",
        "/api/teams/1/detail/",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(response.0, StatusCode::OK);
    let body: Value = serde_json::from_str(&response.2).unwrap();
    let tournaments = body["tournaments"].as_array().unwrap();
    let performance = |id| {
        tournaments
            .iter()
            .find(|entry| entry["tournament"]["id"] == id)
            .unwrap()
    };
    assert_eq!(performance(played)["record"], "3 - 1");
    let card = performance(played)["tab_card"].as_array().unwrap();
    assert_eq!(card.len(), 4);
    let results: Vec<_> = card
        .iter()
        .map(|round| round["result"].as_str().unwrap())
        .collect();
    assert_eq!(results, ["W", "W", "WF", "L"]);
    assert_eq!(card[0]["opponent_side"], "OPP");
    assert_eq!(card[1]["opponent_side"], "GOV");
    for round in card {
        assert_eq!(round["opponent"]["id"], 2);
        assert_eq!(round["opponent"]["name"], "Solo Opponent");
        assert_eq!(round["opponent"]["url"], "http://127.0.0.1/core/teams/2");
    }
    let names: Vec<_> = card[0]["stats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|score| score["debater"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Ballot Prime", "Ballot Member"]);
    assert_eq!(card[0]["stats"][0]["speaks"], 27.5);
    assert!(card[0]["stats"][1]["speaks"].is_null());
    assert_eq!(performance(unrecorded)["record"], "");
    assert_eq!(performance(unrecorded)["tab_card"], json!([]));
    assert_eq!(
        support::send(
            &app,
            "GET",
            "/api/teams/99999/detail/",
            &[("accept", "application/json")],
            "",
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let features = black_rod::app(
        support::state(pool.clone())
            .with_tournament_tab_card_search(true)
            .with_debater_profile_features(true, true),
    );
    let tournament_path = format!("/core/tournaments/{played}");
    let profile_path = format!("/core/debaters/{first}?all=1");
    let export = format!("/core/debaters/{first}/tab-cards-csv");
    let table = Selector::parse("#tab-cards #team_list button[data-ui-dialog]").unwrap();
    let dialogs = Selector::parse(&format!("dialog#tournament_{played}")).unwrap();
    let tab_card_button =
        Selector::parse(&format!(r#"button[data-ui-dialog="tournament_{played}"]"#)).unwrap();
    let download = Selector::parse(&format!(r#"a[href="{export}"]"#)).unwrap();
    let compare =
        |markup: &str, selector: &Selector| Html::parse_document(markup).select(selector).count();

    let anonymous_tournament = support::send(&features, "GET", &tournament_path, &[], "").await;
    let anonymous_profile = support::send(&features, "GET", &profile_path, &[], "").await;
    assert_eq!(anonymous_tournament.0, StatusCode::OK);
    assert_eq!(anonymous_profile.0, StatusCode::OK);
    assert_eq!(compare(&anonymous_tournament.2, &table), 0);
    assert_eq!(compare(&anonymous_profile.2, &dialogs), 0);
    assert_eq!(compare(&anonymous_profile.2, &download), 0);
    assert_eq!(
        support::send(&features, "GET", &export, &[], "").await.0,
        StatusCode::FOUND
    );

    let (reader, _) = Browser::signin_as(&features, "tab-card-reader", false, "/").await;
    let disabled = reader.get(&app, &tournament_path).await;
    assert_eq!(disabled.0, StatusCode::OK);
    assert_eq!(compare(&disabled.2, &table), 0);
    let disabled_profile = reader.get(&app, &profile_path).await;
    assert_eq!(disabled_profile.0, StatusCode::OK);
    assert_eq!(compare(&disabled_profile.2, &tab_card_button), 0);
    assert_eq!(compare(&disabled_profile.2, &dialogs), 0);
    let enabled = reader.get(&features, &tournament_path).await;
    assert_eq!(enabled.0, StatusCode::OK);
    assert_eq!(compare(&enabled.2, &table), 2);
    let profile_page = reader.get(&features, &profile_path).await;
    assert_eq!(profile_page.0, StatusCode::OK);
    assert_eq!(compare(&profile_page.2, &dialogs), 1);
    let document = Html::parse_document(&profile_page.2);
    let button = document.select(&tab_card_button).next().unwrap();
    assert_eq!(button.text().collect::<String>().trim(), "View Tab Card");
    assert!(profile_page.2.contains("Total partnered rounds: 4"));
    assert_eq!(compare(&profile_page.2, &download), 0);
    assert_eq!(
        reader.get(&features, &export).await.0,
        StatusCode::NOT_FOUND
    );

    sqlx::query("UPDATE core_debater SET user_id=$1 WHERE id=$2")
        .bind(reader_id)
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(reader.get(&features, &export).await.0, StatusCode::OK);
    sqlx::query("UPDATE core_debater SET user_id=NULL WHERE id=$1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();

    let linked = profile(&pool, "Archived Alias", host, Some("2022")).await;
    sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Career Link')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(first)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_debater SET user_id=$1 WHERE id=$2")
        .bind(reader_id)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(reader.get(&features, &export).await.0, StatusCode::OK);
    let linked_profile = reader.get(&features, &profile_path).await;
    assert_eq!(linked_profile.0, StatusCode::OK);
    assert_eq!(compare(&linked_profile.2, &download), 1);
    sqlx::query("UPDATE core_debater SET user_id=NULL WHERE id=$1")
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        reader.get(&features, &export).await.0,
        StatusCode::NOT_FOUND
    );
    let unlinked_profile = reader.get(&features, &profile_path).await;
    assert_eq!(unlinked_profile.0, StatusCode::OK);
    assert_eq!(compare(&unlinked_profile.2, &download), 0);
    sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
        SELECT $1,id FROM auth_permission WHERE codename='can_view_debug_tab_cards'",
    )
    .bind(reader_id)
    .execute(&pool)
    .await
    .unwrap();
    let debug_profile = reader.get(&features, &profile_path).await;
    assert_eq!(debug_profile.0, StatusCode::OK);
    let document = Html::parse_document(&debug_profile.2);
    let link = document.select(&download).next().unwrap();
    assert_eq!(
        link.text().collect::<String>().trim(),
        "Download Career Tab Cards CSV"
    );
    let debug_export = reader.get(&features, &export).await;
    assert_eq!(debug_export.0, StatusCode::OK);
    assert_eq!(debug_export.1[header::CONTENT_TYPE], "text/csv");
    assert_eq!(
        debug_export.1[header::CONTENT_DISPOSITION],
        "attachment; filename=\"ballot-prime-career-tab-cards.csv\""
    );

    let (admin, _) = Browser::signin(&features, false, "/").await;
    let (status, headers, csv) = admin.get(&features, &export).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/csv");
    assert!(csv.contains("Played Tournament"));
    assert!(csv.contains("27.5"));
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES (3,'Novice Award Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
         VALUES ($1,2,1,2,TRUE,FALSE),($1,1,0,2,TRUE,FALSE),($1,3,0,1,TRUE,FALSE)",
    )
    .bind(played)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES ($1,$2,1,1,FALSE,TRUE,FALSE),($1,$3,1,2,TRUE,TRUE,FALSE),($1,$4,0,1,TRUE,TRUE,FALSE)",
    )
    .bind(played)
    .bind(first)
    .bind(second)
    .bind(opponent)
    .execute(&pool)
    .await
    .unwrap();
    let (status, _, tournament) = support::send(
        &features,
        "GET",
        &format!("/api/tournaments/{played}/detail/"),
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let tournament: Value = serde_json::from_str(&tournament).unwrap();
    let team_ids = |division| {
        tournament["team_awards"][division]
            .as_array()
            .unwrap()
            .iter()
            .map(|award| award["team"]["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(team_ids("varsity"), [1, 2]);
    assert_eq!(team_ids("novice"), [3]);
    assert_eq!(tournament["speaker_awards"]["varsity"][1]["tie"], true);
    assert_eq!(
        tournament["speaker_awards"]["varsity"][0]["tie_display"],
        true
    );
    assert_eq!(
        tournament["speaker_awards"]["novice"][0]["display_place"],
        1
    );
    assert_eq!(tournament["tab_cards_available"], true);
    assert_eq!(tournament["team_tab_cards"], json!([]));
}

#[tokio::test]
async fn recorded_rounds_exclude_not_recorded_before_filling_the_top_ten() {
    let (_dir, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Video Campus").await;
    let event = tournament(&pool, "Recorded Invitational", campus).await;
    let placeholder = profile(&pool, "Not Recorded", campus, None).await;
    for index in 1..=11 {
        let person = profile(&pool, &format!("Speaker Number{index}"), campus, None).await;
        sqlx::query(
            "INSERT INTO core_video (round,\"case\",description,link,password,permissions,
            lo_id,mg_id,mo_id,pm_id,tournament_id)
            VALUES (1,'','','https://example.invalid/round','',0,$1,$1,$1,$2,$3)",
        )
        .bind(placeholder)
        .bind(person)
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    }
    let app = support::router(pool.clone());
    let report = support::send(&app, "GET", "/stats/", &[], "").await;
    assert_eq!(report.0, StatusCode::OK);
    let html = Html::parse_document(&report.2);
    let section = html
        .select(&Selector::parse("section > h3").unwrap())
        .find(|h| h.text().collect::<String>().trim() == "Most recorded rounds")
        .unwrap();
    let table = ElementRef::wrap(section.parent().unwrap()).unwrap();
    let names: Vec<_> = table
        .select(&Selector::parse("tbody tr td:nth-child(2) a").unwrap())
        .map(|link| link.text().collect::<String>())
        .collect();
    assert_eq!(
        names,
        (1..=10)
            .map(|i| format!("Speaker Number{i}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_video WHERE lo_id=$1")
            .bind(placeholder)
            .fetch_one(&pool)
            .await
            .unwrap(),
        11
    );
}
