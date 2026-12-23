use axum::{Router, http::StatusCode};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sqlx::AnyPool;
use uuid::Uuid;

use super::{batch, create_write_credential, request};
use crate::support::{self, Browser, profile, school, tournament};

async fn record(app: &Router, resource: &str, id: i64) -> Value {
    request(
        app,
        &format!("records/{resource}/{id}/"),
        None,
        StatusCode::OK,
    )
    .await
}

async fn undo(app: &Router, committed: &Value, expected: StatusCode) -> Value {
    let path = format!("batches/{}/undo/", committed["id"]);
    let payload = json!({"request_id":Uuid::new_v4(),"reason":"Restore the fixture"});
    request(app, &path, Some(&payload), expected).await
}

fn update(resource: &str, current: &Value, data: Value) -> Value {
    json!({"op":"update","resource":resource,"id":current["id"],"revision":current["revision"],"data":data})
}

async fn round_team(pool: &AnyPool, name: &str, synthetic: bool, members: &[i64]) -> i64 {
    let roster = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_team (name,short_name,synthetic)
        VALUES ($1,'',$2) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .bind(synthetic)
    .fetch_one(pool)
    .await
    .unwrap();
    for member in members {
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(roster)
            .bind(member)
            .execute(pool)
            .await
            .unwrap();
    }
    roster
}

struct RoundRecords {
    tournament: i64,
    round: i64,
    synthetic_school: i64,
    canonical_school: i64,
    synthetic: i64,
    canonical: i64,
    opponent: i64,
    government: i64,
    opposition: i64,
    stat: i64,
    alias: i64,
    metadata: i64,
    source: i64,
    judge: i64,
}

