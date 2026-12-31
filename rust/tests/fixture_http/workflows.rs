use axum::{
    Router,
    http::{HeaderMap, StatusCode, header},
};
use serde_json::Value;
use sqlx::AnyPool;

use crate::support::{self, Browser, cookie};

use super::synthetic::assert_redirect_notices;

#[tokio::test]
async fn login_continuation_expiry_and_logout_follow_the_http_contract() {
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let current = support::router(pool.clone());
    let session_count =
        || sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM django_session").fetch_one(&pool);
    let before_login = session_count().await.unwrap();
    let (status, headers, page) = support::send(
        &current,
        "GET",
        "/auth/login/?next=/core/debaters/5270",
        &[],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cookie(&headers, "sessionid").is_none());
    assert!(page.contains("Keep me signed in for 30 days"));
    assert_eq!(session_count().await.unwrap(), before_login);
    let denied = support::send(
        &current,
        "POST",
        "/auth/login/",
        &[("content-type", "application/x-www-form-urlencoded")],
        "username=tab&password=password",
    )
    .await;
    assert_eq!(denied.0, StatusCode::FORBIDDEN);
    let oauth_without_csrf = support::send(
        &current,
        "POST",
        "/auth/login/",
        &[("content-type", "application/x-www-form-urlencoded")],
        "provider=apdaonline",
    )
    .await;
    assert_eq!(oauth_without_csrf.0, StatusCode::FORBIDDEN);
    assert_eq!(session_count().await.unwrap(), before_login);

    let (browser, persistent) = Browser::signin(&current, true, "/core/debaters/5270").await;
    assert_eq!(persistent[header::LOCATION], "/core/debaters/5270");
    assert!(
        cookie(&persistent, "sessionid")
            .unwrap()
            .1
            .contains("Max-Age=2592000")
    );
    let (_, browser_only) = Browser::signin(&current, false, "https://elsewhere.example/").await;
    assert_eq!(browser_only[header::LOCATION], "/");
    assert!(
        !cookie(&browser_only, "sessionid")
            .unwrap()
            .1
            .contains("Max-Age")
    );

    let session = cookie(&persistent, "sessionid").unwrap().0;
    let updated = || {
        sqlx::query_as::<_, (String, String)>(
            "SELECT session_data,CAST(expire_date AS TEXT)
        FROM django_session WHERE session_key=$1",
        )
        .bind(session)
        .fetch_one(&pool)
    };
    let original = updated().await.unwrap();
    let fresh_worker = support::router(pool.clone());
    let authenticated = browser.get(&fresh_worker, "/admin/").await;
    assert_eq!(authenticated.0, StatusCode::OK);
    assert!(cookie(&authenticated.1, "sessionid").is_none());
    assert_eq!(updated().await.unwrap(), original);
    let (status, logout_headers, _) = browser.submit(&fresh_worker, "/auth/logout/", &[]).await;
    assert_eq!(status, StatusCode::FOUND);
    assert!(
        cookie(&logout_headers, "sessionid")
            .unwrap()
            .1
            .contains("Max-Age=0")
    );
    let (status, headers, _) = browser.get(&current, "/admin/").await;
    assert_eq!(status, StatusCode::FOUND);
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap()
            .contains("/admin/login/")
    );
}

async fn fixture_members(pool: &AnyPool) -> [(i64, i64); 2] {
    sqlx::query_as::<_, (i64, i64)>(
        "SELECT CAST(MIN(d.id) AS BIGINT),CAST(d.school_id AS BIGINT) FROM core_debater d
         JOIN core_school s ON s.id=d.school_id WHERE NOT (d.temporary OR d.synthetic OR s.temporary)
         AND d.latest_season='2025' AND s.included_in_oty
         GROUP BY d.school_id ORDER BY d.school_id LIMIT 2",
    )
    .fetch_all(pool)
    .await
    .unwrap()
    .try_into()
    .unwrap()
}

#[tokio::test]
async fn school_admin_permissions_are_scoped_to_current_school_membership() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let actor = support::create_staff(&pool).await;
    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let [(own_id, own_school), (other_id, other_school)] = fixture_members(&pool).await;
    let edit = format!("/core/school-admin/debater/{own_id}/edit/");
    let other_edit = format!("/core/school-admin/debater/{other_id}/edit/");
    let other_create = format!("/core/school-admin/{other_school}/debater/create/");

    assert_eq!(
        support::send(&router, "GET", &edit, &[], "").await.0,
        StatusCode::FOUND
    );
    assert_eq!(browser.get(&router, &edit).await.0, StatusCode::FORBIDDEN);
    sqlx::query(
        "INSERT INTO core_schooladmin (created_at,school_id,user_id,\"primary\")
         VALUES(CURRENT_TIMESTAMP,$1,$2,FALSE)",
    )
    .bind(own_school)
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();

    assert_eq!(browser.get(&router, &edit).await.0, StatusCode::OK);
    assert_eq!(
        browser.get(&router, &other_edit).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        browser
            .submit(&router, &other_create, &[("first_name", "Unauthorized")])
            .await
            .0,
        StatusCode::FORBIDDEN,
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM core_debater WHERE first_name='Unauthorized'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0,
    );
    sqlx::query("DELETE FROM core_schooladmin WHERE user_id=$1")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(browser.get(&router, &edit).await.0, StatusCode::FORBIDDEN);
}

fn award_present(payload: &Value, tournament: i64) -> bool {
    payload["season_summaries"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|season| {
            season["tournaments"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|row| {
                    row["tournament"]["id"] == tournament
                        && row["team_results"]
                            .as_array()
                            .is_some_and(|rows| !rows.is_empty())
                })
        })
}

#[tokio::test]
async fn hidden_team_results_do_not_reveal_the_other_member_or_remove_public_standings() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let router = support::router(pool.clone());
    let (result, event) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT CAST(r.id AS BIGINT),CAST(r.tournament_id AS BIGINT) FROM core_teamresult r
         JOIN core_tournament t ON t.id=r.tournament_id
         WHERE r.team_id=6719 AND r.place>0 AND t.season='2025' ORDER BY t.date DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let detail = |id| format!("/api/debaters/{id}/detail/");
    let before = support::send(
        &router,
        "GET",
        &detail(5270),
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(before.0, StatusCode::OK);
    let before: Value = serde_json::from_str(&before.2).unwrap();
    assert!(award_present(&before, event));

    sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES($1,5270)")
        .bind(result).execute(&pool).await.unwrap();
    let protected = support::send(
        &router,
        "GET",
        &detail(5270),
        &[("accept", "application/json")],
        "",
    )
    .await;
    let partner = support::send(
        &router,
        "GET",
        &detail(5829),
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(protected.0, StatusCode::OK);
    assert_eq!(partner.0, StatusCode::OK);
    let protected: Value = serde_json::from_str(&protected.2).unwrap();
    let partner: Value = serde_json::from_str(&partner.2).unwrap();
    assert!(!award_present(&protected, event));
    assert!(award_present(&partner, event));
    let matches = partner["season_summaries"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|season| season["tournaments"].as_array().unwrap())
        .filter(|row| row["tournament"]["id"] == event);
    assert!(
        !matches
            .map(|row| row["team"]["id"].as_i64())
            .any(|id| id == Some(6719))
    );

    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM core_teamresult WHERE id=$1 AND counts_for_points"
        )
        .bind(result)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
}

#[tokio::test]
async fn result_visibility_is_per_award_across_public_profiles_and_team_history() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_user(&pool, "visibility-reader").await;
    let school = support::school(&pool, "Tournament Visibility University").await;
    let first = support::profile(&pool, "Casey Hidden", school, Some("2025")).await;
    let partner = support::profile(&pool, "Morgan Visible", school, Some("2025")).await;
    let event = support::tournament(&pool, "Privacy Invitational", school).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic) VALUES
        (1,'Mixed Visibility Team','',FALSE),(2,'Other Team','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2)")
        .bind(first)
        .bind(partner)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,
                                 import_origin,metadata,round_label,stage)
         VALUES (1,1,1,2,$1,'','manual','{}','P1','prelim')",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let varsity: i64 = sqlx::query_scalar(
        "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
         VALUES ($1,1,1,1,FALSE,TRUE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_toty (team_id,season,points,place,tied,marker_one,marker_two,marker_three,
                                marker_four,marker_five,marker_six,tournament_one_id)
         VALUES (1,'2025',12,1,FALSE,12,0,0,0,0,0,$1)",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let app = support::router(pool.clone());
    let api = async |path: &str| {
        let (status, _, body) =
            support::send(&app, "GET", path, &[("accept", "application/json")], "").await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_str::<Value>(&body).unwrap()
    };
    let profile = |id| format!("/api/debaters/{id}/detail/");
    let team_path = "/api/teams/1/detail/";
    for id in [first, partner] {
        let before = api(&profile(id)).await;
        assert_eq!(
            before["season_summaries"][0]["tournaments"][0]["team"]["id"],
            1
        );
        assert_eq!(before["teams"][0]["team"]["id"], 1);
    }
    sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES ($1,$2)")
        .bind(varsity).bind(first).execute(&pool).await.unwrap();
    let (reader, _) = Browser::signin_as(&app, "visibility-reader", false, "/").await;
    for auth in [None, Some(reader.cookie.as_str())] {
        let headers = auth.map(|value| [("cookie", value)]);
        for suffix in ["", "?all=1"] {
            for (path, exposed) in [
                (format!("/core/debaters/{first}{suffix}"), false),
                (format!("/core/debaters/{partner}{suffix}"), true),
                (format!("/core/teams/1{suffix}"), false),
            ] {
                let (status, _, html) = support::send(
                    &app,
                    "GET",
                    &path,
                    headers.as_ref().map_or(&[], |value| value.as_slice()),
                    "",
                )
                .await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(html.contains("Privacy Invitational"), exposed);
                if exposed {
                    assert!(!html.contains("Casey Hidden"));
                    assert!(!html.contains("Mixed Visibility Team"));
                }
                assert!(!html.contains("Manage Team Results"));
            }
        }
    }
    let hidden = api(&profile(first)).await;
    assert_eq!(hidden["season_summaries"], serde_json::json!([]));
    assert_eq!(hidden["teams"], serde_json::json!([]));
    assert_eq!(hidden["standings"]["toty"], serde_json::json!([]));
    let visible = api(&profile(partner)).await;
    let tournament_row = &visible["season_summaries"][0]["tournaments"][0];
    assert!(tournament_row["team"].is_null());
    assert!(tournament_row["team_results"][0]["team"].is_null());
    assert_eq!(tournament_row["team_results"][0]["place"], 1);
    assert_eq!(tournament_row["tab_card"], serde_json::json!([]));
    assert_eq!(tournament_row["record"], "");
    assert_eq!(visible["teams"], serde_json::json!([]));
    let team = api(team_path).await;
    assert_eq!(team["tournaments"], serde_json::json!([]));
    assert_eq!(team["toty_history"][0]["points"].as_f64(), Some(12.0));
    assert_eq!(team["toty_history"][0]["markers"], serde_json::json!([]));
    let retained: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM core_round r JOIN core_teamresult a
         ON a.team_id=r.gov_id AND a.tournament_id=r.tournament_id
         WHERE a.id=$1 AND a.place=1 AND a.counts_for_points",
    )
    .bind(varsity)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retained, 1);

    sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES ($1,$2)")
        .bind(varsity).bind(partner).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
                VALUES ($1,1,0,2,FALSE,TRUE)")
        .bind(event).execute(&pool).await.unwrap();
    let novice = api(&profile(first)).await;
    let awards = &novice["season_summaries"][0]["tournaments"][0]["team_results"];
    assert_eq!(awards.as_array().unwrap().len(), 1);
    assert_eq!(awards[0]["place"], 2);
    sqlx::query("DELETE FROM core_teamresult_hidden_from_debaters WHERE teamresult_id=$1")
        .bind(varsity)
        .execute(&pool)
        .await
        .unwrap();
    let restored = api(&profile(first)).await;
    let restored = &restored["season_summaries"][0]["tournaments"][0];
    assert_eq!(restored["team"]["id"], 1);
    assert_eq!(restored["team_results"].as_array().unwrap().len(), 2);
    assert_eq!(api(&profile(partner)).await["teams"][0]["team"]["id"], 1);
}

