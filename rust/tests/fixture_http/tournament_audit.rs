use std::{fs, process::Command};

use axum::http::{StatusCode, header};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

use super::{synthetic::assert_redirect_notices, workflows::upload_round_amendments};

const AUDIT: &str = "/core/admin/tournament-audit";
const SPEAKERS: [&str; 4] = [
    "Casey Prime",
    "Morgan Government",
    "Lee Opposition",
    "Sam Member",
];
const SLOTS: [&str; 4] = ["gov_1", "gov_2", "opp_1", "opp_2"];

async fn speakers(pool: &AnyPool, host: i64) -> [i64; 4] {
    let mut ids = [0; 4];
    for (index, name) in SPEAKERS.into_iter().enumerate() {
        ids[index] = profile(pool, name, host, Some("2025")).await;
    }
    ids
}

fn ballot(speakers: [i64; 4]) -> Vec<(String, String)> {
    let mut fields = [("stage", "prelim"), ("round_number", "2"), ("victor", "1")]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .to_vec();
    for (index, (slot, speaker)) in SLOTS.into_iter().zip(speakers).enumerate() {
        fields.extend([
            (format!("{slot}_debater"), speaker.to_string()),
            (format!("{slot}_speaks"), "27.5".to_owned()),
            (format!("{slot}_ranks"), (index + 1).to_string()),
        ]);
    }
    fields
}

fn input_pairs(fields: &[(String, String)]) -> Vec<(&str, &str)> {
    fields
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect()
}

fn has_destination(markup: &str, selector: &str, attribute: &str, url: &str) -> bool {
    Html::parse_document(markup)
        .select(&Selector::parse(selector).unwrap())
        .any(|element| element.attr(attribute) == Some(url))
}

async fn imported_source(pool: &AnyPool, tournament: i64, round: i64, name: &str) -> i64 {
    let source: i64 = sqlx::query_scalar(
        "INSERT INTO core_tournamentimport
         (import_type,original_file_name,source_hash,imported_at,tournament_id)
         VALUES ('file_backup',$1,$1,CURRENT_TIMESTAMP,$2) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .bind(tournament)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_importedroundmetadata (raw_result_code,raw_outcome_text,round_id)
         VALUES ('2-1','split ballot',$1) ON CONFLICT(round_id) DO NOTHING",
    )
    .bind(round)
    .execute(pool)
    .await
    .expect("record round source");
    let metadata: i64 = sqlx::query_scalar(
        "SELECT CAST(id AS BIGINT) FROM core_importedroundmetadata WHERE round_id=$1",
    )
    .bind(round)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id) VALUES ($1,$2)")
        .bind(metadata).bind(source).execute(pool).await.unwrap();
    source
}

