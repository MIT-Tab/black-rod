use std::sync::Arc;

use sqlx::AnyPool;

use super::*;
use crate::{
    AppState,
    elo::{
        Compute, cache_signatures, compute, invalidate, profiles, rating, result, save, version,
    },
};

async fn round_fixtures() -> AnyPool {
    sqlx::any::install_default_drivers();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    sqlx::raw_sql(
            r#"INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
            VALUES (1,'ELO University','EU',TRUE,FALSE,FALSE);
            INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Alex'),(2,'Blair');
            INSERT INTO core_debater (id,first_name,last_name,status,first_season,latest_season,
                alias_group_id,dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
            VALUES (1,'Alex','Rookie',1,'2025','2025',1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (2,'Alex','Transfer',1,'2025','2025',1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (3,'Blair','Veteran',1,'2024','2024',2,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (4,'Blair','Transfer',1,'2025','2025',2,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (5,'Cameron','Speaker',1,'2023','2025',NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (6,'Drew','Speaker',1,'2023','2025',NULL,FALSE,FALSE,'[]',FALSE,'',FALSE);
            UPDATE core_debater SET school_id=1;
            INSERT INTO core_team (id,name,short_name,synthetic) VALUES
                (1,'Government','',FALSE),(2,'Opposition','',FALSE);
            INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,2),(1,4),(2,5),(2,6);
            INSERT INTO core_tournament (id,name,short_name,manual_name,season,date,num_rounds,num_teams,
                num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
                qual_type,autoqual_bar,name_suffix,online_qual_points)
            VALUES (1,'ELO Open','','ELO Open','2025','2025-10-01',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE),
                   (2,'Newcomer Cup','','Newcomer Cup','2025','2025-10-08',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,9,0,0,FALSE),
                   (3,'Prior Open','','Prior Open','2024','2024-10-01',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE),
                   (4,'Invitational','','Invitational (Novice)','2025','2025-10-15',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE),
                   (5,'Campus Classic','','','2025','2025-10-22',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,7,0,0,FALSE),
                   (6,'Winter ProAm','','','2025','2025-10-29',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE);
            INSERT INTO core_round (id,round_number,victor,gov_id,opp_id,tournament_id,
                import_key,import_origin,metadata,round_label,stage)
            VALUES (1,1,1,1,2,1,'','','{}','P1','prelim'),
                   (2,2,2,1,2,1,'','file_backup','{}','E2','outround'),
                   (3,3,2,1,2,1,'','file_backup','{}','E2','outround'),
                   (4,4,3,1,2,1,'','','{"winner":"a"}','Forfeit','prelim'),
                   (5,5,7,1,2,1,'','','{"winner":"a"}','Bye','prelim'),
                   (6,1,1,1,2,2,'','','{}','P1','prelim'),
                   (7,1,1,1,2,3,'','','{}','P1','prelim'),
                   (8,1,1,1,2,4,'','','{}','P1','prelim'),
                   (9,1,1,1,2,5,'','','{}','P1','prelim'),
                   (10,1,1,1,2,6,'','','{}','P1','prelim');
            INSERT INTO core_roundstats (round_id,debater_id,speaks,ranks,metadata,score_index,source_status,stage)
            VALUES (1,2,28,1,'{}',0,'','prelim'),(1,5,27,2,'{}',0,'','prelim'),
                   (4,2,28,1,'{}',0,'','prelim'),(4,4,27,2,'{}',0,'','prelim'),
                   (4,5,26,3,'{}',0,'','prelim'),(4,6,25,4,'{}',0,'','prelim'),
                   (5,2,28,1,'{}',0,'','prelim');
            INSERT INTO core_debateralias (id,debater_id,source_name,normalized_name,created_at,updated_at)
            VALUES (1,2,'Alex Imported','alex imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP),
                   (2,4,'Blair Imported','blair imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP),
                   (3,5,'Cameron Imported','cameron imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP),
                   (4,6,'Drew Imported','drew imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP);
            INSERT INTO core_importedroundmetadata (id,round_id,gov_1_alias_id,gov_2_alias_id,
                opp_1_alias_id,opp_2_alias_id,raw_result_code,raw_outcome_text)
            VALUES (1,2,1,2,3,4,'',''),(2,3,1,2,3,4,'','');
            INSERT INTO core_tournamentimport (id,tournament_id,import_type,original_file_name,source_hash,imported_at)
            VALUES (1,1,'forum','runtime-source.json','',CURRENT_TIMESTAMP);
            INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id)
            VALUES (1,1),(2,1);"#,
        )
        .execute(&pool)
        .await
        .unwrap();
    pool
}

const RATING_SETTINGS: rating::Settings = rating::Settings {
    start: 1500.0,
    k_max: 40.0,
    k_min: 10.0,
    decay: 75.0,
    win_share: 0.5,
    loss_share: 0.5,
    exclude_proam: false,
};

#[tokio::test]
async fn agent_commit_and_undo_each_advance_the_elo_fingerprint_while_preview_does_not() {
    use axum::{
        body::Body,
        extract::{Request, State},
        http::StatusCode,
    };
    use http_body_util::BodyExt;
    use serde_json::json;
    use uuid::Uuid;

    let pool = round_fixtures().await;
    let actor = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos)
         VALUES ('elo-fixture','','','','',CURRENT_TIMESTAMP,TRUE,TRUE,TRUE,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let (token, hash) = crate::agent::new_credential().unwrap();
    sqlx::query("INSERT INTO core_agentcredential (name,token_hash,created_by_id,expires_at,can_write,created_at)
        VALUES ('ELO fixture',$1,$2,'2099-01-01 00:00:00',TRUE,CURRENT_TIMESTAMP)")
        .bind(hash).bind(actor).execute(&pool).await.unwrap();
    let state = AppState::new(pool.clone(), 2025);
    let send = async |path: &str, payload: Option<&Value>| {
        let request = Request::builder()
            .method(if payload.is_some() { "POST" } else { "GET" })
            .uri(format!("/api/agent/v1/{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(payload.map_or_else(Body::empty, |payload| Body::from(payload.to_string())))
            .unwrap();
        let response = crate::agent::endpoint(State(state.clone()), request).await;
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes();
        assert_eq!(
            parts.status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    let current_fingerprint = async || {
        let mut conn = pool.acquire().await.unwrap();
        let people = People::load(&mut conn).await.unwrap();
        fingerprint(&mut conn, &people).await.unwrap()
    };
    let before = current_fingerprint().await;
    let round = send("records/rounds/1/", None).await;
    let mut payload = json!({
        "request_id": Uuid::new_v4(), "reason":"Fixture outcome correction", "dry_run":true,
        "operations":[{"op":"update","resource":"rounds","id":1,"revision":round["revision"],"data":{"victor":2}}]
    });
    let preview = send("batches/", Some(&payload)).await;
    assert_eq!(current_fingerprint().await, before);
    payload["dry_run"] = json!(false);
    payload["expected_change_hash"] = preview["change_hash"].clone();
    let applied = send("batches/", Some(&payload)).await;
    let changed = current_fingerprint().await;
    assert_ne!(changed, before);
    assert_eq!(send("records/rounds/1/", None).await["victor"], 2);
    let reverse = json!({"request_id":Uuid::new_v4(),"reason":"Restore the fixture outcome"});
    send(&format!("batches/{}/undo/", applied["id"]), Some(&reverse)).await;
    assert_ne!(current_fingerprint().await, changed);
    assert_eq!(send("records/rounds/1/", None).await, round);
}

#[tokio::test]
async fn round_ingestion_respects_linked_speakers_import_sources_and_rated_outcomes() {
    let pool = round_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    let people = People::load(&mut conn).await.unwrap();
    let rounds = ingest(
        &mut conn,
        &people,
        &BTreeSet::from(["2025".to_owned()]),
        false,
    )
    .await
    .unwrap();
    let [prelim, outround] = rounds.debates.as_slice() else {
        panic!("expected one rated preliminary round and one imported elimination round");
    };
    assert_eq!(rounds.tournaments, 1);
    assert!(!prelim.elimination && !prelim.pro_am);
    assert_eq!(prelim.winner, 0);
    assert_eq!(
        prelim.teams,
        [
            vec![(1, "Alex Transfer".into())],
            vec![(5, "Cameron Speaker".into())]
        ]
    );
    assert!(outround.elimination && outround.pro_am);
    assert_eq!(outround.winner, 1);
    assert_eq!(
        outround.teams,
        [
            vec![(1, "Alex Imported".into()), (3, "Blair Imported".into())],
            vec![(5, "Cameron Imported".into()), (6, "Drew Imported".into())],
        ]
    );

    let all = rating::compute(rounds.tournaments, &rounds.debates, RATING_SETTINGS);
    let appearances: BTreeMap<_, _> = all
        .players
        .iter()
        .map(|(id, player)| (*id, (player.current.rounds, player.current.out)))
        .collect();
    assert_eq!(
        appearances,
        BTreeMap::from([(1, (2, 1)), (3, (1, 1)), (5, (2, 1)), (6, (1, 1))])
    );
    let without_proam = rating::compute(
        rounds.tournaments,
        &rounds.debates,
        rating::Settings {
            exclude_proam: true,
            ..RATING_SETTINGS
        },
    );
    assert_eq!(
        (
            without_proam.prelims,
            without_proam.outrounds,
            without_proam.excluded
        ),
        (1, 0, 1)
    );
    let ratings: Vec<_> = without_proam
        .players
        .iter()
        .map(|(id, player)| (*id, player.current.elo))
        .collect();
    assert_eq!(ratings, [(1, 1520.0), (5, 1480.0)]);
}

#[tokio::test]
async fn partial_manual_ballots_rate_the_scored_speaker_and_both_scored_opponents() {
    let pool = round_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    sqlx::query(
        "INSERT INTO core_roundstats
         (round_id,debater_id,speaks,ranks,metadata,score_index,source_status,stage)
         VALUES (1,4,NULL,NULL,'{}',0,'','prelim'),(1,6,26,3,'{}',0,'','prelim')",
    )
    .execute(&mut *conn)
    .await
    .unwrap();
    let people = People::load(&mut conn).await.unwrap();
    let rounds = ingest(
        &mut conn,
        &people,
        &BTreeSet::from(["2025".to_owned()]),
        false,
    )
    .await
    .unwrap();
    let [prelim, _] = rounds.debates.as_slice() else {
        panic!("expected one preliminary round and one outround");
    };
    assert_eq!(
        prelim.teams,
        [
            vec![(1, "Alex Transfer".into())],
            vec![(5, "Cameron Speaker".into()), (6, "Drew Speaker".into())],
        ]
    );
    let result = rating::compute(
        rounds.tournaments,
        std::slice::from_ref(prelim),
        RATING_SETTINGS,
    );
    assert_eq!(result.prelims, 1);
    assert_eq!(result.outrounds, 0);
    let ratings: Vec<_> = result
        .players
        .iter()
        .map(|(id, player)| (*id, player.current.rounds, player.current.elo))
        .collect();
    assert_eq!(ratings, [(1, 1, 1520.0), (5, 1, 1480.0), (6, 1, 1480.0)]);
}

#[tokio::test]
async fn imported_rounds_use_the_first_linked_source_to_identify_duplicate_forum_ballots() {
    let pool = round_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO core_tournamentimport (id,tournament_id,import_type,original_file_name,source_hash,imported_at)
         VALUES (2,1,'file_backup','alternate-source.json','backup',CURRENT_TIMESTAMP);
         INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id)
         VALUES (1,2),(2,2);",
    ).execute(&mut *conn).await.unwrap();
    let people = People::load(&mut conn).await.unwrap();
    let seasons = BTreeSet::from(["2025".to_owned()]);
    let forums = ingest(&mut conn, &people, &seasons, false).await.unwrap();
    assert_eq!(
        forums
            .debates
            .iter()
            .filter(|round| round.elimination)
            .count(),
        1
    );
    sqlx::query("DELETE FROM core_importedroundmetadata_sources WHERE tournamentimport_id=1")
        .execute(&mut *conn)
        .await
        .unwrap();
    let backups = ingest(&mut conn, &people, &seasons, false).await.unwrap();
    let imported: Vec<_> = backups
        .debates
        .iter()
        .filter(|round| round.elimination)
        .collect();
    assert_eq!(imported.len(), 2);
    for round in imported {
        assert_eq!(round.teams, forums.debates[1].teams);
        assert_eq!(round.winner, 1);
    }
}

#[tokio::test]
async fn dashboard_rows_rank_scored_speakers_and_follow_qualification_and_manual_preferences() {
    let pool = round_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    let people = People::load(&mut conn).await.unwrap();
    let rounds = ingest(
        &mut conn,
        &people,
        &BTreeSet::from(["2025".to_owned()]),
        false,
    )
    .await
    .unwrap();
    let ratings = rating::compute(
        rounds.tournaments,
        &rounds.debates,
        rating::Settings {
            exclude_proam: true,
            ..RATING_SETTINGS
        },
    );
    let display = profiles::Settings {
        active: (2025, 2025),
        min_rounds: 1,
        min_out: 0,
        exclude_dino: false,
    };
    let dashboard = async |conn: &mut AnyConnection| {
        let people = People::load(conn).await.unwrap();
        serde_json::to_value(
            profiles::dashboard(conn, &people, &ratings, display)
                .await
                .unwrap(),
        )
        .unwrap()
    };
    let initial = dashboard(&mut conn).await;
    assert_eq!(initial["qual_data_available"], false);
    assert_eq!(initial["excluded_default_opt_out_debaters"], 0);
    let rows = initial["ranking_rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (row, rank, name, elo) in [
        (&rows[0], 1, "Alex Transfer", 1520.0),
        (&rows[1], 2, "Cameron Speaker", 1480.0),
    ] {
        assert_eq!(row["rank"], rank);
        assert_eq!(row["name"], name);
        assert_eq!(row["elo"], elo);
        assert_eq!(row["rounds"], 1);
        assert_eq!(row["prelim_rounds"], 1);
        assert_eq!(row["outround_rounds"], 0);
    }

    sqlx::query("UPDATE core_debater SET elo_manual_opt='opt_out' WHERE id=1")
        .execute(&mut *conn)
        .await
        .unwrap();
    let opt_out = dashboard(&mut conn).await;
    assert_eq!(opt_out["qual_data_available"], false);
    assert_eq!(opt_out["excluded_default_opt_out_debaters"], 1);
    assert_eq!(opt_out["ranking_rows"][0]["name"], "Cameron Speaker");
    assert_eq!(opt_out["ranking_rows"].as_array().unwrap().len(), 1);

    sqlx::raw_sql(
        "UPDATE core_debater SET elo_manual_opt='' WHERE id=1;
         UPDATE core_debater SET elo_manual_opt='opt_in' WHERE id=2;
         INSERT INTO core_qual (season,qual_type,debater_id,points,place,tied)
         VALUES ('2025',0,3,12,1,FALSE);",
    )
    .execute(&mut *conn)
    .await
    .unwrap();
    let opt_in = dashboard(&mut conn).await;
    assert_eq!(opt_in["qual_data_available"], true);
    assert_eq!(opt_in["excluded_default_opt_out_debaters"], 1);
    assert_eq!(
        opt_in["ranking_rows"].as_array().unwrap().as_slice(),
        std::slice::from_ref(&rows[0])
    );

    sqlx::query("UPDATE core_debater SET latest_season='2026' WHERE id=1")
        .execute(&mut *conn)
        .await
        .unwrap();
    let renewed = dashboard(&mut conn).await;
    assert_eq!(renewed["ranking_rows"][0]["name"], "Alex Rookie");
}

#[tokio::test]
async fn ingestion_always_excludes_proam_and_includes_novice_when_requested() {
    let pool = round_fixtures().await;
    let mut conn = pool.acquire().await.unwrap();
    let people = People::load(&mut conn).await.unwrap();
    let seasons = BTreeSet::from(["2025".to_owned()]);
    let open = ingest(&mut conn, &people, &seasons, false).await.unwrap();
    assert_eq!(open.tournaments, 1);
    assert!(
        open.debates
            .iter()
            .all(|debate| debate.tournament_key == "1:2025:ELO Open")
    );
    assert_eq!(open.debates.len(), 2);
    let with_novice = ingest(&mut conn, &people, &seasons, true).await.unwrap();
    assert_eq!(with_novice.tournaments, 3);
    let tournaments: Vec<_> = with_novice
        .debates
        .iter()
        .map(|debate| debate.tournament_key.as_str())
        .collect();
    assert_eq!(
        tournaments,
        [
            "1:2025:ELO Open",
            "1:2025:ELO Open",
            "2:2025:Newcomer Cup",
            "4:2025:Invitational"
        ]
    );
}

#[tokio::test]
async fn runtime_cache_reuses_the_appropriate_layer_when_filters_change() {
    let state = AppState::new(round_fixtures().await, 2025);
    let config = Compute {
        seasons: (2025, 2025),
        rating: RATING_SETTINGS,
    };
    let display = profiles::Settings {
        active: (2025, 2025),
        min_rounds: 1,
        min_out: 0,
        exclude_dino: false,
    };
    let generation = version(&state).await;
    let base = compute(&state, generation, config, display)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(base.ranking_rows.len(), 4);
    let (input_key, input) = state.elo.ingestion.iter().next().unwrap();
    let (rating_key, original_ratings) = state.elo.ratings.iter().next().unwrap();

    let repeated = compute(&state, generation, config, display)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(repeated).unwrap(),
        serde_json::to_value(&base).unwrap()
    );
    let display_change = compute(
        &state,
        generation,
        config,
        profiles::Settings {
            min_rounds: 2,
            ..display
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(display_change.ranking_rows.len(), 2);
    assert_eq!(state.elo.ratings.iter().count(), 1);
    assert!(Arc::ptr_eq(
        &state.elo.ratings.get(&*rating_key).await.unwrap(),
        &original_ratings
    ));

    let adjusted = Compute {
        rating: rating::Settings {
            start: 1600.0,
            ..config.rating
        },
        ..config
    };
    let rating_change = compute(&state, generation, adjusted, display)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rating_change.ranking_rows.len(), base.ranking_rows.len());
    let before = serde_json::to_value(base).unwrap();
    let after = serde_json::to_value(rating_change).unwrap();
    let highest = |result: &Value| result["ranking_rows"][0]["elo"].as_f64().unwrap();
    assert!((highest(&after) - highest(&before) - 100.0).abs() < 1e-9);
    assert_eq!(state.elo.ratings.iter().count(), 2);
    assert_eq!(state.elo.ingestion.iter().count(), 1);
    assert!(Arc::ptr_eq(
        &state.elo.ingestion.get(&*input_key).await.unwrap(),
        &input
    ));

    let newer = invalidate(&state).await;
    assert!(newer > generation);
    assert!(state.elo.ingestion.get(&*input_key).await.is_none());
    assert!(state.elo.ratings.get(&*rating_key).await.is_none());
    let rebuilt = compute(&state, newer, config, display)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(serde_json::to_value(rebuilt).unwrap(), before);
}

#[tokio::test]
async fn dashboard_cache_round_trips_only_matching_user_settings_and_namespace() {
    let pool = round_fixtures().await;
    let shared = std::env::var("BLACK_ROD_TEST_MEMCACHED_ADDR")
        .ok()
        .map(|address| address.parse::<std::net::SocketAddr>().unwrap());
    for shared in [None].into_iter().chain(shared.map(Some)) {
        let mut writer = AppState::new(pool.clone(), 2025);
        let mut reader = writer.clone();
        if let Some(address) = shared {
            assert!(address.ip().is_loopback());
            let cache = crate::cache::Memcached::for_loopback_test(address);
            writer.memcached = Some(cache.clone());
            reader = AppState::new(pool.clone(), 2025);
            reader.memcached = Some(cache);
        }
        let generation = version(&writer)
            .await
            .expect("read the writer's ELO cache namespace");
        assert_eq!(version(&reader).await, Some(generation));
        let config = Compute {
            seasons: (2025, 2025),
            rating: RATING_SETTINGS,
        };
        let display = profiles::Settings {
            active: (2025, 2025),
            min_rounds: 1,
            min_out: 0,
            exclude_dino: false,
        };
        let computed = Arc::new(
            compute(&writer, Some(generation), config, display)
                .await
                .unwrap()
                .unwrap(),
        );
        let expected = serde_json::to_value(computed.as_ref()).unwrap();
        assert_eq!(expected["ranking_rows"].as_array().unwrap().len(), 4);

        let latest = |generation: u64, user: u64| {
            format!(":1:elo_dashboard_state:v{generation}:user:{user}")
        };
        let settings = |latest: &str, compute: &str, display: &str| {
            format!("{latest}:compute:{compute}:display:{display}")
        };
        let (compute_key, display_key) = cache_signatures(config, display);
        let first = latest(generation, 77);
        let matched = settings(&first, &compute_key, &display_key);
        save(
            &writer,
            first.clone(),
            matched.clone(),
            (&compute_key, &display_key),
            computed,
        )
        .await;
        for key in [&first, &matched] {
            let cached = result(&reader, Some(key)).await.unwrap();
            assert_eq!(serde_json::to_value(cached.as_ref()).unwrap(), expected);
        }

        let (_, different_display) = cache_signatures(
            config,
            profiles::Settings {
                min_rounds: 2,
                ..display
            },
        );
        let (different_compute, _) = cache_signatures(
            Compute {
                rating: rating::Settings {
                    start: 1600.0,
                    ..config.rating
                },
                ..config
            },
            display,
        );
        for key in [
            latest(generation, 88),
            settings(&first, &compute_key, &different_display),
            settings(&first, &different_compute, &display_key),
        ] {
            assert!(result(&reader, Some(&key)).await.is_none(), "{key}");
        }
        let newer = invalidate(&writer).await.unwrap();
        assert!(newer > generation);
        assert_eq!(version(&reader).await, Some(newer));
        assert!(result(&reader, Some(&latest(newer, 77))).await.is_none());
    }
}