impl RoundRecords {
    async fn seed(pool: &AnyPool) -> Self {
        let canonical_school = school(pool, "Canonical Fixture College").await;
        let synthetic_school = school(pool, "Imported Fixture College").await;
        sqlx::query("UPDATE core_school SET synthetic=TRUE WHERE id=$1")
            .bind(synthetic_school)
            .execute(pool)
            .await
            .unwrap();
        let canonical = profile(pool, "Avery Actual", canonical_school, Some("2025")).await;
        let synthetic = profile(pool, "Avery Imported", synthetic_school, Some("2025")).await;
        let opponent = profile(pool, "Blair Opponent", canonical_school, Some("2025")).await;
        sqlx::query("UPDATE core_debater SET email='fixture-private@example.invalid' WHERE id=$1")
            .bind(canonical)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("UPDATE core_debater SET synthetic=TRUE,temporary=TRUE WHERE id=$1")
            .bind(synthetic)
            .execute(pool)
            .await
            .unwrap();
        let government = round_team(pool, "Imported Fixture Team", true, &[synthetic]).await;
        let opposition = round_team(
            pool,
            "Canonical Fixture Team",
            false,
            &[canonical, opponent],
        )
        .await;
        let tournament = tournament(pool, "Agent Fixture Tournament", canonical_school).await;
        let round = sqlx::query_scalar::<_,i64>("INSERT INTO core_round
            (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
            VALUES (1,1,$1,$2,$3,'fixture-round','file_backup','{}','P1','prelim') RETURNING CAST(id AS BIGINT)")
            .bind(government).bind(opposition).bind(tournament).fetch_one(pool).await.unwrap();
        let stat = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_roundstats
            (debater_id,round_id,speaks,ranks,debater_role,metadata,score_index,source_status,stage)
            VALUES ($1,$2,27.5,1,'PM','{}',1,'','prelim') RETURNING CAST(id AS BIGINT)",
        )
        .bind(synthetic)
        .bind(round)
        .fetch_one(pool)
        .await
        .unwrap();
        let alias = sqlx::query_scalar::<_,i64>("INSERT INTO core_debateralias
            (source_name,normalized_name,created_at,updated_at,debater_id)
            VALUES ('A Imported','a imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,$1) RETURNING CAST(id AS BIGINT)")
            .bind(synthetic).fetch_one(pool).await.unwrap();
        let metadata = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_importedroundmetadata
            (raw_result_code,raw_outcome_text,gov_1_alias_id,round_id)
            VALUES ('G','Government',$1,$2) RETURNING CAST(id AS BIGINT)",
        )
        .bind(alias)
        .bind(round)
        .fetch_one(pool)
        .await
        .unwrap();
        let source_batch = sqlx::query_scalar::<_,i64>(
            "INSERT INTO core_importbatch (created_at) VALUES (CURRENT_TIMESTAMP) RETURNING CAST(id AS BIGINT)"
        ).fetch_one(pool).await.unwrap();
        let source = sqlx::query_scalar::<_,i64>("INSERT INTO core_tournamentimport
            (import_type,original_file_name,source_hash,imported_at,tournament_id,batch_id)
            VALUES ('file_backup','source.json','source-hash',CURRENT_TIMESTAMP,$1,$2) RETURNING CAST(id AS BIGINT)")
            .bind(tournament).bind(source_batch).fetch_one(pool).await.unwrap();
        sqlx::query("INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id) VALUES ($1,$2)")
            .bind(metadata).bind(source).execute(pool).await.unwrap();
        let judge = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_importedroundjudge
            (round_metadata_id,original_name,debater_alias_id,is_chair)
            VALUES ($1,'A Imported',$2,TRUE) RETURNING CAST(id AS BIGINT)",
        )
        .bind(metadata)
        .bind(alias)
        .fetch_one(pool)
        .await
        .unwrap();
        Self {
            tournament,
            round,
            synthetic_school,
            canonical_school,
            synthetic,
            canonical,
            opponent,
            government,
            opposition,
            stat,
            alias,
            metadata,
            source,
            judge,
        }
    }
}

async fn correction_graph(app: &Router) -> Vec<Value> {
    let mut rows = Vec::new();
    for resource in [
        "tournaments",
        "schools",
        "school_lookups",
        "debaters",
        "teams",
        "aliases",
        "rounds",
        "round_stats",
        "round_metadata",
        "round_judges",
        "import_batches",
        "imports",
        "coty",
        "toty",
        "qual_points",
        "qualifications",
        "team_results",
        "synthetic_logs",
    ] {
        let path = format!("records/{resource}/");
        rows.push(request(app, &path, None, StatusCode::OK).await["results"].clone());
    }
    rows
}

#[tokio::test]
async fn agent_lists_synthetic_members_and_provenance_with_private_fields_omitted() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let records = RoundRecords::seed(&pool).await;
    let app = support::router(pool);
    assert_eq!(
        record(&app, "teams", records.government).await["debaters"],
        json!([records.synthetic])
    );
    let synthetic = request(
        &app,
        "records/debaters/?synthetic=true",
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        synthetic["results"],
        json!([record(&app, "debaters", records.synthetic).await])
    );
    let canonical = record(&app, "debaters", records.canonical).await;
    for key in ["email", "user_id"] {
        assert!(canonical.get(key).is_none(), "private field {key}");
    }
    let provenance = request(
        &app,
        &format!("records/round_metadata/?round_id={}", records.round),
        None,
        StatusCode::OK,
    )
    .await;
    let metadata = record(&app, "round_metadata", records.metadata).await;
    assert_eq!(provenance["results"], json!([metadata]));
    assert_eq!(metadata["sources"], json!([records.source]));
    assert_eq!(metadata["raw_result_code"], "G");
    let first = request(&app, "records/debaters/?limit=1", None, StatusCode::OK).await;
    let next = first["next_after"].as_i64().unwrap();
    let second = request(
        &app,
        &format!("records/debaters/?limit=1&after={next}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(first["results"], json!([canonical]));
    assert_eq!(second["results"][0]["id"], records.synthetic);
    for path in [
        "records/debaters/?email=fixture-private%40example.invalid",
        "records/users/",
    ] {
        request(&app, path, None, StatusCode::BAD_REQUEST).await;
    }
    let guide = request(&app, "guide/", None, StatusCode::OK).await;
    assert!(
        guide["guide"]
            .as_str()
            .is_some_and(|guide| guide.contains("batches"))
    );
}

#[tokio::test]
async fn agent_links_an_empty_import_batch_to_a_new_source_and_can_undo_both() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let graph = RoundRecords::seed(&pool).await;
    let app = support::router(pool);
    let before = correction_graph(&app).await;
    let payload = batch(vec![
        json!({"op":"create","resource":"import_batches","data":{},"ref":"batch"}),
        json!({"op":"create","resource":"imports","data":{
            "batch_id":"$batch","tournament_id":graph.tournament,"import_type":"other",
            "original_file_name":"verified.json",
        }}),
    ]);
    let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    let batch = committed["results"][0]["id"].as_i64().unwrap();
    let source = committed["results"][1]["id"].as_i64().unwrap();
    assert_eq!(committed["results"][1]["batch_id"], batch);
    let saved = record(&app, "imports", source).await;
    assert_eq!(saved["batch_id"], batch);
    assert_eq!(saved["original_file_name"], "verified.json");
    assert_eq!(saved["tournament_id"], graph.tournament);

    undo(&app, &committed, StatusCode::OK).await;
    for (resource, id) in [("import_batches", batch), ("imports", source)] {
        request(
            &app,
            &format!("records/{resource}/{id}/"),
            None,
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    assert_eq!(correction_graph(&app).await, before);
}

#[tokio::test]
async fn agent_round_stage_changes_are_atomic_idempotent_and_reversible() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let graph = RoundRecords::seed(&pool).await;
    let app = support::router(pool.clone());
    let before = correction_graph(&app).await;
    let round = record(&app, "rounds", graph.round).await;
    let metadata = record(&app, "round_metadata", graph.metadata).await;
    let stat = record(&app, "round_stats", graph.stat).await;
    let stage = update("rounds", &round, json!({"stage":"outround","elim_size":2}));
    let invalid = batch(vec![
        update("rounds", &round, json!({"victor":2})),
        update(
            "round_stats",
            &stat,
            json!({"score_index":0,"speaks":"9000"}),
        ),
    ]);
    request(&app, "batches/", Some(&invalid), StatusCode::BAD_REQUEST).await;
    let profile = record(&app, "debaters", graph.canonical).await;
    let private = batch(vec![update("debaters", &profile, json!({"user_id":1}))]);
    request(&app, "batches/", Some(&private), StatusCode::BAD_REQUEST).await;
    assert_eq!(correction_graph(&app).await, before);
    let journal_count = || {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_agentchangeset").fetch_one(&pool)
    };

    let mut payload = batch(vec![
        stage.clone(),
        update("round_metadata", &metadata, json!({"raw_result_code":"O"})),
    ]);
    payload["dry_run"] = json!(true);
    let preview = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    assert_eq!(correction_graph(&app).await, before);
    assert_eq!(journal_count().await.unwrap(), 0);
    payload["dry_run"] = json!(false);
    payload["expected_change_hash"] = preview["change_hash"].clone();
    let first = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    let stat = record(&app, "round_stats", graph.stat).await;
    for field in ["debater_role", "speaks", "ranks"] {
        assert!(stat[field].is_null(), "{field}: {stat}");
    }
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT stage FROM core_roundstats WHERE id=$1")
            .bind(graph.stat)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "outround"
    );
    let amended = record(&app, "rounds", graph.round).await;
    assert_eq!(amended["stage"], "outround");
    assert_eq!(amended["elim_size"], 2);
    assert_eq!(
        record(&app, "round_metadata", graph.metadata).await["raw_result_code"],
        "O"
    );
    assert_eq!(
        request(&app, "batches/", Some(&payload), StatusCode::OK).await,
        first
    );
    assert_eq!(journal_count().await.unwrap(), 1);
    let (admin, _) = Browser::signin(&app, false, "/admin/").await;
    let journal_path = format!("/admin/core/agentchangeset/{}/change/", first["id"]);
    assert_eq!(admin.get(&app, &journal_path).await.0, StatusCode::OK);
    assert_eq!(
        admin
            .submit(&app, &journal_path, &[("reason", "Edit stored history")])
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        admin
            .get(&app, &journal_path.replace("/change/", "/delete/"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let saved = request(
        &app,
        &format!("batches/{}/", first["id"]),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved["reason"], first["reason"]);
    payload["reason"] = json!("A different description for the same request");
    request(&app, "batches/", Some(&payload), StatusCode::CONFLICT).await;
    let stale = batch(vec![stage]);
    request(&app, "batches/", Some(&stale), StatusCode::CONFLICT).await;
    assert_eq!(record(&app, "rounds", graph.round).await, amended);

    undo(&app, &first, StatusCode::OK).await;
    assert_eq!(correction_graph(&app).await, before);
}

#[tokio::test]
async fn agent_undo_restores_round_dependencies_and_can_reapply_earlier_membership_edits() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let graph = RoundRecords::seed(&pool).await;
    let app = support::router(pool);
    let before = correction_graph(&app).await;
    let metadata = record(&app, "round_metadata", graph.metadata).await;
    let opposition = record(&app, "teams", graph.opposition).await;
    let payload = batch(vec![
        json!({"op":"create","resource":"aliases","ref":"alias","data":{
            "debater_id":graph.canonical,"source_name":"A Actual","normalized_name":"a actual"
        }}),
        update(
            "round_metadata",
            &metadata,
            json!({"opp_1_alias_id":"$alias","sources":[]}),
        ),
        update("teams", &opposition, json!({"debaters":[graph.canonical]})),
    ]);
    let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    let alias = committed["results"][0]["id"].as_i64().unwrap();
    let alias_record = record(&app, "aliases", alias).await;
    let edited_meta = record(&app, "round_metadata", graph.metadata).await;
    assert_eq!(edited_meta["opp_1_alias_id"], alias);
    assert_eq!(edited_meta["sources"], json!([]));
    assert_eq!(
        record(&app, "teams", graph.opposition).await["debaters"],
        json!([graph.canonical])
    );
    let after = correction_graph(&app).await;

    let reversed = undo(&app, &committed, StatusCode::OK).await;
    request(
        &app,
        &format!("records/aliases/{alias}/"),
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(correction_graph(&app).await, before);
    undo(&app, &reversed, StatusCode::OK).await;
    assert_eq!(record(&app, "aliases", alias).await, alias_record);
    assert_eq!(correction_graph(&app).await, after);

    let round = record(&app, "rounds", graph.round).await;
    let delete = batch(vec![
        json!({"op":"delete","resource":"rounds","id":graph.round,"revision":round["revision"]}),
    ]);
    let deleted = request(&app, "batches/", Some(&delete), StatusCode::OK).await;
    for (resource, id) in [
        ("rounds", graph.round),
        ("round_stats", graph.stat),
        ("round_metadata", graph.metadata),
        ("round_judges", graph.judge),
    ] {
        request(
            &app,
            &format!("records/{resource}/{id}/"),
            None,
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    assert_eq!(record(&app, "aliases", alias).await, alias_record);
    undo(&app, &deleted, StatusCode::OK).await;
    assert_eq!(correction_graph(&app).await, after);
}

#[tokio::test]
async fn agent_undo_preserves_later_round_edits_and_referenced_new_teams() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let graph = RoundRecords::seed(&pool).await;
    let app = support::router(pool.clone());
    let round = record(&app, "rounds", graph.round).await;
    let payload = batch(vec![update("rounds", &round, json!({"victor":2}))]);
    let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    assert_eq!(record(&app, "rounds", graph.round).await["victor"], 2);
    sqlx::query("UPDATE core_round SET victor=6 WHERE id=$1")
        .bind(graph.round)
        .execute(&pool)
        .await
        .unwrap();
    let blocked = undo(&app, &committed, StatusCode::CONFLICT).await;
    assert_eq!(blocked["detail"], "Later edits prevent undo.");
    assert_eq!(record(&app, "rounds", graph.round).await["victor"], 6);

    let payload = batch(vec![
        json!({"op":"create","resource":"teams","data":{"name":"New Team"}}),
    ]);
    let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    let team = committed["results"][0]["id"].as_i64().unwrap();
    let result = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_teamresult
        (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES ($1,$2,1,1,FALSE,TRUE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(team)
    .bind(graph.tournament)
    .fetch_one(&pool)
    .await
    .unwrap();
    let blocked = undo(&app, &committed, StatusCode::CONFLICT).await;
    assert!(
        blocked["detail"]
            .as_str()
            .unwrap()
            .contains("Later references")
    );
    assert_eq!(record(&app, "teams", team).await["name"], "New Team");
    assert_eq!(record(&app, "team_results", result).await["team_id"], team);
}

#[tokio::test]
async fn public_debater_search_changes_after_agent_commit_and_reverts_after_undo() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let school = school(&pool, "Index Fixture Campus").await;
    let debater = profile(&pool, "Avery Larkspur", school, Some("2025")).await;
    let state = support::state(pool);
    state.run_command("reindex_haystack", &[]).await.unwrap();
    let app = black_rod::app(state);
    let selector =
        Selector::parse(&format!("table tbody a[href='/core/debaters/{debater}']")).unwrap();
    let query = async |surname| {
        let (status, _, body) =
            support::send(&app, "GET", &format!("/search/?q={surname}"), &[], "").await;
        assert_eq!(status, StatusCode::OK);
        Html::parse_document(&body)
            .select(&selector)
            .map(|link| link.text().collect::<String>())
            .next()
    };
    assert_eq!(query("Larkspur").await.as_deref(), Some("Avery Larkspur"));
    assert_eq!(query("Quenby").await, None);
    let original = record(&app, "debaters", debater).await;
    let payload = batch(vec![update(
        "debaters",
        &original,
        json!({"last_name":"Quenby"}),
    )]);
    let mut preview = payload.clone();
    preview["dry_run"] = json!(true);
    request(&app, "batches/", Some(&preview), StatusCode::OK).await;
    assert_eq!(query("Larkspur").await.as_deref(), Some("Avery Larkspur"));
    assert_eq!(query("Quenby").await, None);

    let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    assert_eq!(query("Larkspur").await, None);
    assert_eq!(query("Quenby").await.as_deref(), Some("Avery Quenby"));
    undo(&app, &committed, StatusCode::OK).await;
    assert_eq!(query("Larkspur").await.as_deref(), Some("Avery Larkspur"));
    assert_eq!(query("Quenby").await, None);
}

#[tokio::test]
async fn agent_synthetic_merges_restore_complete_related_records_and_preserve_unrelated_points() {
    for (entity, resource) in [
        ("debater", "debaters"),
        ("school", "schools"),
        ("team", "teams"),
    ] {
        let (_directory, pool) = support::empty_sqlite().await;
        create_write_credential(&pool).await;
        let graph = RoundRecords::seed(&pool).await;
        let (source, target) = match entity {
            "debater" => (graph.synthetic, graph.canonical),
            "school" => (graph.synthetic_school, graph.canonical_school),
            "team" => (graph.government, graph.opposition),
            _ => unreachable!(),
        };
        let lookup = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_schoollookup (school_id,server_name)
            VALUES ($1,'original-school') RETURNING CAST(id AS BIGINT)",
        )
        .bind(graph.synthetic_school)
        .fetch_one(&pool)
        .await
        .unwrap();
        let claim = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_claimdebaterrequest
            (debater_id,requested_by_id,status,created_at,denial_reason)
            SELECT $1,id,'pending',CURRENT_TIMESTAMP,'' FROM core_user WHERE username='tab'
            RETURNING CAST(id AS BIGINT)",
        )
        .bind(graph.synthetic)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO core_coty (school_id,season,points,place,tied)
            VALUES ($1,'2025',1,1,FALSE),($2,'2025',2,2,FALSE)",
        )
        .bind(graph.canonical_school)
        .bind(graph.synthetic_school)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO core_toty (team_id,season,points,place,tied,marker_one,marker_two,marker_three,marker_four,marker_five,marker_six)
            VALUES ($1,'2025',1,1,FALSE,1,0,0,0,0,0),($2,'2025',2,2,FALSE,2,0,0,0,0,0)")
            .bind(graph.government).bind(graph.opposition).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO core_qualpoints (debater_id,season,points)
            VALUES ($1,'2025',3)",
        )
        .bind(graph.synthetic)
        .execute(&pool)
        .await
        .unwrap();
        let unrelated = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_qualpoints (debater_id,season,points)
            VALUES ($1,'2024',4),($1,'2025',4) RETURNING CAST(id AS BIGINT)",
        )
        .bind(graph.opponent)
        .fetch_all(&pool)
        .await
        .unwrap();
        let claim_owner = || {
            sqlx::query_scalar::<_, i64>(
                "SELECT CAST(debater_id AS BIGINT) FROM core_claimdebaterrequest WHERE id=$1",
            )
            .bind(claim)
            .fetch_optional(&pool)
        };
        let app = support::router(pool.clone());
        let before = correction_graph(&app).await;
        let source_record = record(&app, resource, source).await;
        let target_record = record(&app, resource, target).await;
        let payload = batch(vec![json!({
            "op":"merge_synthetic","entity_type":entity,"source_id":source,"target_id":target,
            "source_revision":source_record["revision"],"target_revision":target_record["revision"]
        })]);
        let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
        assert_eq!(committed["results"][0]["target_id"], target);
        assert!(
            !committed
                .to_string()
                .contains("fixture-private@example.invalid")
        );
        for row in committed["changes"].as_array().unwrap() {
            if row["model"] == "core.QualPoints" {
                assert!(!unrelated.contains(&row["id"].as_i64().unwrap()));
            }
        }
        request(
            &app,
            &format!("records/{resource}/{source}/"),
            None,
            StatusCode::NOT_FOUND,
        )
        .await;
        if entity == "school" {
            assert_eq!(
                record(&app, "school_lookups", lookup).await["school_id"],
                target
            );
        }
        let new_owner = (entity != "debater").then_some(graph.synthetic);
        assert_eq!(claim_owner().await.unwrap(), new_owner);
        let after = correction_graph(&app).await;

        let reverse = undo(&app, &committed, StatusCode::OK).await;
        assert_eq!(correction_graph(&app).await, before, "{entity} undo");
        assert_eq!(claim_owner().await.unwrap(), Some(graph.synthetic));
        undo(&app, &reverse, StatusCode::OK).await;
        assert_eq!(correction_graph(&app).await, after, "{entity} redo");
        assert_eq!(claim_owner().await.unwrap(), new_owner);
    }
}

#[tokio::test]
async fn agent_corrects_co_hosts_and_a_school_merge_credits_each_tournament_once() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let records = RoundRecords::seed(&pool).await;
    let (source, target) = (records.synthetic_school, records.canonical_school);
    let main = school(&pool, "Main Fixture Host").await;
    let hosted_by_target = records.tournament;
    let joint = tournament(&pool, "Joint Fixture Open", main).await;
    let partnered = tournament(&pool, "Partnered Fixture Open", main).await;
    let app = support::router(pool);
    let co_hosts = async || {
        let mut stored = Vec::new();
        for id in [hosted_by_target, joint, partnered] {
            stored.push(record(&app, "tournaments", id).await["co_hosts"].clone());
        }
        stored
    };
    let none = vec![json!([]); 3];
    assert_eq!(co_hosts().await, none);
    let mut operations = Vec::new();
    for (id, schools) in [
        (hosted_by_target, json!([source])),
        (joint, json!([target, source])),
        (partnered, json!([source])),
    ] {
        let current = record(&app, "tournaments", id).await;
        operations.push(update(
            "tournaments",
            &current,
            json!({"co_hosts": schools}),
        ));
    }
    let changed = request(&app, "batches/", Some(&batch(operations)), StatusCode::OK).await;
    let corrected = co_hosts().await;
    assert_eq!(
        corrected,
        [json!([source]), json!([target, source]), json!([source])]
    );

    let merge = batch(vec![json!({
        "op":"merge_synthetic","entity_type":"school","source_id":source,"target_id":target,
        "source_revision":record(&app, "schools", source).await["revision"],
        "target_revision":record(&app, "schools", target).await["revision"],
    })]);
    let merged = request(&app, "batches/", Some(&merge), StatusCode::OK).await;
    assert_eq!(
        co_hosts().await,
        [json!([]), json!([target]), json!([target])]
    );
    undo(&app, &merged, StatusCode::OK).await;
    assert_eq!(co_hosts().await, corrected);
    undo(&app, &changed, StatusCode::OK).await;
    assert_eq!(co_hosts().await, none);
}

#[tokio::test]
async fn agent_canonical_merge_deduplicates_aliases_and_reindexes_scores_then_restores_them() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let graph = RoundRecords::seed(&pool).await;
    sqlx::query("UPDATE core_debater SET synthetic=FALSE,temporary=FALSE WHERE id=$1")
        .bind(graph.synthetic)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_debateralias (debater_id,source_name,normalized_name,created_at,updated_at)
        VALUES ($1,'A Imported','a imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)")
        .bind(graph.canonical).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_roundstats
        (debater_id,round_id,speaks,ranks,debater_role,metadata,score_index,source_status,stage)
        VALUES ($1,$2,28,1,'LO','{}',1,'','prelim')",
    )
    .bind(graph.canonical)
    .bind(graph.round)
    .execute(&pool)
    .await
    .unwrap();
    let result: i64 = sqlx::query_scalar(
        "INSERT INTO core_teamresult (tournament_id,team_id,type_of_place,place,ghost_points,counts_for_points)
         VALUES ($1,$2,1,1,FALSE,TRUE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(graph.tournament)
    .bind(graph.government)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_teamresult_hidden_from_debaters (teamresult_id,debater_id) VALUES ($1,$2)")
        .bind(result).bind(graph.synthetic).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
         VALUES ($1,$2,1,1,FALSE,TRUE,TRUE)",
    )
    .bind(graph.tournament)
    .bind(graph.synthetic)
    .execute(&pool)
    .await
    .unwrap();
    let hidden_awards = || {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT CAST(h.debater_id AS BIGINT),CAST(s.debater_id AS BIGINT)
             FROM core_teamresult_hidden_from_debaters h JOIN core_speakerresult s
             ON s.tournament_id=$2 AND s.hidden_from_profile
             WHERE h.teamresult_id=$1",
        )
        .bind(result)
        .bind(graph.tournament)
        .fetch_all(&pool)
    };
    assert_eq!(
        hidden_awards().await.unwrap(),
        [(graph.synthetic, graph.synthetic)]
    );
    let app = support::router(pool.clone());
    let before = correction_graph(&app).await;
    let source = record(&app, "debaters", graph.synthetic).await;
    let target = record(&app, "debaters", graph.canonical).await;
    let payload = batch(vec![json!({
        "op":"merge_debaters","source_id":graph.synthetic,"target_id":graph.canonical,
        "source_revision":source["revision"],"target_revision":target["revision"],
    })]);
    let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    assert_eq!(committed["results"][0]["source_id"], graph.synthetic);
    assert_eq!(
        hidden_awards().await.unwrap(),
        [(graph.canonical, graph.canonical)]
    );
    let aliases = request(&app, "records/aliases/", None, StatusCode::OK).await;
    let aliases = aliases["results"].as_array().unwrap();
    assert_eq!(aliases.len(), 1);
    assert_eq!(aliases[0]["debater_id"], graph.canonical);
    let canonical_alias = aliases[0]["id"].as_i64().unwrap();
    assert_eq!(
        record(&app, "round_metadata", graph.metadata).await["gov_1_alias_id"],
        canonical_alias
    );
    assert_eq!(
        record(&app, "round_judges", graph.judge).await["debater_alias_id"],
        canonical_alias
    );
    let stats = request(
        &app,
        &format!("records/round_stats/?debater_id={}", graph.canonical),
        None,
        StatusCode::OK,
    )
    .await;
    let mut scores: Vec<_> = stats["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["score_index"].as_i64().unwrap(),
                row["speaks"].as_str().unwrap(),
            )
        })
        .collect();
    scores.sort();
    assert_eq!(scores, [(1, "28.0000"), (2, "27.5000")]);
    undo(&app, &committed, StatusCode::OK).await;
    assert_eq!(correction_graph(&app).await, before);
    assert_eq!(
        hidden_awards().await.unwrap(),
        [(graph.synthetic, graph.synthetic)]
    );
    assert_eq!(
        record(&app, "aliases", graph.alias).await["debater_id"],
        graph.synthetic
    );
}