#[tokio::test]
async fn hidden_speaker_awards_keep_standings_totals_and_other_divisions_public() {
    let (_directory, pool) = support::empty_sqlite().await;
    let school = support::school(&pool, "Visibility University").await;
    let debater = support::profile(&pool, "Casey Speaker", school, Some("2025")).await;
    let tournament = support::tournament(&pool, "Visibility Open", school).await;
    let varsity: i64 = sqlx::query_scalar(
        "INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES ($1,$2,1,1,FALSE,TRUE,TRUE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(debater)
    .bind(tournament)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_soty (debater_id,season,points,place,tied,marker_one,marker_two,marker_three,
         marker_four,marker_five,marker_six,tournament_one_id)
         VALUES ($1,'2025',10,1,FALSE,10,0,0,0,0,0,$2)",
    )
    .bind(debater)
    .bind(tournament)
    .execute(&pool)
    .await
    .unwrap();

    let app = support::router(pool.clone());
    let path = format!("/api/debaters/{debater}/detail/");
    let get = async || {
        let (status, _, body) =
            support::send(&app, "GET", &path, &[("accept", "application/json")], "").await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_str::<Value>(&body).unwrap()
    };
    let hidden = get().await;
    assert_eq!(hidden["season_summaries"], serde_json::json!([]));
    let soty = &hidden["standings"]["soty"][0];
    assert_eq!(soty["points"].as_f64(), Some(10.0));
    assert_eq!(soty["markers"], serde_json::json!([]));

    let novice: i64 = sqlx::query_scalar(
        "INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES ($1,$2,0,2,FALSE,TRUE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(debater)
    .bind(tournament)
    .fetch_one(&pool)
    .await
    .unwrap();
    let award_ids = |profile: &Value| {
        let event = &profile["season_summaries"][0]["tournaments"][0];
        assert_eq!(event["tournament"]["id"], tournament);
        event["speaker_results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|award| award["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(award_ids(&get().await), [novice]);

    sqlx::query("UPDATE core_speakerresult SET hidden_from_profile=FALSE WHERE id=$1")
        .bind(varsity)
        .execute(&pool)
        .await
        .unwrap();
    let public = get().await;
    let mut awards = award_ids(&public);
    awards.sort_unstable();
    assert_eq!(awards, [varsity, novice]);
    let soty = &public["standings"]["soty"][0];
    assert_eq!(soty["points"].as_f64(), Some(10.0));
    assert_eq!(soty["markers"][0]["tournament"]["id"], tournament);
}

pub(super) async fn exercise_results_and_rankings(
    pool: AnyPool,
    memcached: Option<std::net::SocketAddr>,
) {
    let existing = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_user WHERE username='tab'",
    )
    .fetch_optional(&pool)
    .await
    .unwrap();
    if existing.is_none() {
        support::create_staff(&pool).await;
    }
    let [(first, school), _] = fixture_members(&pool).await;
    let second = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_debater
         WHERE school_id=$1 AND id<>$2 AND NOT (temporary OR synthetic)
         ORDER BY id LIMIT 1",
    )
    .bind(school)
    .bind(first)
    .fetch_one(&pool)
    .await
    .unwrap();
    let tournament = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_tournament (name,manual_name,short_name,date,season,host_id,num_rounds,
         num_teams,num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
         qual_type,autoqual_bar,name_suffix,online_qual_points)
         VALUES ('Native fixture tournament','Native fixture tournament','','2026-10-15','2026',$1,
         5,60,0,120,0,TRUE,FALSE,TRUE,TRUE,0,1,0,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(school)
    .fetch_one(&pool)
    .await
    .unwrap();
    let id = tournament.to_string();
    let debater_one = first.to_string();
    let debater_two = second.to_string();
    let worker = || {
        let mut state = support::state(pool.clone());
        if let Some(address) = memcached {
            assert!(address.ip().is_loopback());
            state = state.with_memcached(address);
        }
        black_rod::app(state)
    };
    let reader = worker();
    let url = "/api/standings/?season=2026&board=toty";
    let standings = || async {
        let (status, _, body) =
            support::send(&reader, "GET", url, &[("accept", "application/json")], "").await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_str::<Value>(&body).unwrap()
    };
    assert_eq!(
        standings().await["standings"]["toty"],
        serde_json::json!([])
    );
    let router = worker();
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let path = "/core/tournaments/data_entry";
    let mut result = std::collections::BTreeMap::from([
        ("tournament", id.as_str()),
        ("varsity_teams-TOTAL_FORMS", "1"),
        ("varsity_teams-INITIAL_FORMS", "0"),
        ("varsity_teams-0-debater_one", &debater_one),
        ("varsity_teams-0-debater_two", &debater_two),
        ("varsity_teams-0-ORDER", "1"),
        ("varsity_teams-0-counts_for_points", "on"),
        ("varsity_speakers-TOTAL_FORMS", "1"),
        ("varsity_speakers-INITIAL_FORMS", "0"),
        ("varsity_speakers-0-speaker", &debater_one),
        ("varsity_speakers-0-ORDER", "1"),
        ("varsity_speakers-0-counts_for_points", "on"),
        ("novice_teams-TOTAL_FORMS", "0"),
        ("novice_teams-INITIAL_FORMS", "0"),
        ("novice_speakers-TOTAL_FORMS", "0"),
        ("novice_speakers-INITIAL_FORMS", "0"),
        ("unplaced_teams-TOTAL_FORMS", "0"),
        ("unplaced_teams-INITIAL_FORMS", "0"),
    ]);
    let submitted = browser
        .submit(
            &router,
            path,
            &result
                .iter()
                .map(|(&key, &val)| (key, val))
                .collect::<Vec<_>>(),
        )
        .await;
    assert_eq!(
        submitted.0,
        StatusCode::FOUND,
        "{}",
        submitted.2.chars().take(400).collect::<String>()
    );

    let (saved, team) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT CAST(id AS BIGINT), CAST(team_id AS BIGINT) FROM core_teamresult
         WHERE tournament_id=$1 AND place=1 AND counts_for_points",
    )
    .bind(tournament)
    .fetch_one(&pool)
    .await
    .unwrap();
    let speaker: i64 = sqlx::query_scalar(
        "SELECT CAST(debater_id AS BIGINT) FROM core_speakerresult WHERE tournament_id=$1
         AND type_of_place=1 AND place=1 AND counts_for_points",
    )
    .bind(tournament)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(speaker, first);
    assert_eq!(sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_toty WHERE season='2026' AND team_id=$1 AND points>0 AND tournament_one_id=$2",
    ).bind(team).bind(tournament).fetch_one(&pool).await.unwrap(), 1);
    assert_eq!(sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_soty WHERE season='2026' AND debater_id=$1 AND points>0 AND tournament_one_id=$2",
    ).bind(first).bind(tournament).fetch_one(&pool).await.unwrap(), 1);

    if memcached.is_some() {
        let published = standings().await;
        assert_eq!(published["standings"]["toty"][0]["team"]["id"], team);
    }

    sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES ($1,$2)")
        .bind(saved).bind(first).execute(&pool).await.unwrap();
    result.insert("varsity_teams-TOTAL_FORMS", "2");
    result.extend([
        ("varsity_teams-1-debater_one", debater_one.as_str()),
        ("varsity_teams-1-debater_two", debater_two.as_str()),
        ("varsity_teams-1-ORDER", "1"),
        ("varsity_teams-1-counts_for_points", "on"),
    ]);
    let invalid = browser
        .submit(&router, path, &result.into_iter().collect::<Vec<_>>())
        .await;
    assert_eq!(
        invalid.0,
        StatusCode::BAD_REQUEST,
        "{}",
        invalid.2.chars().take(400).collect::<String>()
    );
    assert_eq!(sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_teamresult_hidden_from_debaters WHERE teamresult_id=$1 AND debater_id=$2",
    ).bind(saved).bind(first).fetch_one(&pool).await.unwrap(), 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM core_teamresult WHERE tournament_id=$1 AND id=$2"
        )
        .bind(tournament)
        .bind(saved)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
}

#[tokio::test]
async fn sqlite_result_entry_rebuilds_awards_and_preserves_results_on_rollback() {
    let (_directory, pool) = support::sqlite_fixture().await;
    exercise_results_and_rankings(pool, None).await;
}