async fn round_id(pool: &AnyPool, tournament: i64, number: i64) -> i64 {
    sqlx::query_scalar(
        "SELECT CAST(id AS BIGINT) FROM core_round WHERE tournament_id=$1 AND round_number=$2",
    )
    .bind(tournament)
    .bind(number)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn round_storage_rejects_invalid_stages_duplicate_metadata_and_extra_chairs() {
    let (_directory, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Round Constraints University").await;
    let event = tournament(&pool, "Round Constraints Open", host).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic)
        VALUES (1,'Government','',FALSE),(2,'Opposition','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let round: i64 = sqlx::query_scalar("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,1,2,$1,'','manual','{}','P1','prelim') RETURNING CAST(id AS BIGINT)")
        .bind(event).fetch_one(&pool).await.unwrap();
    for (stage, size) in [("prelim", 8_i64), ("outround", 1)] {
        let result = sqlx::query("UPDATE core_round SET stage=$1,elim_size=$2 WHERE id=$3")
            .bind(stage)
            .bind(size)
            .bind(round)
            .execute(&pool)
            .await
            .unwrap_err();
        assert!(
            result.as_database_error().unwrap().is_check_violation(),
            "{result}"
        );
    }
    let actual: (String, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT stage,CAST(elim_size AS BIGINT),division FROM core_round WHERE id=$1",
    )
    .bind(round)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actual, ("prelim".into(), None, None));

    let metadata =
        "INSERT INTO core_importedroundmetadata (round_id,raw_result_code,raw_outcome_text)
       VALUES ($1,'','') RETURNING CAST(id AS BIGINT)";
    let imported = sqlx::query_scalar::<_, i64>(metadata)
        .bind(round)
        .fetch_one(&pool)
        .await
        .unwrap();
    let duplicate = sqlx::query_scalar::<_, i64>(metadata)
        .bind(round)
        .fetch_one(&pool)
        .await
        .unwrap_err();
    assert!(duplicate.as_database_error().unwrap().is_unique_violation());

    let judge = "INSERT INTO core_importedroundjudge (round_metadata_id,original_name,is_chair) VALUES ($1,$2,$3)";
    for (name, chair) in [("Fixture Chair", true), ("Fixture Panelist", false)] {
        sqlx::query(judge)
            .bind(imported)
            .bind(name)
            .bind(chair)
            .execute(&pool)
            .await
            .unwrap();
    }
    let error = sqlx::query(judge)
        .bind(imported)
        .bind("Extra Chair")
        .bind(true)
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(error.as_database_error().unwrap().is_unique_violation());
    let absent_alias = sqlx::query("INSERT INTO core_debateralias (source_name,normalized_name,created_at,updated_at,debater_id)
        VALUES ('Missing Debater','missing debater',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,$1)")
        .bind(9_999_i64).execute(&pool).await.unwrap_err();
    assert!(
        absent_alias
            .as_database_error()
            .unwrap()
            .is_foreign_key_violation()
    );
    let persisted: Vec<String> = sqlx::query_scalar(
        "SELECT original_name FROM core_importedroundjudge WHERE round_metadata_id=$1 ORDER BY id",
    )
    .bind(imported)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(persisted, ["Fixture Chair", "Fixture Panelist"]);
}

#[tokio::test]
async fn round_storage_rejects_scores_and_positions_on_elimination_ballots() {
    let (_directory, pool) = support::empty_sqlite().await;
    let host = school(&pool, "Ballot Storage University").await;
    let person = profile(&pool, "Casey Speaker", host, Some("2025")).await;
    let event = tournament(&pool, "Ballot Storage Open", host).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Government','',FALSE),(2,'Opposition','',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_round (id,round_number,victor,gov_id,opp_id,tournament_id,import_key,
                                 import_origin,metadata,round_label,stage,elim_size)
         VALUES (1,2,1,1,2,$1,'','manual','{}','P2','prelim',NULL),
                (2,6,1,1,2,$1,'','manual','{}','QF','outround',8)",
    )
    .bind(event)
    .execute(&pool)
    .await
    .unwrap();
    let insert = "INSERT INTO core_roundstats (debater_id,round_id,stage,score_index,
                                                       speaks,ranks,debater_role,metadata,source_status)
                  VALUES ($1,$2,$3,0,$4,$5,$6,'{}','')";
    for (speaks, ranks, role) in [
        (Some(28.5), None, None),
        (None, Some(1.0), None),
        (None, None, Some("PM")),
    ] {
        let error = sqlx::query(insert)
            .bind(person)
            .bind(2_i64)
            .bind("outround")
            .bind(speaks)
            .bind(ranks)
            .bind(role)
            .execute(&pool)
            .await
            .unwrap_err();
        assert!(error.as_database_error().unwrap().is_check_violation());
    }
    sqlx::query(insert)
        .bind(person)
        .bind(1_i64)
        .bind("prelim")
        .bind(27.0)
        .bind(2.0)
        .bind(None::<&str>)
        .execute(&pool)
        .await
        .unwrap();
    let error = sqlx::query("UPDATE core_roundstats SET stage='outround' WHERE round_id=1")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(error.as_database_error().unwrap().is_check_violation());
    let persisted: (String, f64, f64, Option<String>) = sqlx::query_as(
        "SELECT stage,CAST(speaks AS DOUBLE PRECISION),CAST(ranks AS DOUBLE PRECISION),debater_role
         FROM core_roundstats",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted, ("prelim".into(), 27.0, 2.0, None));
}