#[tokio::test]
async fn agent_replaces_the_synthetic_roster_and_undo_restores_memberships() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let graph = RoundRecords::seed(&pool).await;
    let app = support::router(pool);
    let before = correction_graph(&app).await;
    let team = record(&app, "teams", graph.government).await;
    assert_eq!(team["synthetic"], true);
    assert_eq!(team["debaters"], json!([graph.synthetic]));
    let payload = batch(vec![update(
        "teams",
        &team,
        json!({"debaters":[graph.canonical]}),
    )]);
    let committed = request(&app, "batches/", Some(&payload), StatusCode::OK).await;
    assert_eq!(
        record(&app, "teams", graph.government).await["debaters"],
        json!([graph.canonical])
    );
    undo(&app, &committed, StatusCode::OK).await;
    assert_eq!(correction_graph(&app).await, before);
}

#[tokio::test]
async fn agent_validation_rejects_invalid_payloads_and_public_proxy_requires_bearer_access() {
    let (_directory, pool) = support::empty_sqlite().await;
    create_write_credential(&pool).await;
    let graph = RoundRecords::seed(&pool).await;
    let app = support::router(pool.clone());
    let round = record(&app, "rounds", graph.round).await;
    let mut preview = batch(vec![update("rounds", &round, json!({"victor":2}))]);
    preview["dry_run"] = json!("true");
    let mut camel_case = batch(vec![update("rounds", &round, json!({"victor":2}))]);
    camel_case["dryRun"] = json!(true);
    let victor = batch(vec![update("rounds", &round, json!({"victor":999}))]);
    for malformed in [json!([]), json!({}), preview, camel_case, victor] {
        request(&app, "batches/", Some(&malformed), StatusCode::BAD_REQUEST).await;
    }
    for path in [
        "records/rounds/?limit=0",
        "records/rounds/?gov_id__regex=test",
    ] {
        request(&app, path, None, StatusCode::BAD_REQUEST).await;
    }
    assert_eq!(record(&app, "rounds", graph.round).await, round);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_agentchangeset")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let public = browser
        .get(
            &app,
            "/llm/?endpoint=%2Fapi%2Fagent%2Fv1%2Frecords%2Frounds%2F",
        )
        .await;
    assert_eq!(public.0, StatusCode::UNAUTHORIZED);
}