#[tokio::test]
async fn oauth_round_trip_preserves_continuation_expiry_and_granted_video_access() {
    use axum::{
        Form, Json,
        routing::{get, post},
    };
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let (_directory, pool) = support::sqlite_fixture().await;
    let user = support::create_staff(&pool).await;
    sqlx::query("INSERT INTO socialaccount_socialaccount (provider,uid,last_login,date_joined,user_id,extra_data)
        VALUES ('apdaonline','77777',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,$1,'{}')")
        .bind(user).execute(&pool).await.unwrap();

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let can_view = Arc::new(AtomicBool::new(true));
    let linked_account = Arc::new(AtomicBool::new(true));
    let provider_access = Arc::clone(&can_view);
    let provider_account = Arc::clone(&linked_account);
    let provider = Router::new().route("/oauth/token", post(
        |Form(fields): Form<std::collections::HashMap<String,String>>| async move {
            assert_eq!(fields["code"], "fixture-code");
            assert_eq!(fields["grant_type"], "authorization_code");
            assert_eq!(fields["redirect_uri"], "http://127.0.0.1/accounts/apdaonline/login/callback/");
            Json(json!({"access_token":"fixture-token","refresh_token":"fixture-refresh","expires_in":60}))
        }
    )).route("/oauth/me/", get(move |headers: HeaderMap| async move {
        assert_eq!(headers[header::AUTHORIZATION], "Bearer fixture-token");
        let roles = if provider_access.load(Ordering::Relaxed) { vec!["private_side_viewer"] } else { Vec::new() };
        let (id, name, email, display) = if provider_account.load(Ordering::Relaxed) {
            (77777, "tab", "tab@example.invalid", "Fixture Staff")
        } else {
            (77778, "new-member", "new-member@example.invalid", "New Member")
        };
        Json(json!({"ID":id,"user_nicename":name,"user_email":email,"display_name":display,"user_roles":roles}))
    }));
    let server = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let oauth = black_rod::OAuth::new(
        "fixture-client".to_owned(),
        "fixture-secret".to_owned(),
        Some(base.clone()),
    )
    .unwrap();
    let router = black_rod::app(support::state(pool.clone()).with_oauth(oauth));

    let (status, headers, _) = support::send(&router, "GET", "/auth/login/", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    let (token, _) = cookie(&headers, "csrftoken").unwrap();
    let client = Browser {
        cookie: format!("csrftoken={token}"),
        csrf: token.to_owned(),
    };
    for (remember, allowed, linked) in [
        (false, true, true),
        (true, false, true),
        (false, true, false),
    ] {
        can_view.store(allowed, Ordering::Relaxed);
        linked_account.store(linked, Ordering::Relaxed);
        let next = if linked {
            "/admin/"
        } else {
            "/accounts/email/"
        };
        let (status, headers, _) = client
            .submit(
                &router,
                "/auth/login/",
                &[
                    ("provider", "apdaonline"),
                    ("remember", if remember { "on" } else { "" }),
                    ("next", next),
                ],
            )
            .await;
        assert_eq!(status, StatusCode::FOUND);
        let authorization = url::Url::parse(headers[header::LOCATION].to_str().unwrap()).unwrap();
        assert_eq!(authorization.path(), "/oauth/authorize");
        assert!(authorization.as_str().starts_with(&base));
        let params = authorization
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(params["response_type"], "code");
        assert_eq!(
            params["redirect_uri"],
            "http://127.0.0.1/accounts/apdaonline/login/callback/"
        );
        let state = authorization
            .query_pairs()
            .find(|(name, _)| name == "state")
            .unwrap()
            .1;
        let pending = cookie(&headers, "sessionid").unwrap().0;
        let callback =
            format!("/accounts/apdaonline/login/callback/?code=fixture-code&state={state}");
        let anonymous = support::send(&router, "GET", &callback, &[], "").await;
        assert_eq!(anonymous.0, StatusCode::UNAUTHORIZED);
        assert!(cookie(&anonymous.1, "sessionid").is_none());

        let (status, headers, _) = support::send(
            &router,
            "GET",
            &callback,
            &[("cookie", &format!("csrftoken={token}; sessionid={pending}"))],
            "",
        )
        .await;
        assert_eq!(status, StatusCode::FOUND);
        assert_eq!(headers[header::LOCATION], next);
        let (session, details) = cookie(&headers, "sessionid").unwrap();
        assert_eq!(details.contains("Max-Age=2592000"), remember);
        assert_eq!(
            support::send(
                &router,
                "GET",
                next,
                &[("cookie", &format!("sessionid={session}"))],
                ""
            )
            .await
            .0,
            StatusCode::OK
        );
        let (owner, access, name) = sqlx::query_as::<_, (i64, i64, String)>(
            "SELECT CAST(u.id AS BIGINT),CAST(CASE WHEN u.can_view_private_videos THEN 1 ELSE 0 END AS BIGINT),u.username
             FROM core_user u JOIN socialaccount_socialaccount s ON s.user_id=u.id
             WHERE s.provider='apdaonline' AND s.uid=$1",
        ).bind(if linked { "77777" } else { "77778" }).fetch_one(&pool).await.unwrap();
        assert_eq!(access, i64::from(allowed));
        if linked {
            assert_eq!(owner, user);
        } else {
            assert_ne!(owner, user);
            assert_eq!(name, "new-member");
        }
    }
    let local = support::create_user(&pool, "local-video-access").await;
    sqlx::query("UPDATE core_user SET can_view_private_videos=TRUE WHERE id=$1")
        .bind(local)
        .execute(&pool)
        .await
        .unwrap();
    Browser::signin_as(&router, "local-video-access", false, "/").await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM core_user WHERE id=$1 AND can_view_private_videos"
        )
        .bind(local)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    server.abort();
}

#[tokio::test]
async fn scheduling_workspace_uploads_versioned_inputs_and_retains_browser_output() {
    use serde_json::json;
    use std::fmt::Write;

    let (_directory, pool) = support::sqlite_fixture().await;
    let operator = support::create_staff(&pool).await;
    let ordinary = support::create_user(&pool, "scheduling-ordinary").await;
    sqlx::query("UPDATE core_user SET is_staff=TRUE WHERE id=$1")
        .bind(ordinary)
        .execute(&pool)
        .await
        .unwrap();
    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let dashboard = "/core/admin/scheduling/";
    let data_url = "/core/admin/scheduling/workspace-data/";
    let save_url = "/core/admin/scheduling/save-browser-run/";
    assert_eq!(
        support::send(&router, "GET", data_url, &[], "").await.0,
        StatusCode::FOUND
    );
    let (staff, _) = Browser::signin_as(&router, "scheduling-ordinary", false, "/").await;
    assert_eq!(staff.get(&router, dashboard).await.0, StatusCode::FORBIDDEN);
    let (status, _, page) = browser.get(&router, dashboard).await;
    assert_eq!(status, StatusCode::OK);
    for label in [
        "Scheduling",
        "Configuration",
        "Scheduling Runs",
        "Run Scheduler",
        "Central school on 2-tournament weekend",
        "workspace-data",
        "save-browser-run",
    ] {
        assert!(page.contains(label), "{label}");
    }
    let previous = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(version AS BIGINT) FROM core_schedulerworkspace WHERE name='default'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let mut form = String::new();
    for (name, value) in [
        ("csrfmiddlewaretoken", browser.csrf.clone()),
        ("action", "upload_csv".to_owned()),
        ("workspace_version", previous.to_string()),
    ] {
        write!(
            form,
            "--fixture\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        )
        .unwrap();
    }
    let schools = ",,,,,9/19-9/20,9/26-9/27\n,,,,# of Tournaments,1,1\nSchool Name,Region,Desired Tournaments,Priority,Tags,,\nAlpha,North,1,1,,Rank 1,Rank 2\nBeta,South,1,1,Unopposed,Rank 2,Rank 1\n";
    let dates = ",# of Tournaments,Tags\n9/19-9/20,1,\n9/26-9/27,1,Unopposed\n";
    for (name, file, contents) in [
        ("schools_csv", "schools.csv", schools),
        ("dates_csv", "dates.csv", dates),
    ] {
        write!(form, "--fixture\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: text/csv\r\n\r\n{contents}\r\n").unwrap();
    }
    form.push_str("--fixture--\r\n");
    let (status, _, _) = support::send(
        &router,
        "POST",
        dashboard,
        &[
            ("cookie", &browser.cookie),
            ("content-type", "multipart/form-data; boundary=fixture"),
            ("origin", "http://127.0.0.1"),
        ],
        &form,
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    let (status, _, body) = browser.get(&router, data_url).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let snapshot: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(snapshot["workspace"]["version"], previous + 1);
    assert_eq!(snapshot["workspace"]["summary"]["school_count"], 2);
    assert_eq!(snapshot["workspace"]["summary"]["date_count"], 2);
    assert_eq!(snapshot["workspace"]["summary"]["active_date_count"], 2);
    assert_eq!(snapshot["workspace"]["summary"]["scenario_count"], 1);
    assert_eq!(snapshot["success"], true);
    assert_eq!(snapshot["workspace"]["schools_filename"], "schools.csv");
    assert_eq!(snapshot["workspace"]["dates_filename"], "dates.csv");
    assert_eq!(snapshot["workspace"]["schools_csv"], schools);
    assert_eq!(snapshot["workspace"]["dates_csv"], dates);
    assert_eq!(
        snapshot["workspace"]["settings"]["central_on_two_tournament_weekend_penalty"],
        0
    );

    let mut run = json!({"workspace_version":previous,"status":"completed",
        "settings_snapshot":{"max_workers":1},"result":{"best_seed":7,"best_penalty":123},
        "output_text":"Total Penalty: 123 Seed: 7"});
    let save = |payload: String| {
        let router = router.clone();
        let session = browser.cookie.clone();
        let csrf = browser.csrf.clone();
        async move {
            support::send(
                &router,
                "POST",
                save_url,
                &[
                    ("cookie", &session),
                    ("x-csrftoken", &csrf),
                    ("content-type", "application/json"),
                    ("origin", "http://127.0.0.1"),
                ],
                &payload,
            )
            .await
        }
    };
    assert_eq!(save(run.to_string()).await.0, StatusCode::CONFLICT);
    run["workspace_version"] = json!(previous + 1);
    let (status, _, body) = save(run.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(saved["success"], true);
    let id = saved["run_id"].as_i64().unwrap();
    let stored: (String, i64, i64) = sqlx::query_as(
        "SELECT status,CAST(created_by_id AS BIGINT),CAST(json_extract(result,'$.best_seed') AS BIGINT)
         FROM core_schedulingrun WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, ("completed".into(), operator, 7));
    let (status, headers, body) = browser
        .get(
            &router,
            &format!("/core/admin/scheduling/runs/{id}/output/"),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment")
    );
    assert_eq!(body, "Total Penalty: 123 Seed: 7");
}

const MITTAB_UPLOAD: &str = "/core/tournaments/mittab_bundle/upload";

async fn upload_mittab_bundle(
    router: &Router,
    browser: &Browser,
    event: i64,
    bundle: &Value,
) -> (StatusCode, HeaderMap, String) {
    let body = format!(
        "--fixture\r\nContent-Disposition: form-data; name=\"csrfmiddlewaretoken\"\r\n\r\n{}\r\n\
         --fixture\r\nContent-Disposition: form-data; name=\"tournament\"\r\n\r\n{event}\r\n\
         --fixture\r\nContent-Disposition: form-data; name=\"bundle_file\"; filename=\"results.json\"\r\n\
         Content-Type: application/json\r\n\r\n{bundle}\r\n--fixture--\r\n",
        browser.csrf,
    );
    support::send(
        router,
        "POST",
        MITTAB_UPLOAD,
        &[
            ("cookie", &browser.cookie),
            ("content-type", "multipart/form-data; boundary=fixture"),
            ("origin", "http://127.0.0.1"),
        ],
        &body,
    )
    .await
}

#[tokio::test]
async fn mittab_bundle_upload_checks_permissions_results_and_legacy_identity_resolution() {
    use serde_json::json;

    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let editor_id = support::create_user(&pool, "tournament-editor").await;
    sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
        SELECT $1,p.id FROM auth_permission p JOIN django_content_type c ON c.id=p.content_type_id
        WHERE c.app_label='core' AND p.codename='change_tournament'",
    )
    .bind(editor_id)
    .execute(&pool)
    .await
    .unwrap();
    let host = support::school(&pool, "Legacy Bundle Host").await;
    let other_school = support::school(&pool, "Unrelated College").await;
    let event = support::tournament(&pool, "Legacy Bundle Open", host).await;
    let no_results = support::tournament(&pool, "Before Results Open", host).await;
    let competing = support::profile(&pool, "Avery Matched", host, Some("2025")).await;
    let other = support::profile(&pool, "Avery Matched", other_school, Some("2025")).await;
    let synthetic_duplicate = support::profile(&pool, "Blair Exact", host, Some("2025")).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(synthetic_duplicate)
        .execute(&pool)
        .await
        .unwrap();
    let exact = support::profile(&pool, "Blair Exact", host, Some("2025")).await;
    let explicit = support::profile(&pool, "Casey Verified", host, Some("2025")).await;
    let namesake = support::profile(&pool, "Drew Imported", host, Some("1999")).await;
    sqlx::query("UPDATE core_debater SET recovered=TRUE WHERE id IN ($1,$2)")
        .bind(namesake)
        .bind(competing)
        .execute(&pool)
        .await
        .unwrap();
    let team: i64 = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ('Existing Result','',FALSE) RETURNING CAST(id AS BIGINT)",
    ).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
        .bind(team)
        .bind(competing)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_teamresult
        (tournament_id,team_id,type_of_place,place,counts_for_points,ghost_points)
        VALUES ($1,$2,1,-1,TRUE,FALSE)",
    )
    .bind(event)
    .bind(team)
    .execute(&pool)
    .await
    .unwrap();

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (editor, _) = Browser::signin_as(&app, "tournament-editor", false, "/").await;
    let detail = format!("/core/tournaments/{event}");
    let upload_page = format!("{MITTAB_UPLOAD}?tournament={event}");
    let detail_page = admin.get(&app, &detail).await;
    assert_eq!(detail_page.0, StatusCode::OK);
    assert!(detail_page.2.contains("Upload Mit-Tab Bundle (deprecated)"));
    assert!(detail_page.2.contains(&upload_page));
    let form = admin.get(&app, &upload_page).await;
    assert_eq!(form.0, StatusCode::OK);
    assert!(form.2.contains("Upload Mit-Tab Bundle: Legacy Bundle Open"));
    assert!(form.2.contains("Deprecated:"));
    assert!(!editor.get(&app, &detail).await.2.contains(MITTAB_UPLOAD));
    assert_eq!(
        editor.get(&app, &upload_page).await.0,
        StatusCode::FORBIDDEN
    );

    let round = |key: &str, number, external_id| {
        json!({
            "import_key":key,"round_number":number,"stage":"prelim","victor":1,
            "gov":{"debater_ids":[external_id,12],"source_names":["Avery Matched","Blair Exact"]},
            "opp":{"debater_ids":[21,22],"source_names":["Casey Verified","Drew Imported"]},
            "judges":[{"original_name":"Fixture Chair","is_chair":true}]
        })
    };
    let legacy = json!({
        "source":"mit_tab_black_rod_bundle","schema_version":1,
        "schools":[{"id":1,"name":"Unmatched Bundle College"},{"id":2,"apda_id":host,"name":"Legacy Bundle Host"}],
        "debaters":[{"id":-1,"name":"Avery Matched","school_id":1},
                    {"id":11,"name":"Avery Matched","school_id":2},
                    {"id":12,"name":"Blair Exact","school_id":2},
                    {"id":21,"apda_id":explicit,"name":"Casey Verified","school_id":2},
                    {"id":22,"name":"Drew Imported","school_id":2}],
        "rounds":[round("legacy:1",1,-1),round("legacy:2",2,11)]
    });
    let forbidden = upload_mittab_bundle(&app, &editor, event, &legacy).await;
    assert_eq!(forbidden.0, StatusCode::FORBIDDEN);
    let too_early = upload_mittab_bundle(&app, &admin, no_results, &legacy).await;
    assert_eq!(too_early.0, StatusCode::OK);
    assert!(too_early.2.contains(
        "Results must be imported for this tournament before uploading a Mit-Tab bundle."
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_tournamentimport")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    let saved = upload_mittab_bundle(&app, &admin, event, &legacy).await;
    assert_eq!(saved.0, StatusCode::FOUND, "{}", saved.2);
    assert_eq!(saved.1[header::LOCATION], detail);
    let governors: Vec<(String,i64,i64)> = sqlx::query_as(
        "SELECT r.import_key,CAST(a.debater_id AS BIGINT),CAST(b.debater_id AS BIGINT)
         FROM core_round r JOIN core_importedroundmetadata m ON m.round_id=r.id
         JOIN core_debateralias a ON a.id=m.gov_1_alias_id JOIN core_debateralias b ON b.id=m.gov_2_alias_id
         WHERE r.tournament_id=$1 ORDER BY r.import_key",
    ).bind(event).fetch_all(&pool).await.unwrap();
    assert_eq!(
        governors,
        [
            ("legacy:1".into(), competing, exact),
            ("legacy:2".into(), competing, exact)
        ]
    );
    let government = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(x.debater_id AS BIGINT) FROM core_team_debaters x JOIN core_round r
         ON r.gov_id=x.team_id WHERE r.tournament_id=$1 ORDER BY r.import_key,x.debater_id",
    )
    .bind(event)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(government, [competing, exact, competing, exact]);
    assert!(!government.contains(&other) && !government.contains(&synthetic_duplicate));
    let provenance: (i64,i64,i64) = sqlx::query_as(
        "SELECT
         (SELECT COUNT(*) FROM core_round r JOIN core_importedroundmetadata m ON m.round_id=r.id
             JOIN core_debateralias a ON a.id=m.opp_2_alias_id JOIN core_debater d ON d.id=a.debater_id
             WHERE r.tournament_id=$1 AND d.synthetic AND NOT d.temporary AND a.source_name='Drew Imported'),
         (SELECT COUNT(*) FROM core_importedroundjudge j JOIN core_judge p ON p.id=j.judge_id
             WHERE p.source_tournament_id=$1 AND j.original_name='Fixture Chair' AND j.is_chair),
         (SELECT COUNT(*) FROM core_tournamentimport WHERE tournament_id=$1 AND import_type='mittab_bundle'
             AND original_file_name='results.json')"
    ).bind(event).fetch_one(&pool).await.unwrap();
    assert_eq!(provenance, (2, 2, 1));
}

#[tokio::test]
async fn mittab_bundle_upload_reuses_solo_rosters_and_preserves_valid_rounds_on_partial_reimport() {
    use serde_json::json;

    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let event = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(t.id AS BIGINT) FROM core_tournament t
         WHERE EXISTS (SELECT 1 FROM core_teamresult r WHERE r.tournament_id=t.id)
         AND NOT EXISTS (SELECT 1 FROM core_round r WHERE r.tournament_id=t.id)
         ORDER BY t.id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let [(first, first_school), (second, second_school)] = fixture_members(&pool).await;
    let first_partner =
        support::profile(&pool, "Bundle GovPartner", first_school, Some("2025")).await;
    let second_partner =
        support::profile(&pool, "Bundle OppPartner", second_school, Some("2025")).await;
    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let round = |name: &str, number, gov_solo, opp_solo| {
        json!({
            "import_key":name,"round_number":number,"stage":"prelim","victor":1,
            "gov":if gov_solo { json!({"debater_ids":[1],"source_names":["First source name"]}) }
                  else { json!({"debater_ids":[1,3],"source_names":["First source name","Gov Partner"]}) },
            "opp":if opp_solo { json!({"debater_ids":[2],"source_names":["Second source name"]}) }
                  else { json!({"debater_ids":[2,4],"source_names":["Second source name","Opp Partner"]}) }
        })
    };
    let mut bundle = json!({
        "source":"mit_tab_black_rod_bundle", "schema_version":1, "schools":[],
        "debaters":[{"id":1,"apda_id":first,"name":"First source name"},
                    {"id":2,"apda_id":second,"name":"Second source name"},
                    {"id":3,"apda_id":first_partner,"name":"Gov Partner"},
                    {"id":4,"apda_id":second_partner,"name":"Opp Partner"}],
        "rounds":[round("fixture:1", 1, false, false),round("fixture:2", 2, false, false),
                  round("fixture:3", 3, true, true)]
    });

    let upload =
        async |bundle: &Value| upload_mittab_bundle(&router, &browser, event, bundle).await;
    let rows = || {
        sqlx::query_as::<_, (String, i64, i64)>(
            "SELECT import_key,CAST(gov_id AS BIGINT),CAST(opp_id AS BIGINT) FROM core_round
             WHERE tournament_id=$1 ORDER BY import_key",
        )
        .bind(event)
        .fetch_all(&pool)
    };
    assert_eq!(upload(&bundle).await.0, StatusCode::FOUND);
    let original = rows().await.unwrap();
    assert_eq!(original.len(), 3);
    assert_eq!(original[0].1, original[1].1);
    assert_eq!(original[0].2, original[1].2);

    let mut incomplete = round("fixture:2", 2, false, false);
    incomplete["opp"]["debater_ids"] = json!([]);
    incomplete["victor"] = json!(2);
    bundle["rounds"] = json!([incomplete]);
    assert_eq!(upload(&bundle).await.0, StatusCode::FOUND);
    assert_eq!(rows().await.unwrap(), original);

    bundle["rounds"] = json!([round("fixture:1", 1, true, false), incomplete]);
    assert_eq!(upload(&bundle).await.0, StatusCode::FOUND);
    let partial = rows().await.unwrap();
    assert_eq!(partial.len(), 2);
    assert_eq!(
        partial[0],
        ("fixture:1".into(), original[2].1, original[0].2)
    );
    assert_eq!(partial[1], original[1]);
    let preserved_victor: i64 = sqlx::query_scalar(
        "SELECT CAST(victor AS BIGINT) FROM core_round WHERE tournament_id=$1 AND import_key='fixture:2'",
    ).bind(event).fetch_one(&pool).await.unwrap();
    assert_eq!(preserved_victor, 1);

    let mut revised = round("fixture:1", 1, true, true);
    revised["label"] = json!("Revised solo round");
    bundle["rounds"] = json!([revised, incomplete]);
    assert_eq!(upload(&bundle).await.0, StatusCode::FOUND);
    let solo = rows().await.unwrap();
    assert_eq!(
        solo,
        [
            ("fixture:1".into(), original[2].1, original[2].2),
            original[1].clone()
        ]
    );
    for (side, two_person, solo_team, first_member) in [
        ("gov", original[0].1, solo[0].1, first),
        ("opp", original[0].2, solo[0].2, second),
    ] {
        let original_members: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM core_team_debaters WHERE team_id=$1")
                .bind(two_person)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(original_members, 2, "{side}");
        let membership: Vec<i64> = sqlx::query_scalar(
            "SELECT CAST(debater_id AS BIGINT) FROM core_team_debaters WHERE team_id=$1",
        )
        .bind(solo_team)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(membership, [first_member], "{side}");
    }
    let aliases: (i64,i64) = sqlx::query_as(
        "SELECT CAST(a.debater_id AS BIGINT),CAST(b.debater_id AS BIGINT)
         FROM core_round r JOIN core_importedroundmetadata m ON m.round_id=r.id
         JOIN core_debateralias a ON a.id=m.gov_1_alias_id JOIN core_debateralias b ON b.id=m.opp_1_alias_id
         WHERE r.tournament_id=$1 AND r.import_key='fixture:1' AND r.round_label='Revised solo round'
           AND m.gov_2_alias_id IS NULL AND m.opp_2_alias_id IS NULL"
    ).bind(event).fetch_one(&pool).await.unwrap();
    assert_eq!(aliases, (first, second));

    let duplicate = upload(&bundle).await;
    assert_eq!(duplicate.0, StatusCode::OK);
    assert!(
        duplicate
            .2
            .contains("This exact Mit-Tab bundle was already uploaded")
    );
    assert_eq!(rows().await.unwrap(), solo);
}

fn elo_controls(season: &str) -> [(&'static str, &str); 12] {
    [
        ("elo-season_start", season),
        ("elo-season_end", season),
        ("elo-active_season_start", season),
        ("elo-active_season_end", season),
        ("elo-min_rounds", "1"),
        ("elo-min_outrounds", "0"),
        ("elo-k_max", "40"),
        ("elo-k_min", "10"),
        ("elo-k_decay_scale", "75"),
        ("elo-initial_rating", "1500"),
        ("elo-higher_elo_win_share", "50"),
        ("elo-higher_elo_loss_share", "50"),
    ]
}

#[tokio::test]
async fn elo_paginates_rankings_for_users_with_exclusive_access() {
    let (_directory, pool) = support::empty_sqlite().await;
    let user = support::create_user(&pool, "elo-preview").await;
    let campus = support::school(&pool, "ELO University").await;
    let event = support::tournament(&pool, "ELO Open", campus).await;
    for round in 1_i64..=13 {
        let mut teams = Vec::new();
        for side in ["Government", "Opposition"] {
            let name = format!("{side} Team {round}");
            let team: i64 = sqlx::query_scalar(
                "INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE)
                 RETURNING CAST(id AS BIGINT)",
            )
            .bind(name)
            .fetch_one(&pool)
            .await
            .unwrap();
            for position in ["First", "Second"] {
                let name = format!("{side} {position} {round}");
                let debater = support::profile(&pool, &name, campus, Some("2025")).await;
                sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
                    .bind(team)
                    .bind(debater)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
            teams.push(team);
        }
        sqlx::query(
            "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,
             import_key,import_origin,metadata,round_label,stage)
             VALUES ($1,1,$2,$3,$4,'','','{}','R1','prelim')",
        )
        .bind(round)
        .bind(teams[0])
        .bind(teams[1])
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    }
    // The tab typed other names for the first pair, and the second profile has no name of its own.
    sqlx::raw_sql(
        "INSERT INTO core_debateralias (id,debater_id,source_name,normalized_name,created_at,updated_at)
         SELECT CASE last_name WHEN 'First 1' THEN 1 ELSE 2 END,id,'Typed ' || last_name,'',
            CURRENT_TIMESTAMP,CURRENT_TIMESTAMP
         FROM core_debater WHERE first_name='Government' AND last_name IN ('First 1','Second 1');
         INSERT INTO core_importedroundmetadata (round_id,raw_result_code,raw_outcome_text,gov_1_alias_id,gov_2_alias_id)
         SELECT id,'','',1,2 FROM core_round WHERE round_number=1;
         UPDATE core_debater SET first_name='',last_name=''
         WHERE first_name='Government' AND last_name='Second 1'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let app = support::router(pool.clone());
    let path = "/core/elo/";
    let (preview, _) = Browser::signin_as(&app, "elo-preview", false, "/").await;
    assert_eq!(preview.get(&app, path).await.0, StatusCode::FORBIDDEN);
    let granted = sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
         SELECT $1,id FROM auth_permission WHERE codename='exclusive_pre_access'",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(granted.rows_affected(), 1);
    assert_eq!(preview.get(&app, path).await.0, StatusCode::OK);
    assert_eq!(
        preview.submit(&app, path, &elo_controls("2025")).await.0,
        StatusCode::OK
    );

    let mut names = Vec::new();
    for (page, expected_ranks, expected_link) in [
        ("?page=1", 1_i64..=50, "?page=2"),
        ("?page=2", 51..=52, "?page=1"),
    ] {
        let (status, _, markup) = preview.get(&app, &format!("{path}{page}")).await;
        assert_eq!(status, StatusCode::OK);
        let markup = scraper::Html::parse_document(&markup);
        let people = scraper::Selector::parse("#elo-rankings-table td:nth-child(2) a").unwrap();
        names.extend(
            markup
                .select(&people)
                .map(|link| link.text().collect::<String>()),
        );
        let rows = scraper::Selector::parse("#elo-rankings-table tbody tr td:first-child").unwrap();
        let ranks: Vec<i64> = markup
            .select(&rows)
            .map(|cell| cell.attr("data-sort-value").unwrap().parse().unwrap())
            .collect();
        assert_eq!(ranks, expected_ranks.collect::<Vec<_>>());
        let links =
            scraper::Selector::parse("nav[aria-label='ELO rankings pagination'] a").unwrap();
        assert_eq!(
            markup
                .select(&links)
                .filter_map(|link| link.attr("href"))
                .collect::<Vec<_>>(),
            [expected_link]
        );
    }
    assert_eq!(names.len(), 52);
    assert!(names.contains(&"Government First 1".to_owned()));
    assert!(names.contains(&"Typed Second 1".to_owned()));
    assert!(!names.contains(&"Typed First 1".to_owned()));
}

#[tokio::test]
async fn elo_season_sliders_clamp_early_records_and_default_to_2018_when_available() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = support::school(&pool, "Season Range School").await;
    let archived = support::tournament(&pool, "Archived Open", campus).await;
    sqlx::query("UPDATE core_tournament SET season='2003',date='2003-10-12' WHERE id=$1")
        .bind(archived)
        .execute(&pool)
        .await
        .unwrap();
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let expect_sliders = async |last, active_start| {
        let (status, _, body) = admin.get(&app, "/core/elo/").await;
        assert_eq!(status, StatusCode::OK);
        let markup = scraper::Html::parse_document(&body);
        for (field, value) in [
            ("season_start", "2017"),
            ("season_end", last),
            ("active_season_start", active_start),
            ("active_season_end", last),
        ] {
            let selector = scraper::Selector::parse(&format!("input[name='elo-{field}']")).unwrap();
            let input = markup.select(&selector).next().unwrap();
            assert_eq!(input.attr("min"), Some("2017"), "{field}");
            assert_eq!(input.attr("max"), Some(last), "{field}");
            assert_eq!(input.attr("value"), Some(value), "{field}");
        }
    };
    expect_sliders("2017", "2017").await;
    support::tournament(&pool, "Recent Open", campus).await;
    expect_sliders("2025", "2018").await;
}

#[tokio::test]
async fn elo_uses_linked_affiliations_for_school_display_season_filters_and_snapshots() {
    #[derive(Debug, PartialEq)]
    struct Ranking {
        rank: i64,
        name: String,
        schools: Vec<(String, String)>,
        rounds: i64,
        prelims: i64,
        outrounds: i64,
        elo: f64,
    }

    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let alpha = support::school(&pool, "Alpha College").await;
    let beta = support::school(&pool, "Beta University").await;
    let unaffiliated = support::school(&pool, "Unaffiliated").await;
    let debater = support::profile(&pool, "Casey Debater", beta, Some("2024")).await;
    let earlier = support::profile(&pool, "Casey Debater", alpha, Some("2023")).await;
    let later = support::profile(&pool, "Casey Debater", unaffiliated, Some("2025")).await;
    let opponent = support::profile(&pool, "Jordan Opponent", beta, Some("2025")).await;
    sqlx::query("UPDATE core_debater SET first_season='2021' WHERE id=$1")
        .bind(opponent)
        .execute(&pool)
        .await
        .unwrap();
    let group: i64 = sqlx::query_scalar(
        "INSERT INTO core_debateraliasgroup (label) VALUES ('Casey Debater') RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=$1 WHERE id IN ($2,$3,$4)")
        .bind(group)
        .bind(debater)
        .bind(earlier)
        .bind(later)
        .execute(&pool)
        .await
        .unwrap();

    let mut teams = Vec::new();
    for (name, member) in [
        ("Affiliated", debater),
        ("Unaffiliated", later),
        ("Opposition", opponent),
    ] {
        let team: i64 = sqlx::query_scalar(
            "INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)",
        )
        .bind(name)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(team)
            .bind(member)
            .execute(&pool)
            .await
            .unwrap();
        teams.push(team);
    }
    for (name, season, stage, gov) in [
        ("Affiliated Open", "2024", "outround", teams[0]),
        ("Later Open", "2025", "prelim", teams[1]),
    ] {
        let event = support::tournament(&pool, name, beta).await;
        sqlx::query("UPDATE core_tournament SET season=$1,date=$2 WHERE id=$3")
            .bind(season)
            .bind(format!("{season}-10-12"))
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,
             import_key,import_origin,metadata,round_label,stage)
             VALUES (1,1,$1,$2,$3,'','','{}','R1',$4)",
        )
        .bind(gov)
        .bind(teams[2])
        .bind(event)
        .bind(stage)
        .execute(&pool)
        .await
        .unwrap();
    }
    let proam = support::tournament(&pool, "ELO Pro-Am Invitational", beta).await;
    sqlx::query("UPDATE core_tournament SET qual_type=7 WHERE id=$1")
        .bind(proam)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_round
        (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,2,$1,$2,$3,'','','{}','P1','prelim')")
        .bind(teams[1]).bind(teams[2]).bind(proam).execute(&pool).await.unwrap();

    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let path = "/core/elo/";
    let rankings = async |active, exclude_dino, request_proam| {
        let mut form = elo_controls("2025");
        for (key, value) in &mut form {
            match *key {
                "elo-season_start" => *value = "2024",
                "elo-active_season_start" => *value = active,
                _ => (),
            }
        }
        let mut form = form.to_vec();
        if exclude_dino {
            form.push(("elo-exclude_dino_rounds", "on"));
        }
        if request_proam {
            form.push(("elo-include_proam", "on"));
        }
        let (status, _, body) = admin.submit(&app, path, &form).await;
        assert_eq!(status, StatusCode::OK);
        let document = scraper::Html::parse_document(&body);
        let rows = scraper::Selector::parse("#elo-rankings-table tbody tr").unwrap();
        let cell = scraper::Selector::parse("td").unwrap();
        let link = scraper::Selector::parse("a").unwrap();
        document
            .select(&rows)
            .map(|row| {
                let cells: Vec<_> = row.select(&cell).collect();
                let schools: Vec<_> = cells[2]
                    .select(&link)
                    .map(|link| {
                        (
                            link.text().collect::<String>(),
                            link.attr("href").unwrap().to_owned(),
                        )
                    })
                    .collect();
                let number = |index: usize| cells[index].attr("data-sort-value").unwrap();
                Ranking {
                    rank: number(0).parse().unwrap(),
                    name: cells[1].text().collect::<String>().trim().to_owned(),
                    schools,
                    rounds: number(3).parse().unwrap(),
                    prelims: number(4).parse().unwrap(),
                    outrounds: number(5).parse().unwrap(),
                    elo: cells[6].text().collect::<String>().trim().parse().unwrap(),
                }
            })
            .collect::<Vec<_>>()
    };
    let all = rankings("2024", false, false).await;
    assert_eq!(rankings("2024", false, true).await, all);
    assert_eq!(all.len(), 2);
    let casey = &all[0];
    assert_eq!((casey.rank, casey.name.as_str()), (1, "Casey Debater"));
    assert_eq!((casey.rounds, casey.prelims, casey.outrounds), (2, 1, 1));
    assert!(casey.elo > 1520.0);
    // The Beta profile played an event. Alpha is an older, empty profile.
    assert_eq!(
        casey.schools,
        [
            (
                "Beta University".to_owned(),
                format!("/core/schools/{beta}")
            ),
            ("Alpha College".to_owned(), format!("/core/schools/{alpha}")),
        ]
    );
    assert_eq!((all[1].rank, all[1].name.as_str()), (2, "Jordan Opponent"));

    let affiliated_only = rankings("2024", true, false).await;
    assert_eq!(
        affiliated_only[0],
        Ranking {
            rank: 1,
            name: casey.name.clone(),
            schools: casey.schools.clone(),
            rounds: 1,
            prelims: 0,
            outrounds: 1,
            elo: 1520.0,
        }
    );
    assert_eq!(affiliated_only[1], all[1]);
    let active_in_2025 = rankings("2025", false, false).await;
    assert_eq!(active_in_2025.len(), 1);
    assert_eq!(
        (active_in_2025[0].rank, active_in_2025[0].name.as_str()),
        (1, "Jordan Opponent")
    );

    sqlx::query("INSERT INTO core_qual (season,qual_type,debater_id,points,place,tied) VALUES ('2025',0,$1,12,1,FALSE)")
        .bind(opponent).execute(&pool).await.unwrap();
    for (setting, expected) in [("", 1), ("opt_in", 2), ("opt_out", 1)] {
        sqlx::query("UPDATE core_debater SET elo_manual_opt=$1 WHERE id=$2")
            .bind(setting)
            .bind(later)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            admin
                .submit(&app, "/core/admin/elo-cache/invalidate/", &[])
                .await
                .0,
            StatusCode::FOUND
        );
        let rows = rankings("2024", false, false).await;
        assert_eq!(rows.len(), expected, "alias preference {setting:?}");
        assert_eq!(rows.last().unwrap().name, "Jordan Opponent");
    }
}