#[tokio::test]
async fn audit_round_forms_validate_and_preserve_ballot_source_names() {
    let (_directory, pool) = support::empty_sqlite().await;
    let admin = support::create_staff(&pool).await;
    sqlx::query("INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,is_active,is_staff,is_superuser,can_view_private_videos)
        SELECT 'ordinary',password,'ordinary@example.invalid','','',date_joined,TRUE,TRUE,FALSE,FALSE FROM core_user WHERE id=$1")
        .bind(admin).execute(&pool).await.unwrap();
    let host = school(&pool, "Audit Host").await;
    let event = tournament(&pool, "Audit Invitational", host).await;
    let unrelated = tournament(&pool, "Other Audit Invitational", host).await;
    let ids = speakers(&pool, host).await;
    let app = support::router(pool.clone());
    let detail = format!("{AUDIT}/{event}/");
    let new = format!("{detail}round/new/");
    let (staff, _) = Browser::signin_as(&app, "ordinary", false, "/").await;
    assert_eq!(staff.get(&app, &detail).await.0, StatusCode::FORBIDDEN);
    assert_eq!(staff.get(&app, &new).await.0, StatusCode::FORBIDDEN);

    let (admin, _) = Browser::signin(&app, false, "/").await;
    assert_eq!(admin.get(&app, &new).await.0, StatusCode::OK);
    let [first, _, third, fourth] = ids;
    let mut invalid = ballot([first, first, third, fourth]);
    invalid
        .iter_mut()
        .find(|(key, _)| key == "gov_2_speaks")
        .unwrap()
        .1 = "100".to_owned();
    let (status, _, page) = admin.submit(&app, &new, &input_pairs(&invalid)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Each ballot slot must use a different debater."));
    assert!(page.contains("no more than 2 digits before the decimal point"));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_round")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    let mut fields = ballot(ids);
    fields.extend([
        ("canonical_round_name".into(), String::new()),
        ("source_round_name".into(), String::new()),
    ]);
    let (status, headers, _) = admin.submit(&app, &new, &input_pairs(&fields)).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers[header::LOCATION], detail);
    let round = round_id(&pool, event, 2).await;
    let stored: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT CAST(tournament_id AS BIGINT),CAST(gov_id AS BIGINT),CAST(opp_id AS BIGINT),CAST(round_number AS BIGINT)
         FROM core_round WHERE id=$1",
    ).bind(round).fetch_one(&pool).await.unwrap();
    assert_eq!((stored.0, stored.3), (event, 2));
    let sides: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT CAST(team_id AS BIGINT),CAST(debater_id AS BIGINT) FROM core_team_debaters WHERE team_id IN ($1,$2) ORDER BY team_id,debater_id",
    ).bind(stored.1).bind(stored.2).fetch_all(&pool).await.unwrap();
    for (side, debaters) in [(stored.1, &ids[..2]), (stored.2, &ids[2..])] {
        assert_eq!(
            sides
                .iter()
                .filter_map(|(team, debater)| (*team == side).then_some(*debater))
                .collect::<Vec<_>>(),
            debaters
        );
    }
    let (label, stage, size, metadata) = sqlx::query_as::<_, (String,String,Option<i64>,String)>(
        "SELECT round_label,stage,CAST(elim_size AS BIGINT),metadata FROM core_round WHERE id=$1",
    ).bind(round).fetch_one(&pool).await.unwrap();
    assert_eq!(
        (label.as_str(), stage.as_str(), size),
        ("P2", "prelim", None)
    );
    let metadata = serde_json::from_str::<Value>(&metadata).unwrap();
    assert_eq!(metadata["round_label"], "P2");
    assert_eq!(metadata["team_a_names"], json!(&SPEAKERS[..2]));
    assert_eq!(metadata["team_b_names"], json!(&SPEAKERS[2..]));

    let edit = format!("{detail}round/{round}/");
    let detail_page = admin.get(&app, &detail).await;
    assert_eq!(detail_page.0, StatusCode::OK);
    assert!(detail_page.2.contains("Audit Invitational"));
    assert!(detail_page.2.contains("P2"));
    assert!(has_destination(&detail_page.2, "a[href]", "href", &edit));
    assert!(has_destination(
        &detail_page.2,
        "form[action]",
        "action",
        &format!("{edit}delete/")
    ));
    let editor = admin.get(&app, &edit).await;
    assert_eq!(editor.0, StatusCode::OK);
    assert!(editor.2.contains("Casey Prime"));
    assert!(editor.2.contains("27.5000"));
    assert_eq!(
        admin
            .get(&app, &format!("{AUDIT}/{unrelated}/round/{round}/"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    let source = imported_source(&pool, event, round, "audit-original.json").await;
    sqlx::query("UPDATE core_round SET import_origin='file_backup' WHERE id=$1")
        .bind(round)
        .execute(&pool)
        .await
        .unwrap();
    let mut fields = ballot([ids[2], ids[3], ids[0], ids[1]]);
    for (key, value) in &mut fields {
        match key.as_str() {
            "stage" => *value = "outround".to_owned(),
            "round_number" => *value = "3".to_owned(),
            "victor" => *value = "2".to_owned(),
            _ => (),
        }
    }
    fields.extend(
        [
            ("outround_stage", "4"),
            ("canonical_round_name", "Semifinal"),
            ("source_round_name", "Semis from tab"),
            ("gov_1_source_name", "Lee in tab"),
            ("gov_1_role", "MG"),
            ("opp_1_source_name", "Casey in tab"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned())),
    );
    assert_eq!(
        admin.submit(&app, &edit, &input_pairs(&fields)).await.0,
        StatusCode::FOUND
    );
    assert_eq!(round_id(&pool, event, 3).await, round);
    let (stage, label, size, winner, metadata): (String, String, i64, i64, String) = sqlx::query_as(
        "SELECT stage,round_label,CAST(elim_size AS BIGINT),CAST(victor AS BIGINT),metadata FROM core_round WHERE id=$1",
    ).bind(round).fetch_one(&pool).await.unwrap();
    assert_eq!(
        (stage.as_str(), label.as_str(), size, winner),
        ("outround", "Semifinal", 4, 2)
    );
    let stored_members = sqlx::query_as::<_, (String, i64)>(
        "SELECT 'Gov',CAST(gov.debater_id AS BIGINT) FROM core_round r
         JOIN core_team_debaters gov ON gov.team_id=r.gov_id WHERE r.id=$1
         UNION ALL
         SELECT 'Opp',CAST(opp.debater_id AS BIGINT) FROM core_round r
         JOIN core_team_debaters opp ON opp.team_id=r.opp_id WHERE r.id=$1
         ORDER BY 1,2",
    )
    .bind(round)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        stored_members,
        [
            ("Gov".into(), ids[2]),
            ("Gov".into(), ids[3]),
            ("Opp".into(), ids[0]),
            ("Opp".into(), ids[1]),
        ]
    );
    let metadata: Value = serde_json::from_str(&metadata).unwrap();
    assert_eq!(metadata["source_round_name"], "Semis from tab");
    assert_eq!(metadata["team_a_ids"], json!(&ids[2..]));
    assert_eq!(metadata["team_b_ids"], json!(&ids[..2]));
    assert_eq!(
        metadata["team_a_names"],
        json!(["Lee in tab", "Sam Member"])
    );
    assert_eq!(
        metadata["team_b_names"],
        json!(["Casey in tab", "Morgan Government"])
    );

    let stats: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT CAST(debater_id AS BIGINT),CAST(json_extract(metadata,'$.speaker_name') AS TEXT),
         CAST(CASE WHEN debater_role IS NULL AND speaks IS NULL AND ranks IS NULL THEN 1 ELSE 0 END AS BIGINT)
         FROM core_roundstats WHERE round_id=$1 ORDER BY debater_id",
    ).bind(round).fetch_all(&pool).await.unwrap();
    assert_eq!(
        stats,
        vec![
            (ids[0], "Casey in tab".into(), 1),
            (ids[1], "Morgan Government".into(), 1),
            (ids[2], "Lee in tab".into(), 1),
            (ids[3], "Sam Member".into(), 1),
        ]
    );
    let aliases: (String, String, String, String, Option<String>) = sqlx::query_as(
        "SELECT gov1.source_name,gov2.source_name,opp1.source_name,opp2.source_name,m.raw_result_code
         FROM core_importedroundmetadata m
         JOIN core_debateralias gov1 ON gov1.id=m.gov_1_alias_id
         JOIN core_debateralias gov2 ON gov2.id=m.gov_2_alias_id
         JOIN core_debateralias opp1 ON opp1.id=m.opp_1_alias_id
         JOIN core_debateralias opp2 ON opp2.id=m.opp_2_alias_id WHERE m.round_id=$1",
    )
    .bind(round)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        aliases,
        (
            "Lee in tab".into(),
            "Sam Member".into(),
            "Casey in tab".into(),
            "Morgan Government".into(),
            Some("2-1".into())
        )
    );
    let page = admin.get(&app, &detail).await;
    assert!(page.2.contains("audit-original.json"));
    assert!(has_destination(
        &page.2,
        "form[action]",
        "action",
        &format!("{detail}imports/{source}/move/")
    ));
}