#[tokio::test]
async fn elo_computes_and_reuses_the_rankings_from_canonical_rounds() {
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let event = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_tournament (name,manual_name,short_name,date,season,host_id,num_rounds,
         num_teams,num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
         qual_type,autoqual_bar,name_suffix,online_qual_points)
         SELECT 'Native ELO fixture','Native ELO fixture','','2026-10-17','2026',host_id,5,
         16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,1,0,FALSE
         FROM core_tournament ORDER BY id LIMIT 1 RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE core_debater SET first_season='2024',latest_season='2026',elo_manual_opt='opt_in'
         WHERE id IN (SELECT debater_id FROM core_team_debaters WHERE team_id IN (6719,6641))",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,
        import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,6719,6641,$1,'','','{}','R1','prelim'),
               (2,3,6719,6641,$1,'','','{}','Forfeit','prelim'),
               (3,7,6719,6641,$1,'','','{}','Bye','prelim')",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();

    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let path = "/core/elo/";
    assert_eq!(
        support::send(&router, "GET", path, &[], "").await.0,
        StatusCode::FOUND
    );
    let controls = elo_controls("2026");
    let (status, _, markup) = browser.get(&router, path).await;
    assert_eq!(status, StatusCode::OK);
    let form = scraper::Html::parse_document(&markup);
    for (input, min, max, step) in [
        ("elo-season_start", "2017", "2026", "1"),
        ("elo-k_max", "5", "100", "5"),
        ("elo-k_min", "5", "100", "5"),
        ("elo-initial_rating", "500", "2000", "100"),
        ("elo-higher_elo_win_share", "0", "100", "5"),
        ("elo-higher_elo_loss_share", "0", "100", "5"),
    ] {
        let select = scraper::Selector::parse(&format!("input[name='{input}']")).unwrap();
        let control = form.select(&select).next().unwrap();
        assert_eq!(control.attr("min"), Some(min));
        assert_eq!(control.attr("max"), Some(max));
        assert_eq!(control.attr("step"), Some(step));
    }
    let rankings = |body: &str| {
        let page = scraper::Html::parse_document(body);
        let selector = scraper::Selector::parse("#elo-rankings-table tbody tr").unwrap();
        let cell = scraper::Selector::parse("td").unwrap();
        page.select(&selector)
            .map(|row| {
                let data: Vec<_> = row.select(&cell).collect();
                let rounds: i64 = data[3].text().collect::<String>().trim().parse().unwrap();
                let elo: f64 = data[6].text().collect::<String>().trim().parse().unwrap();
                (rounds, elo)
            })
            .collect::<Vec<_>>()
    };
    let (status, _, body) = browser.submit(&router, path, &controls).await;
    assert_eq!(status, StatusCode::OK);
    let computed = rankings(&body);
    assert_eq!(computed.len(), 4);
    assert!(computed.iter().all(|(rounds, _)| *rounds == 1));
    assert!(computed[..2].iter().all(|(_, rating)| *rating > 1500.0));
    assert!(computed[2..].iter().all(|(_, rating)| *rating < 1500.0));
    let (status, _, body) = browser.get(&router, path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rankings(&body), computed);

    let school = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(host_id AS BIGINT) FROM core_tournament WHERE id=$1",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    let novice = support::tournament(&pool, "Native Novice Invitational", school).await;
    sqlx::query("UPDATE core_tournament SET season='2026',qual_type=9 WHERE id=$1")
        .bind(novice)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,
        import_origin,metadata,round_label,stage) VALUES (1,1,6719,6641,$1,'','','{}','Novice 1','prelim')")
        .bind(novice).execute(&pool).await.unwrap();
    for team in [6719_i64, 6641] {
        sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_id,round_id,metadata,score_index,source_status,stage)
            SELECT 27,1,m.debater_id,r.id,'{}',1,'','prelim'
            FROM core_round r JOIN core_team_debaters m ON m.team_id=$2
            WHERE r.tournament_id=$1 AND r.round_number=1 ORDER BY m.debater_id LIMIT 1")
            .bind(event).bind(team).execute(&pool).await.unwrap();
    }
    let cached = browser.get(&router, path).await;
    assert_eq!(cached.0, StatusCode::OK);
    assert_eq!(rankings(&cached.2), computed);
    let invalidated = browser
        .submit(&router, "/core/admin/elo-cache/invalidate/", &[])
        .await;
    assert_eq!(invalidated.0, StatusCode::FOUND);
    assert_redirect_notices(
        &router,
        &browser,
        &invalidated.1,
        "/core/admin-tools/",
        &["ELO cache cleared."],
    )
    .await;
    let filtered = browser.submit(&router, path, &controls).await;
    assert_eq!(filtered.0, StatusCode::OK);
    let filtered_rankings = rankings(&filtered.2);
    assert_eq!(filtered_rankings.len(), 2);
    assert!(filtered_rankings.iter().all(|(rounds, _)| *rounds == 1));

    let mut invalid = controls;
    for (name, value) in &mut invalid {
        match *name {
            "elo-k_max" => *value = "42",
            "elo-k_min" => *value = "11",
            "elo-initial_rating" => *value = "1550",
            "elo-higher_elo_win_share" => *value = "53",
            "elo-higher_elo_loss_share" => *value = "52",
            _ => (),
        }
    }
    let (status, _, body) = browser.submit(&router, path, &invalid).await;
    assert_eq!(status, StatusCode::OK);
    let form = scraper::Html::parse_document(&body);
    let rejected = scraper::Selector::parse("input[aria-invalid='true']").unwrap();
    let invalid_fields: std::collections::BTreeSet<_> = form
        .select(&rejected)
        .map(|field| field.attr("name").unwrap())
        .collect();
    assert_eq!(
        invalid_fields,
        std::collections::BTreeSet::from([
            "elo-k_max",
            "elo-k_min",
            "elo-initial_rating",
            "elo-higher_elo_win_share",
            "elo-higher_elo_loss_share",
        ])
    );
    let (status, _, body) = browser.get(&router, path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rankings(&body), filtered_rankings);

    let excluded = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(s.debater_id AS BIGINT) FROM core_roundstats s JOIN core_round r ON r.id=s.round_id
         WHERE r.tournament_id=$1 ORDER BY s.debater_id LIMIT 1",
    )
    .bind(event)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE core_debater SET elo_manual_opt='opt_out' WHERE id=$1")
        .bind(excluded)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        browser
            .submit(&router, "/core/admin/elo-cache/invalidate/", &[])
            .await
            .0,
        StatusCode::FOUND
    );
    let filtered = browser.submit(&router, path, &controls).await;
    assert_eq!(filtered.0, StatusCode::OK);
    assert_eq!(rankings(&filtered.2).len(), 1);
}