#[tokio::test]
async fn audit_import_actions_move_and_delete_linked_rounds() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = school(&pool, "Import Audit Host").await;
    let original = tournament(&pool, "Source Invitational", host).await;
    let target = tournament(&pool, "Target Invitational", host).await;
    let ids = speakers(&pool, host).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let fields = ballot(ids);
    let source_path = format!("{AUDIT}/{original}/");
    assert_eq!(
        admin
            .submit(
                &app,
                &format!("{source_path}round/new/"),
                &input_pairs(&fields)
            )
            .await
            .0,
        StatusCode::FOUND
    );
    let round = round_id(&pool, original, 2).await;
    let source = imported_source(&pool, original, round, "movable.json").await;
    sqlx::query("UPDATE core_round SET import_origin='file_backup' WHERE id=$1")
        .bind(round)
        .execute(&pool)
        .await
        .unwrap();
    let field = format!("import-{source}-target_tournament");
    let move_url = format!("{source_path}imports/{source}/move/");
    assert_eq!(
        admin
            .submit(&app, &move_url, &[(field.as_str(), &original.to_string())])
            .await
            .0,
        StatusCode::FOUND
    );
    assert_eq!(round_id(&pool, original, 2).await, round);
    assert_eq!(
        admin
            .submit(&app, &move_url, &[(field.as_str(), &target.to_string())])
            .await
            .0,
        StatusCode::FOUND
    );
    assert_eq!(round_id(&pool, target, 2).await, round);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(tournament_id AS BIGINT) FROM core_tournamentimport WHERE id=$1"
        )
        .bind(source)
        .fetch_one(&pool)
        .await
        .unwrap(),
        target
    );

    let target_path = format!("{AUDIT}/{target}/");
    let delete = format!("{target_path}imports/{source}/delete/");
    assert_eq!(admin.submit(&app, &delete, &[]).await.0, StatusCode::FOUND);
    let remaining: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_tournamentimport),
         (SELECT COUNT(*) FROM core_importedroundmetadata_sources),
         (SELECT COUNT(*) FROM core_round), (SELECT COUNT(*) FROM core_roundstats)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, (0, 0, 0, 0));

    assert_eq!(
        admin
            .submit(
                &app,
                &format!("{target_path}round/new/"),
                &input_pairs(&fields)
            )
            .await
            .0,
        StatusCode::FOUND
    );
    let round = round_id(&pool, target, 2).await;
    let delete = format!("{target_path}round/{round}/delete/");
    assert_eq!(admin.submit(&app, &delete, &[]).await.0, StatusCode::FOUND);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_round")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn amendment_upload_moves_all_linked_sources_and_deletes_round_dependencies() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = school(&pool, "Amendment Host").await;
    let source_event = tournament(&pool, "Amendment Source", host).await;
    let destination = tournament(&pool, "Amendment Destination", host).await;
    let roster = speakers(&pool, host).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let fields = ballot(roster);
    let new_round = format!("{AUDIT}/{source_event}/round/new/");
    assert_eq!(
        admin
            .submit(&app, &new_round, &input_pairs(&fields))
            .await
            .0,
        StatusCode::FOUND
    );
    let round = round_id(&pool, source_event, 2).await;
    let primary = imported_source(&pool, source_event, round, "primary.json").await;
    let secondary = imported_source(&pool, source_event, round, "secondary.json").await;
    sqlx::query("UPDATE core_tournamentimport SET import_type='forum_post' WHERE id=$1")
        .bind(secondary)
        .execute(&pool)
        .await
        .unwrap();

    let (status, headers, _) = upload_round_amendments(
        &app,
        &admin,
        json!({
            "tournament_imports":{"move":[{"id":primary, "target_tournament_id":destination}]}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &admin,
        &headers,
        "/core/admin-tools/",
        &[
            "1 rounds moved",
            "1 tournament import move actions",
            "2 linked source imports moved",
        ],
    )
    .await;
    assert_eq!(round_id(&pool, destination, 2).await, round);
    let attached = sqlx::query_as::<_,(i64,i64)>(
        "SELECT CAST(i.id AS BIGINT),CAST(i.tournament_id AS BIGINT)
         FROM core_tournamentimport i JOIN core_importedroundmetadata_sources s ON s.tournamentimport_id=i.id
         JOIN core_importedroundmetadata m ON m.id=s.importedroundmetadata_id
         WHERE m.round_id=$1 ORDER BY i.id"
    ).bind(round).fetch_all(&pool).await.unwrap();
    assert_eq!(attached, [(primary, destination), (secondary, destination)]);

    let (status, headers, _) = upload_round_amendments(
        &app,
        &admin,
        json!({
            "tournament_imports":{"delete":[{"id":primary}]}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &admin,
        &headers,
        "/core/admin-tools/",
        &["1 rounds deleted", "1 tournament imports deleted"],
    )
    .await;
    let remaining: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_tournamentimport WHERE id=$1),
                (SELECT COUNT(*) FROM core_round WHERE id=$2),
                (SELECT COUNT(*) FROM core_importedroundmetadata WHERE round_id=$2),
                (SELECT COUNT(*) FROM core_roundstats WHERE round_id=$2)",
    )
    .bind(primary)
    .bind(round)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, (0, 0, 0, 0));
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(tournament_id AS BIGINT) FROM core_tournamentimport WHERE id=$1"
        )
        .bind(secondary)
        .fetch_one(&pool)
        .await
        .unwrap(),
        destination
    );
}