async fn preview_school_import(
    router: &Router,
    browser: &Browser,
    csv: &str,
) -> (String, Vec<(String, String)>) {
    let import = "/admin/core/school/import/";
    let upload = format!(
        "--fixture\r\nContent-Disposition: form-data; name=\"csrfmiddlewaretoken\"\r\n\r\n{}\r\n\
         --fixture\r\nContent-Disposition: form-data; name=\"input_format\"\r\n\r\n0\r\n\
         --fixture\r\nContent-Disposition: form-data; name=\"import_file\"; filename=\"fixture.csv\"\r\n\
         Content-Type: text/csv\r\n\r\n{csv}\r\n--fixture--\r\n",
        browser.csrf,
    );
    let (status, _, body) = support::send(
        router,
        "POST",
        import,
        &[
            ("cookie", &browser.cookie),
            ("content-type", "multipart/form-data; boundary=fixture"),
            ("origin", "http://127.0.0.1"),
        ],
        &upload,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    {
        let markup = scraper::Html::parse_document(&body);
        let forms = scraper::Selector::parse("form:has(input[name=confirm])").unwrap();
        let inputs = scraper::Selector::parse("input[name]").unwrap();
        let preview = markup
            .select(&forms)
            .next()
            .expect("valid CSV import should have a confirmation");
        let endpoint = preview.attr("action").unwrap().to_owned();
        let fields = preview
            .select(&inputs)
            .filter(|field| field.attr("name") != Some("csrfmiddlewaretoken"))
            .map(|field| {
                (
                    field.attr("name").unwrap().to_owned(),
                    field.attr("value").unwrap_or_default().to_owned(),
                )
            })
            .collect::<Vec<_>>();
        (endpoint, fields)
    }
}

pub(super) async fn exercise_admin_import(pool: AnyPool) {
    let existing = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_user WHERE username='tab'",
    )
    .fetch_optional(&pool)
    .await
    .unwrap();
    if existing.is_none() {
        support::create_staff(&pool).await;
    }
    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let import = "/admin/core/school/import/";
    assert_eq!(browser.get(&router, import).await.0, StatusCode::OK);

    let csv = "id,name,short_name,included_in_oty,temporary,synthetic\n               ,Native fixture automatic school,Fixture,1,0,0\n               900001,Native fixture explicit school,Fixture,1,0,0\n";
    let before = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_school")
        .fetch_one(&pool)
        .await
        .unwrap();
    let confirmation = preview_school_import(&router, &browser, csv).await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_school")
            .fetch_one(&pool)
            .await
            .unwrap(),
        before
    );
    let fields = confirmation
        .1
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect::<Vec<_>>();
    let outcome = browser.submit(&router, &confirmation.0, &fields).await;
    assert_eq!(
        outcome.0,
        StatusCode::FOUND,
        "{}",
        outcome.2.chars().take(250).collect::<String>()
    );

    let allocated = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_school WHERE name LIKE 'Native fixture % school' ORDER BY id",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(allocated.len(), 2);
    assert!(allocated.contains(&900001));
    let next = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_school (name,short_name,included_in_oty,temporary,synthetic)
         VALUES ('Native school following the import','',TRUE,FALSE,FALSE) RETURNING CAST(id AS BIGINT)",
    ).fetch_one(&pool).await.unwrap();
    assert!(next > allocated[1]);
    if pool.connect_options().database_url.scheme() == "postgres" {
        postgres_admin_import_waits_for_other_writers(&pool, router, browser).await;
    }
}

#[tokio::test]
async fn sqlite_admin_import_preview_is_read_only_and_confirmation_allocates_ids() {
    let (_directory, pool) = support::sqlite_fixture().await;
    exercise_admin_import(pool).await;
}

async fn postgres_admin_import_waits_for_other_writers(
    pool: &AnyPool,
    router: Router,
    browser: Browser,
) {
    let csv = "id,name,short_name,included_in_oty,temporary,synthetic\n               900100,Native school requiring an explicit key,Fixture,1,0,0\n";
    let (path, fields) = preview_school_import(&router, &browser, csv).await;
    let database = pool.connect_options();
    let writer = black_rod::migrations::connect_for_migration(database.database_url.as_str())
        .await
        .unwrap();
    let observer = black_rod::migrations::connect_for_migration(database.database_url.as_str())
        .await
        .unwrap();
    let mut transaction = writer.begin().await.unwrap();
    let insert = "INSERT INTO core_school (name,short_name,included_in_oty,temporary,synthetic)
        VALUES ($1,'',TRUE,FALSE,FALSE) RETURNING CAST(id AS BIGINT)";
    let ordinary = sqlx::query_scalar::<_, i64>(insert)
        .bind("Native simultaneous ordinary school")
        .fetch_one(&mut *transaction)
        .await
        .unwrap();

    let confirmation = tokio::spawn(async move {
        let fields = fields
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>();
        browser.submit(&router, &path, &fields).await
    });
    let mut waiting = false;
    for _ in 0..200 {
        waiting = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM pg_locks
             WHERE relation='core_school'::regclass AND mode='ShareRowExclusiveLock' AND NOT granted",
        ).fetch_one(&observer).await.unwrap() > 0;
        if waiting || confirmation.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    transaction.commit().await.unwrap();
    assert!(
        waiting,
        "explicit-key import should await the existing school writer"
    );
    assert_eq!(confirmation.await.unwrap().0, StatusCode::FOUND);

    let latest = sqlx::query_scalar::<_, i64>(insert)
        .bind("Native school written after the explicit update")
        .fetch_one(&observer)
        .await
        .unwrap();
    assert!(ordinary < 900100 && latest > 900100);
}