#[tokio::test]
async fn amendment_upload_creates_a_synthetic_ballot_alias_and_can_resolve_it() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = school(&pool, "Synthetic Ballot School").await;
    let event = tournament(&pool, "Synthetic Ballot Open", host).await;
    let roster = speakers(&pool, host).await;
    let [first, target, third, fourth] = roster;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let new_round = format!("{AUDIT}/{event}/round/new/");
    assert_eq!(
        admin
            .submit(&app, &new_round, &input_pairs(&ballot(roster)))
            .await
            .0,
        StatusCode::FOUND
    );
    let round = round_id(&pool, event, 2).await;
    let (status, headers, _) = upload_round_amendments(
        &app,
        &admin,
        json!({"actions":[{
            "type":"update_round","round_id":round,
            "imported_metadata":{
                "gov_1":{"debater_id":first,"source_name":SPEAKERS[0],"role":"PM"},
                "gov_2":{"source_name":"Elaine Fixture","create_synthetic":true,"role":"MG"},
                "opp_1":{"debater_id":third,"source_name":SPEAKERS[2],"role":"LO"},
                "opp_2":{"debater_id":fourth,"source_name":SPEAKERS[3],"role":"MO"}
            },
            "stats":[
                {"debater_id":first,"debater_role":"PM","speaks":"29.0","ranks":"1"},
                {"slot_ref":"gov_2","debater_role":"MG","speaks":"28.0","ranks":"2",
                    "metadata":{"source":"tab_card","speaker_name":"Elaine Fixture"}},
                {"debater_id":third,"debater_role":"LO","speaks":"27.0","ranks":"3"},
                {"debater_id":fourth,"debater_role":"MO","speaks":"26.0","ranks":"4"}
            ]
        }]}),
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &admin,
        &headers,
        "/core/admin-tools/",
        &["1 rounds updated"],
    )
    .await;
    let synthetic = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(d.id AS BIGINT) FROM core_importedroundmetadata m
         JOIN core_debateralias a ON a.id=m.gov_2_alias_id JOIN core_debater d ON d.id=a.debater_id
         WHERE m.round_id=$1 AND a.source_name='Elaine Fixture' AND d.synthetic AND NOT d.temporary
           AND d.first_name='Elaine' AND d.last_name='Fixture'",
    )
    .bind(round)
    .fetch_one(&pool)
    .await
    .unwrap();
    let gov_members = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT CAST(m.debater_id AS BIGINT) FROM core_round r
         JOIN core_team_debaters m ON m.team_id=r.gov_id WHERE r.id=$1 ORDER BY m.debater_id",
        )
        .bind(round)
        .fetch_all(&pool)
    };
    assert_eq!(gov_members().await.unwrap(), [first, synthetic]);
    let ballot: (String, f64, i64, String) = sqlx::query_as(
        "SELECT debater_role,CAST(speaks AS DOUBLE PRECISION),CAST(ranks AS BIGINT),metadata
         FROM core_roundstats WHERE round_id=$1 AND debater_id=$2",
    )
    .bind(round)
    .bind(synthetic)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((ballot.0.as_str(), ballot.1, ballot.2), ("MG", 28.0, 2));
    assert_eq!(
        serde_json::from_str::<Value>(&ballot.3).unwrap(),
        json!({
            "source":"tab_card","speaker_name":"Elaine Fixture"
        })
    );

    let (status, headers, _) = upload_round_amendments(
        &app,
        &admin,
        json!({
            "synthetic_resolutions":[{"entity_type":"debater","synthetic_id":synthetic,
                "target_id":target,"reason":"bulk amendment"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_redirect_notices(
        &app,
        &admin,
        &headers,
        "/core/admin-tools/",
        &["1 synthetic resolutions"],
    )
    .await;
    assert_eq!(gov_members().await.unwrap(), [first, target]);
    let outcome: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM core_debater WHERE id=$1),
                (SELECT COUNT(*) FROM core_syntheticresolutionlog
                 WHERE synthetic_id=$1 AND resolved_to_id=$2 AND entity_type='debater'
                   AND action='resolved' AND reason='bulk amendment')",
    )
    .bind(synthetic)
    .bind(target)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(outcome, (0, 1));
}

#[test]
fn development_records_round_changes_for_replay() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("local-amendments.json");
    let run = Command::new(std::env::current_exe().unwrap())
        .args(["tournament_audit::audit_", "--test-threads=1"])
        .env("ENV", "development")
        .env("ROUND_AMENDMENTS_FILE", &path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let document: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let actions = document["actions"].as_array().unwrap();
    let create = actions
        .iter()
        .find(|action| action["type"] == "create_round" && action["round_label"] == "P2")
        .unwrap();
    let outround_create = actions
        .iter()
        .find(|action| action["type"] == "create_round" && action["round_label"] == "Quarterfinal")
        .unwrap();
    let update = actions
        .iter()
        .find(|action| action["type"] == "update_round")
        .unwrap();
    let delete = actions
        .iter()
        .find(|action| action["type"] == "delete_round")
        .unwrap();
    assert!(create["tournament_id"].as_i64().is_some_and(|id| id > 0));
    assert_eq!(create["gov"]["debater_ids"].as_array().unwrap().len(), 2);
    assert!(
        create["import_key"]
            .as_str()
            .unwrap()
            .starts_with("manual-amendment-")
    );
    assert_eq!(outround_create["stage"], "outround");
    assert_eq!(outround_create["elim_size"], 8);
    let stats = outround_create["stats"].as_array().unwrap();
    assert_eq!(stats.len(), 4);
    for stat in stats {
        assert_eq!(stat["debater_role"], "");
        assert!(stat["speaks"].is_null() && stat["ranks"].is_null());
    }
    assert_eq!(update["round_label"], "Semifinal");
    assert!(
        actions.iter().any(|action| action["type"] == "create_round"
            && action["import_key"] == update["import_key"])
    );
    assert!(update.get("round_id").is_none());
    for stat in update["stats"].as_array().unwrap() {
        assert_eq!(stat["debater_role"], "");
        assert!(stat["speaks"].is_null() && stat["ranks"].is_null());
    }
    assert!(
        actions.iter().any(|action| action["type"] == "create_round"
            && action["import_key"] == delete["import_key"])
    );
    assert!(delete.get("round_id").is_none());
    assert!(document["last_updated_at"].as_str().is_some());
}

#[tokio::test]
async fn pipeline_audit_shows_completeness_and_filters_the_tournament_list() {
    const OVERVIEW: &str = "/core/admin/tournament-pipeline-audit/";
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    support::create_user(&pool, "audit-viewer").await;
    let campus = school(&pool, "Audit Fixture University").await;
    let mut tracked = 0;
    for (name, season, size, kind, day) in [
        ("Legacy Tournament", "2016", 24, 0, "01"),
        ("Audit Tournament", "2017", 4, 0, "01"),
        ("Online No Points", "2017", 20, 11, "02"),
        ("Zero Team Tournament", "2017", 0, 0, "03"),
    ] {
        let event = tournament(&pool, name, campus).await;
        sqlx::query("UPDATE core_tournament SET season=$1,date=$2,num_rounds=2,num_teams=$3,qual_type=$4 WHERE id=$5")
            .bind(season).bind(format!("{season}-10-{day}")).bind(size).bind(kind).bind(event).execute(&pool).await.unwrap();
        if name == "Audit Tournament" {
            tracked = event;
        }
    }
    let mut teams = [0; 4];
    for (index, team) in teams.iter_mut().enumerate() {
        let place = index as i64 + 1;
        let id: i64 = sqlx::query_scalar("INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)")
            .bind(format!("Audit Team {place}")).fetch_one(&pool).await.unwrap();
        sqlx::query("INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
            VALUES ($1,$2,1,$3,FALSE,TRUE)").bind(tracked).bind(id).bind(place).execute(&pool).await.unwrap();
        *team = id;
    }
    let [first, second, third, fourth] = teams;
    let mut rounds = Vec::new();
    for (number, stage, label, origin, size, gov, opp) in [
        (1, "prelim", "P1", "forum_post", None, first, second),
        (2, "prelim", "P2", "manual", None, third, fourth),
        (3, "outround", "Final", "forum_post", Some(2), first, third),
    ] {
        let round: i64 = sqlx::query_scalar("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage,elim_size)
            VALUES ($1,1,$2,$3,$4,'',$5,'{}',$6,$7,$8) RETURNING CAST(id AS BIGINT)")
            .bind(number).bind(gov).bind(opp).bind(tracked).bind(origin).bind(label).bind(stage).bind(size)
            .fetch_one(&pool).await.unwrap();
        rounds.push(round);
    }
    let linked = imported_source(&pool, tracked, rounds[0], "recorded-results.json").await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let (viewer, _) = Browser::signin_as(&app, "audit-viewer", false, "/").await;
    assert_eq!(viewer.get(&app, OVERVIEW).await.0, StatusCode::FORBIDDEN);
    let (status, _, html) = admin.get(&app, OVERVIEW).await;
    assert_eq!(status, StatusCode::OK);
    let table = Html::parse_document(&html);
    let text: String = table.root_element().text().collect();
    for label in [
        "Tournament Data Audit",
        "Show Incomplete Only",
        "Tournaments: 1",
        "Incomplete: 1",
        "Linked Imports: 1",
    ] {
        assert!(text.contains(label), "{label}");
    }
    let rows = Selector::parse(".compact-audit-table tbody tr").unwrap();
    let cells = Selector::parse("td").unwrap();
    let report: Vec<Vec<_>> = table
        .select(&rows)
        .map(|row| {
            row.select(&cells)
                .map(|cell| cell.text().collect::<String>().trim().to_owned())
                .collect()
        })
        .collect();
    assert_eq!(report.len(), 1);
    assert_eq!(
        &report[0][..8],
        [
            "2017-18",
            "2017-10-01",
            "Audit Tournament",
            "Regular (Points)",
            "4",
            "2",
            "2",
            "4"
        ]
    );
    assert_eq!(&report[0][9..11], ["1", "3"]);
    for (cell, completeness) in [(8, 50.0), (11, 33.3), (12, 42.9)] {
        assert_eq!(
            report[0][cell].strip_suffix('%').unwrap().parse::<f64>(),
            Ok(completeness)
        );
    }
    assert_eq!(report[0][13], "1");
    let detail = format!("{AUDIT}/{tracked}/");
    assert!(has_destination(&html, "a[href]", "href", &detail));
    let (status, _, page) = admin.get(&app, &detail).await;
    assert_eq!(status, StatusCode::OK);
    let detail_text: String = Html::parse_document(&page).root_element().text().collect();
    for label in [
        "Imported Rounds: 2",
        "Manual Rounds: 1",
        "Forum Post",
        "Modify Round",
        "Delete Round",
        "Linked Tournament Imports",
        "recorded-results.json",
        "Move Import",
        "Delete Import",
    ] {
        assert!(detail_text.contains(label), "{label}");
    }
    assert!(has_destination(
        &page,
        "a[href]",
        "href",
        &format!("{detail}round/{}/", rounds[0])
    ));
    for action in ["move", "delete"] {
        assert!(has_destination(
            &page,
            "form[action]",
            "action",
            &format!("{detail}imports/{linked}/{action}/")
        ));
    }

    let complete = tournament(&pool, "Complete Audit Tournament", campus).await;
    sqlx::query("UPDATE core_tournament SET num_teams=2,num_rounds=1 WHERE id=$1")
        .bind(complete)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES (1,1,$1,$2,$3,'','manual','{}','P1','prelim')").bind(first).bind(second).bind(complete).execute(&pool).await.unwrap();
    let filtered = admin
        .get(
            &app,
            &format!("{OVERVIEW}?incomplete_only=1&sort=total_pct&dir=desc"),
        )
        .await;
    assert_eq!(filtered.0, StatusCode::OK);
    assert!(filtered.2.contains("Show All Tournaments"));
    assert!(filtered.2.contains("Audit Tournament"));
    assert!(!filtered.2.contains("Complete Audit Tournament"));
}

#[tokio::test]
async fn audit_round_create_derives_the_outround_label_and_blanks_ballot_scores() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let campus = school(&pool, "Round Label University").await;
    let event = tournament(&pool, "Round Label Invitational", campus).await;
    let roster = speakers(&pool, campus).await;
    let app = support::router(pool.clone());
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let mut fields = ballot(roster);
    fields
        .iter_mut()
        .find(|(name, _)| name == "stage")
        .unwrap()
        .1 = "outround".into();
    fields.extend([
        ("outround_stage".into(), "8".into()),
        ("canonical_round_name".into(), String::new()),
        ("source_round_name".into(), String::new()),
    ]);
    let result = admin
        .submit(
            &app,
            &format!("{AUDIT}/{event}/round/new/"),
            &input_pairs(&fields),
        )
        .await;
    assert_eq!(result.0, StatusCode::FOUND, "{}", result.2);
    let round = round_id(&pool, event, 2).await;
    let stored: (String, i64, String) = sqlx::query_as(
        "SELECT round_label,CAST(elim_size AS BIGINT),metadata FROM core_round WHERE id=$1",
    )
    .bind(round)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((stored.0.as_str(), stored.1), ("Quarterfinal", 8));
    assert_eq!(
        serde_json::from_str::<Value>(&stored.2).unwrap()["round_label"],
        "Quarterfinal"
    );
    let stats: (i64, i64) = sqlx::query_as("SELECT COUNT(*),COUNT(CASE WHEN speaks IS NOT NULL OR ranks IS NOT NULL OR debater_role IS NOT NULL THEN 1 END) FROM core_roundstats WHERE round_id=$1")
        .bind(round).fetch_one(&pool).await.unwrap();
    assert_eq!(stats, (4, 0));
}