#[tokio::test]
async fn motion_import_commits_only_valid_rows_from_an_untampered_preview() {
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let host = support::school(&pool, "Motion Import College").await;
    let recovered = support::tournament(&pool, "Motion Import Open", host).await;
    let named = support::tournament(&pool, "Motion Import Open", host).await;
    sqlx::query("UPDATE core_tournament SET recovered=TRUE WHERE id=$1")
        .bind(recovered)
        .execute(&pool)
        .await
        .unwrap();
    let path = "/core/motions/import";
    assert_eq!(
        support::send(&router, "GET", path, &[], "").await.0,
        StatusCode::FOUND
    );
    let csv = "Motion,Date,Tournament,Topics\n               Native fixture motion,2/14/26,269,Ethics; Finance; Ethics\n               Invalid native fixture motion,not-a-date,999999,\n               Named native fixture motion,2/15/26,Motion Import Open,\n";
    let upload = format!(
        "--fixture\r\nContent-Disposition: form-data; name=\"csrfmiddlewaretoken\"\r\n\r\n{}\r\n\
         --fixture\r\nContent-Disposition: form-data; name=\"spreadsheet\"; filename=\"motions.csv\"\r\n\
         Content-Type: text/csv\r\n\r\n{csv}\r\n--fixture--\r\n",
        browser.csrf,
    );
    let (status, _, markup) = support::send(
        &router,
        "POST",
        path,
        &[
            ("cookie", &browser.cookie),
            ("content-type", "multipart/form-data; boundary=fixture"),
            ("origin", "http://127.0.0.1"),
        ],
        &upload,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(markup.contains("2026-02-14"));
    let token = {
        let page = scraper::Html::parse_document(&markup);
        page.select(&scraper::Selector::parse("input[name=rows]").unwrap())
            .next()
            .unwrap()
            .attr("value")
            .unwrap()
            .to_owned()
    };

    let count = || {
        sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_motion WHERE text IN ('Native fixture motion','Invalid native fixture motion')",
    ).fetch_one(&pool)
    };
    assert_eq!(count().await.unwrap(), 0);
    assert_eq!(
        browser
            .submit(
                &router,
                path,
                &[("confirm", "1"), ("rows", &format!("{token}altered"))]
            )
            .await
            .0,
        StatusCode::BAD_REQUEST,
    );
    assert_eq!(count().await.unwrap(), 0);
    assert_eq!(
        browser
            .submit(&router, path, &[("confirm", "1"), ("rows", &token)])
            .await
            .0,
        StatusCode::FOUND
    );
    assert_eq!(count().await.unwrap(), 1);
    let tags = sqlx::query_scalar::<_, String>(
        "SELECT t.name FROM core_taggedmotion tm JOIN core_motiontopic t ON t.id=tm.tag_id
         JOIN core_motion m ON m.id=tm.content_object_id WHERE m.text='Native fixture motion' ORDER BY t.name",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(tags, ["Ethics", "Finance"]);
    let event: i64 = sqlx::query_scalar(
        "SELECT CAST(tournament_id AS BIGINT) FROM core_motion WHERE text='Named native fixture motion'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(event, named);
    assert_eq!(
        browser
            .submit(&router, path, &[("confirm", "1"), ("rows", &token)])
            .await
            .0,
        StatusCode::FOUND
    );
    assert_eq!(count().await.unwrap(), 1);
}

pub(super) async fn exercise_write_quotas(pool: AnyPool, cache: std::net::SocketAddr) {
    assert!(cache.ip().is_loopback());
    let peer =
        black_rod::migrations::connect_for_migration(pool.connect_options().database_url.as_str())
            .await
            .unwrap();
    let workers = [
        black_rod::app(support::state(pool.clone()).with_memcached(cache)),
        black_rod::app(support::state(peer).with_memcached(cache)),
    ];
    let actor = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_user WHERE username='tab'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let [(_, school), _] = fixture_members(&pool).await;
    sqlx::query(
        "INSERT INTO core_schooladmin (created_at,school_id,user_id,\"primary\")
         VALUES(CURRENT_TIMESTAMP,$1,$2,FALSE)",
    )
    .bind(school)
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    let (browser, _) = Browser::signin(&workers[0], false, "/").await;
    let url = format!("/core/school-admin/{school}/debater/create/");
    let mut submissions = tokio::task::JoinSet::new();
    for index in 0..6 {
        let (browser, path) = (browser.clone(), url.clone());
        let worker = workers[index % 2].clone();
        submissions.spawn(async move {
            let name = format!("Native quota {index}");
            browser
                .submit(
                    &worker,
                    &path,
                    &[
                        ("first_name", "Native quota fixture"),
                        ("last_name", &name),
                        ("status", "1"),
                        ("first_season", "2025"),
                        ("latest_season", "2026"),
                    ],
                )
                .await
                .0
        });
    }
    let mut outcomes = Vec::new();
    while let Some(result) = submissions.join_next().await {
        outcomes.push(result.unwrap().as_u16());
    }
    outcomes.sort_unstable();
    assert_eq!(outcomes, [302, 302, 302, 302, 302, 403]);
    let stored = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_debater WHERE first_name='Native quota fixture' AND school_id=$1",
    ).bind(school).fetch_one(&pool).await.unwrap();
    assert_eq!(stored, 5);

    let mut limited = 0;
    for index in 0..6 {
        let worker = &workers[index % 2];
        let path = "/accounts/login/";
        let (status, headers, _) = support::send(worker, "GET", path, &[], "").await;
        assert_eq!(status, StatusCode::OK);
        let (csrf, _) = cookie(&headers, "csrftoken").unwrap();
        let anonymous = Browser {
            cookie: format!("csrftoken={csrf}"),
            csrf: csrf.to_owned(),
        };
        let (status, _, markup) = anonymous
            .submit(
                worker,
                path,
                &[
                    ("login", "native-unknown-quota-user"),
                    ("password", "an incorrect fixture password"),
                ],
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        if markup.contains("Too many failed login attempts") {
            limited += 1;
        }
    }
    assert_eq!(limited, 1);
}

#[tokio::test]
async fn claim_form_and_autocomplete_exclude_synthetic_records() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_user(&pool, "claim-reader").await;
    let campus = support::school(&pool, "Public Claim School").await;
    let hidden_campus = support::school(&pool, "Synthetic Claim School").await;
    sqlx::query("UPDATE core_school SET synthetic=TRUE WHERE id=$1")
        .bind(hidden_campus)
        .execute(&pool)
        .await
        .unwrap();
    let public = support::profile(&pool, "Public ClaimTarget", campus, None).await;
    let hidden = support::profile(&pool, "Synthetic ClaimTarget", campus, None).await;
    sqlx::query("UPDATE core_debater SET synthetic=TRUE WHERE id=$1")
        .bind(hidden)
        .execute(&pool)
        .await
        .unwrap();
    let at_hidden_school =
        support::profile(&pool, "Hidden CampusMember", hidden_campus, None).await;
    let app = support::router(pool.clone());
    let (member, _) = Browser::signin_as(&app, "claim-reader", false, "/").await;
    let claim = "/core/claim-debater/request/";
    let form = member.get(&app, claim).await;
    assert_eq!(form.0, StatusCode::OK);
    let page = scraper::Html::parse_document(&form.2);
    for (field, search) in [
        ("school", "/core/schools/autocomplete/claim"),
        ("debater", "/core/debaters/autocomplete"),
    ] {
        let selector = scraper::Selector::parse(&format!(
            "select[name='{field}'][data-autocomplete-light-url='{search}']"
        ))
        .unwrap();
        assert_eq!(page.select(&selector).count(), 1, "{field}");
    }
    for (query, expected) in [
        ("/core/schools/autocomplete/claim?q=Claim", campus),
        ("/core/debaters/autocomplete?q=ClaimTarget", public),
    ] {
        let (status, _, body) = member.get(&app, query).await;
        assert_eq!(status, StatusCode::OK);
        let payload: Value = serde_json::from_str(&body).unwrap();
        let results = payload["results"].as_array().unwrap();
        assert_eq!(results.len(), 1, "{query}: {body}");
        assert_eq!(results[0]["id"], expected.to_string(), "{query}");
    }
    for (school, debater) in [(campus, hidden), (hidden_campus, at_hidden_school)] {
        let invalid = member
            .submit(
                &app,
                claim,
                &[
                    ("school", &school.to_string()),
                    ("debater", &debater.to_string()),
                ],
            )
            .await;
        assert_eq!(invalid.0, StatusCode::OK);
        assert!(invalid.2.contains("Select a valid choice."));
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_claimdebaterrequest")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    let visible = member
        .submit(
            &app,
            claim,
            &[
                ("school", &campus.to_string()),
                ("debater", &public.to_string()),
            ],
        )
        .await;
    assert_eq!(visible.0, StatusCode::FOUND);
    assert_eq!(visible.1[header::LOCATION], "/core/my-profile/");
}

#[tokio::test]
async fn profile_claims_require_the_matching_school_and_a_privileged_review() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let claimant = support::create_staff(&pool).await;
    let reviewer = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,is_active,
            is_staff,is_superuser,can_view_private_videos)
         SELECT 'fixture-reviewer',password,'reviewer@example.invalid','','',CURRENT_TIMESTAMP,
                TRUE,TRUE,TRUE,FALSE FROM core_user WHERE id=$1
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(claimant)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE core_user SET is_staff=FALSE,is_superuser=FALSE WHERE id=$1")
        .bind(claimant)
        .execute(&pool)
        .await
        .unwrap();
    let [(subject, school), (_, other)] = fixture_members(&pool).await;
    sqlx::query("UPDATE core_debater SET user_id=NULL WHERE id=$1")
        .bind(subject)
        .execute(&pool)
        .await
        .unwrap();

    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let claim = "/core/claim-debater/request/";
    let review = "/core/claim-debater/review/";
    let subject_id = subject.to_string();
    let school_id = school.to_string();
    let invalid = browser
        .submit(
            &router,
            claim,
            &[("school", &other.to_string()), ("debater", &subject_id)],
        )
        .await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(invalid.2.contains("does not belong to the selected school"));
    assert_eq!(
        browser
            .submit(
                &router,
                claim,
                &[("school", &school_id), ("debater", &subject_id)]
            )
            .await
            .0,
        StatusCode::FOUND
    );
    let request = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_claimdebaterrequest
         WHERE requested_by_id=$1 AND debater_id=$2 AND status='pending'",
    )
    .bind(claimant)
    .bind(subject)
    .fetch_one(&pool)
    .await
    .unwrap();
    let request_id = request.to_string();
    let fields = [("action", "approve"), ("request_id", request_id.as_str())];
    assert_eq!(
        browser.submit(&router, review, &fields).await.0,
        StatusCode::FORBIDDEN
    );
    let (reviewer_browser, _) = Browser::signin_as(&router, "fixture-reviewer", false, "/").await;
    assert_eq!(
        reviewer_browser.submit(&router, review, &fields).await.0,
        StatusCode::FOUND
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM core_claimdebaterrequest
         WHERE id=$1 AND status='approved' AND processed_by_id=$2",
        )
        .bind(request)
        .bind(reviewer)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    let profile = browser.get(&router, "/core/my-profile/").await;
    assert_eq!(profile.0, StatusCode::OK);
    let profile_html = scraper::Html::parse_document(&profile.2);
    let links = scraper::Selector::parse("a[href]").unwrap();
    let public_profile = format!("/core/debaters/{subject}");
    assert!(
        profile_html
            .select(&links)
            .any(|link| link.value().attr("href") == Some(public_profile.as_str()))
    );
    assert_eq!(
        browser
            .get(&router, &format!("/core/debater/{subject}/edit-profile/"))
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn pending_claims_are_counted_for_reviewers_and_can_be_withdrawn() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let claimant = support::create_user(&pool, "claim-owner").await;
    support::create_user(&pool, "claim-bystander").await;
    let campus = support::school(&pool, "Withdrawal College").await;
    let subject = support::profile(&pool, "Withdrawn ClaimTarget", campus, None).await;
    let app = support::router(pool.clone());
    let (reviewer, _) = Browser::signin(&app, false, "/").await;
    let (owner, _) = Browser::signin_as(&app, "claim-owner", false, "/").await;
    let (bystander, _) = Browser::signin_as(&app, "claim-bystander", false, "/").await;
    let queue_link = |markup: &str| {
        let page = scraper::Html::parse_document(markup);
        let links = scraper::Selector::parse("a[href='/core/claim-debater/review/']").unwrap();
        page.select(&links)
            .map(|link| link.text().collect::<String>().trim().to_owned())
            .collect::<Vec<_>>()
    };
    let profile = "/core/my-profile/";
    let before = reviewer.get(&app, profile).await;
    assert_eq!(before.0, StatusCode::OK);
    assert!(
        queue_link(&before.2)
            .iter()
            .all(|name| name == "Claim Debater Requests")
    );

    let fields = [
        ("school", campus.to_string()),
        ("debater", subject.to_string()),
    ];
    let fields: Vec<_> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let submitted = owner
        .submit(&app, "/core/claim-debater/request/", &fields)
        .await;
    assert_eq!(submitted.0, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &owner,
        &submitted.1,
        profile,
        &["You will get an email when a site administrator approves or denies it"],
    )
    .await;
    let claim = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_claimdebaterrequest
         WHERE requested_by_id=$1 AND status='pending'",
    )
    .bind(claimant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let counted = reviewer.get(&app, profile).await;
    assert!(
        queue_link(&counted.2).contains(&"Claim Debater Requests (1 pending)".to_owned()),
        "{:?}",
        queue_link(&counted.2)
    );
    assert!(
        queue_link(&owner.get(&app, profile).await.2).is_empty(),
        "only superusers see the review queue"
    );

    let mine = owner.get(&app, profile).await;
    let page = scraper::Html::parse_document(&mine.2);
    let form = scraper::Selector::parse(&format!(
        "form[action='/core/claim-debater/withdraw/'] input[name='request_id'][value='{claim}']"
    ))
    .unwrap();
    assert_eq!(page.select(&form).count(), 1);

    let withdraw = "/core/claim-debater/withdraw/";
    let claim_id = claim.to_string();
    let refused = bystander
        .submit(&app, withdraw, &[("request_id", &claim_id)])
        .await;
    assert_eq!(refused.0, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &bystander,
        &refused.1,
        profile,
        &["This claim request can no longer be withdrawn."],
    )
    .await;
    let remaining = || {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_claimdebaterrequest WHERE id=$1")
            .bind(claim)
            .fetch_one(&pool)
    };
    assert_eq!(remaining().await.unwrap(), 1);
    let withdrawn = owner
        .submit(&app, withdraw, &[("request_id", &claim_id)])
        .await;
    assert_eq!(withdrawn.0, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &owner,
        &withdrawn.1,
        profile,
        &["Claim request withdrawn."],
    )
    .await;
    assert_eq!(remaining().await.unwrap(), 0);
    assert!(
        queue_link(&reviewer.get(&app, profile).await.2)
            .iter()
            .all(|name| name == "Claim Debater Requests")
    );
    let again = bystander
        .submit(&app, "/core/claim-debater/request/", &fields)
        .await;
    assert_eq!(
        again.0,
        StatusCode::FOUND,
        "the withdrawn claim no longer blocks others"
    );
}

#[tokio::test]
async fn round_amendments_update_ballots_and_roll_back_failed_batches() {
    use serde_json::json;

    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = support::school(&pool, "Ballot Source College").await;
    let tournament = support::tournament(&pool, "Ballot Amendment Open", host).await;
    let speaker = support::profile(&pool, "Alice Gov", host, Some("2025")).await;
    let partner = support::profile(&pool, "Blair Gov", host, Some("2025")).await;
    let opponent = support::profile(&pool, "Casey Opp", host, Some("2025")).await;
    let second_opponent = support::profile(&pool, "Drew Opp", host, Some("2025")).await;
    let source = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_tournamentimport
         (tournament_id,import_type,original_file_name,source_hash,imported_at)
         VALUES ($1,'file_backup','rounds.json','rounds-hash',CURRENT_TIMESTAMP)
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(tournament)
    .fetch_one(&pool)
    .await
    .unwrap();
    let router = support::router(pool.clone());
    let (browser, _) = Browser::signin(&router, false, "/").await;
    let path = "/core/admin/round-amendments/";
    assert_eq!(
        support::send(&router, "GET", path, &[], "").await.0,
        StatusCode::FOUND
    );
    let wrong_extension =
        upload_round_amendment_file(&router, &browser, "rounds.txt", json!({})).await;
    assert_eq!(wrong_extension.0, StatusCode::OK);
    assert!(
        wrong_extension
            .2
            .contains("Please upload a .json amendment file.")
    );
    let upload = async |document: Value| upload_round_amendments(&router, &browser, document).await;
    let key = "native-fixture-round-amendment";
    let stats = json!([
        {"debater_id":speaker,"debater_role":"PM","speaks":"28.5","ranks":"1"},
        {"debater_id":partner,"debater_role":"MG","speaks":"28.0","ranks":"2"},
        {"debater_id":opponent,"debater_role":"LO","speaks":"27.5","ranks":"3"},
        {"debater_id":second_opponent,"debater_role":"MO","speaks":"27.0","ranks":"4"}
    ]);
    let created = upload(json!({"rounds":{"create":[{
        "tournament_id":tournament, "gov_debater_ids":[speaker,partner],
        "opp_debater_ids":[opponent,second_opponent], "round_number":4,
        "round_label":"Fixture Prelim 4", "stage":"prelim", "division":"varsity",
        "victor":1, "import_origin":"file_backup", "import_key":key,
        "metadata":{"source_round_name":"R4"}, "stats":stats,
        "imported_metadata":{
            "gov_1":{"debater_id":speaker,"source_name":"Alice G","role":"PM"},
            "gov_2":{"debater_id":partner,"source_name":"Blair G","role":"MG"},
            "opp_1":{"debater_id":opponent,"source_name":"Casey O","role":"LO"},
            "opp_2":{"debater_id":second_opponent,"source_name":"Drew O","role":"MO"},
            "raw_result_code":"3-0","source_import_ids":[source],
            "judges":[{"original_name":"Fixture Chair","is_chair":true},
                      {"original_name":"Fixture Wing","is_chair":false}]}
    }]}}))
    .await;
    assert_eq!(
        created.0,
        StatusCode::FOUND,
        "{:?}",
        created
            .2
            .lines()
            .find(|line| line.contains("upload failed"))
    );
    let (round, meta) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT CAST(r.id AS BIGINT), CAST(m.id AS BIGINT) FROM core_round r
         JOIN core_importedroundmetadata m ON m.round_id=r.id WHERE r.import_key=$1",
    )
    .bind(key)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_redirect_notices(
        &router,
        &browser,
        &created.1,
        "/core/admin-tools/",
        &["Applied 1 amendment actions.", "1 rounds created"],
    )
    .await;
    let audit = browser
        .get(
            &router,
            &format!("/core/admin/tournament-audit/{tournament}/"),
        )
        .await;
    assert_eq!(audit.0, StatusCode::OK);
    assert!(audit.2.contains("Fixture Prelim 4"));
    let relations: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_roundstats WHERE round_id=$1),
                (SELECT COUNT(*) FROM core_importedroundmetadata_sources
                 WHERE importedroundmetadata_id=$2 AND tournamentimport_id=$3),
                (SELECT COUNT(*) FROM core_importedroundjudge WHERE round_metadata_id=$2),
                (SELECT COUNT(*) FROM core_importedroundmetadata WHERE id=$2 AND
                 gov_1_alias_id IS NOT NULL AND gov_2_alias_id IS NOT NULL AND
                 opp_1_alias_id IS NOT NULL AND opp_2_alias_id IS NOT NULL)",
    )
    .bind(round)
    .bind(meta)
    .bind(source)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(relations, (4, 1, 2, 1));

    let mut revised_stats = stats.clone();
    revised_stats[0]["speaks"] = json!("29.0");
    let update = json!({"type":"update_round", "tournament_id":tournament, "import_key":key,
        "round_label":"Fixture Revised",
        "stats":revised_stats,
        "imported_metadata":{"raw_outcome_text":"Government won comfortably.",
            "judges":[{"original_name":"Replacement Chair","is_chair":true}]}
    });
    let rejected = upload(json!({"actions":[update.clone(),{
        "type":"delete_round","tournament_id":tournament,"import_key":"missing-fixture-round"
    }]}))
    .await;
    assert_eq!(rejected.0, StatusCode::OK);
    assert!(rejected.2.contains("Round amendment upload failed"));
    let ballots = || {
        sqlx::query_as::<_, (String, f64, String, String, String)>(
            "SELECT r.round_label, CAST(s.speaks AS DOUBLE PRECISION), m.raw_result_code,
                m.raw_outcome_text,j.original_name FROM core_round r JOIN core_roundstats s ON s.round_id=r.id
             JOIN core_importedroundmetadata m ON m.round_id=r.id
             JOIN core_importedroundjudge j ON j.round_metadata_id=m.id
             WHERE r.id=$1 AND s.debater_id=$2 AND j.is_chair",
        )
        .bind(round)
        .bind(speaker)
        .fetch_all(&pool)
    };
    let original = ballots().await.unwrap();
    assert_eq!(
        original,
        [(
            "Fixture Prelim 4".into(),
            28.5,
            "3-0".into(),
            "".into(),
            "Fixture Chair".into()
        )]
    );

    assert_eq!(
        upload(json!({"actions":[update]})).await.0,
        StatusCode::FOUND
    );
    let edited = ballots().await.unwrap();
    assert_eq!(
        edited,
        [(
            "Fixture Revised".into(),
            29.0,
            "3-0".into(),
            "Government won comfortably.".into(),
            "Replacement Chair".into()
        )]
    );

    assert_eq!(
        upload(json!({"rounds":{"delete":[{"tournament_id":tournament,"import_key":key}]}}))
            .await
            .0,
        StatusCode::FOUND
    );
    let remaining: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM core_round WHERE id=$1)
              + (SELECT COUNT(*) FROM core_roundstats WHERE round_id=$1)
              + (SELECT COUNT(*) FROM core_importedroundmetadata WHERE round_id=$1)
              + (SELECT COUNT(*) FROM core_importedroundmetadata_sources WHERE importedroundmetadata_id=$2)
              + (SELECT COUNT(*) FROM core_importedroundjudge WHERE round_metadata_id=$2)",
    )
    .bind(round)
    .bind(meta)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0);

    let quarterfinal = upload(json!({"rounds":{"create":[{
        "tournament_id":tournament, "gov_debater_ids":[speaker,partner],
        "opp_debater_ids":[opponent,second_opponent], "round_number":6,
        "round_label":"Quarterfinal", "stage":"outround", "elim_size":8, "victor":1,
        "import_key":"fixture-quarterfinal", "stats":stats
    }]}}))
    .await;
    assert_eq!(quarterfinal.0, StatusCode::FOUND);
    let clear_ballots: (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*),COUNT(CASE WHEN s.debater_role IS NULL AND s.speaks IS NULL AND
                s.ranks IS NULL THEN 1 END)
         FROM core_roundstats s JOIN core_round r ON r.id=s.round_id
         WHERE r.import_key='fixture-quarterfinal' AND r.stage='outround' AND r.elim_size=8",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(clear_ballots, (4, 4));
}

pub(super) async fn upload_round_amendments(
    router: &Router,
    browser: &Browser,
    document: Value,
) -> (StatusCode, HeaderMap, String) {
    upload_round_amendment_file(router, browser, "rounds.json", document).await
}

async fn upload_round_amendment_file(
    router: &Router,
    browser: &Browser,
    filename: &str,
    document: Value,
) -> (StatusCode, HeaderMap, String) {
    let form = format!(
        "--fixture\r\nContent-Disposition: form-data; name=\"csrfmiddlewaretoken\"\r\n\r\n{}\r\n\
         --fixture\r\nContent-Disposition: form-data; name=\"amendment_file\"; filename=\"{filename}\"\r\n\
         Content-Type: application/json\r\n\r\n{document}\r\n--fixture--\r\n",
        browser.csrf
    );
    support::send(
        router,
        "POST",
        "/core/admin/round-amendments/",
        &[
            ("cookie", &browser.cookie),
            ("content-type", "multipart/form-data; boundary=fixture"),
            ("origin", "http://127.0.0.1"),
        ],
        &form,
    )
    .await
}
