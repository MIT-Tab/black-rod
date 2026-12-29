use black_rod::migrations::migrate;
use sqlx::{
    AnyPool,
    any::{AnyPoolOptions, install_default_drivers},
};

async fn sqlite() -> AnyPool {
    install_default_drivers();
    AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap()
}

#[tokio::test]
async fn initializes_sqlite_with_permissions_and_preserves_data_on_rerun() {
    let pool = sqlite().await;
    migrate(&pool).await.unwrap();
    let permissions = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM auth_permission")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(permissions > 200);
    sqlx::query("INSERT INTO core_school (name, included_in_oty, short_name, temporary, synthetic) VALUES ('Fixture School', TRUE, '', FALSE, FALSE)")
        .execute(&pool)
        .await
        .unwrap();

    migrate(&pool).await.unwrap();
    let stored = sqlx::query_scalar::<_, String>("SELECT name FROM core_school")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(stored, ["Fixture School"]);
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_optional(&pool)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn adopts_the_legacy_schema_only_after_the_cutover_migration() {
    let pool = sqlite().await;
    migrate(&pool).await.unwrap();
    sqlx::raw_sql(
        "DROP TABLE core_linkraceresult;
         DROP TABLE core_linkrace;
         DROP TABLE core_linkracedaily;
         DROP TABLE core_immaculategridduelplay;
         DROP TABLE core_immaculategridduelgame;
         DROP TABLE core_immaculategridduelseries;
         DROP INDEX grid_archived_best;
         DROP INDEX grid_archived_personal;
         ALTER TABLE core_immaculategridinfiniteplay DROP COLUMN archive_reason;
         ALTER TABLE core_immaculategridinfiniteplay DROP COLUMN archive_clues;
         ALTER TABLE core_immaculategridboard DROP COLUMN archive_reason;
         ALTER TABLE core_immaculategridboard DROP COLUMN archive_clues;
         DROP TRIGGER grid_infinite_score_new;
         DROP TRIGGER grid_infinite_score_changed;
         DROP TRIGGER grid_daily_score_new;
         DROP TRIGGER grid_daily_score_changed;
         DROP INDEX grid_infinite_best;
         DROP INDEX grid_infinite_personal;
         DROP INDEX grid_daily_best;
         ALTER TABLE core_immaculategridinfiniteplay DROP COLUMN score;
         ALTER TABLE core_immaculategridinfiniteplay DROP COLUMN finished;
         ALTER TABLE core_immaculategridplay DROP COLUMN score;
         ALTER TABLE core_immaculategridplay DROP COLUMN finished;
         ALTER TABLE core_immaculategridboard DROP COLUMN score_explanations;
         ALTER TABLE core_tournament DROP COLUMN recovered;
         ALTER TABLE core_tournament DROP COLUMN source_url;
         ALTER TABLE core_debater DROP COLUMN recovered;
         ALTER TABLE core_school DROP COLUMN recovered;
         ALTER TABLE core_team DROP COLUMN recovered;
         DROP INDEX core_tournament_forum_publication_id;
         ALTER TABLE core_tournament DROP COLUMN forum_publication_id;
         ALTER TABLE core_tournament DROP COLUMN forum_tab_cards_synced;
         DROP INDEX core_importedroundjudge_judge;
         ALTER TABLE core_importedroundjudge DROP COLUMN judge_id;
         ALTER TABLE core_tournamentimport DROP COLUMN tab_cards;
         DROP TABLE core_judge;
         DROP TABLE core_tournament_co_hosts;
         DROP TABLE black_rod_schema_migrations;
         CREATE TABLE django_migrations (app TEXT, name TEXT);",
    )
    .execute(&pool)
    .await
    .unwrap();

    let error = migrate(&pool).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("0080_immaculate_grid_infinite_play")
    );
    assert!(
        sqlx::query("SELECT version FROM black_rod_schema_migrations")
            .fetch_optional(&pool)
            .await
            .is_err()
    );

    sqlx::query(
        "INSERT INTO django_migrations VALUES ('core', '0080_immaculate_grid_infinite_play')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
         VALUES (1,'Legacy University','',TRUE,FALSE,FALSE);
         INSERT INTO core_debater (id,first_name,last_name,status,school_id,
             dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
         VALUES (1,'Legacy','Qualifier',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE);
         INSERT INTO core_qualpoints (debater_id,season,points) VALUES (1,'2025',10),(1,'2026',10);
         INSERT INTO core_qual (debater_id,season,qual_type,points,place,tied)
         VALUES (1,'2025',2,-1,-1,FALSE),(1,'2026',2,-1,-1,FALSE);
         INSERT INTO core_coty (school_id,season,points,place,tied)
         VALUES (1,'2025',16,1,FALSE),(1,'2026',10,1,FALSE);
         INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'Legacy Government','LG',FALSE),(2,'Legacy Opposition','LO',FALSE);
         INSERT INTO core_tournament (id,name,num_rounds,season,num_teams,num_novice_teams,
             num_debaters,num_novice_debaters,qual,noty,soty,toty,host_id,date,qual_type,
             autoqual_bar,name_suffix,manual_name,online_qual_points,short_name)
         VALUES (1,'Legacy Manual Open',5,'2024',20,0,40,0,TRUE,TRUE,TRUE,TRUE,1,
                 '2024-02-10',0,0,0,'Legacy Manual Open',FALSE,'Legacy Open');
         INSERT INTO core_round (id,round_number,victor,gov_id,opp_id,tournament_id,import_key,
             import_origin,metadata,round_label,stage,elim_size)
         VALUES (1,7,1,1,2,1,'','manual',
                 '{\"record_origin\":\"trusted_pre_import_manual_round\",
                   \"preserved_by_round_import_migration\":true}','QF','outround',8),
                (2,1,2,1,2,1,'','manual','{}','P1','prelim',NULL);
         INSERT INTO core_roundstats (round_id,debater_id,speaks,ranks,debater_role,
             metadata,score_index,source_status,stage)
         VALUES (1,1,NULL,NULL,NULL,'{}',0,'','outround'),
                (2,1,27.5,1,'PM','{}',0,'','prelim'),
                (2,1,28.5,2,'MO','{}',1,'','prelim');
         INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
             is_active,is_staff,is_superuser,can_view_private_videos)
         VALUES (1,'Player','','','','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE);
         INSERT INTO core_immaculategridinfiniteplay (share_key,user_id,board,guesses,completed_at)
         VALUES ('saved',1,'{}','[{\"cell\":0,\"score\":40},{\"cell\":1,\"score\":null}]',CURRENT_TIMESTAMP);",
    )
    .execute(&pool)
    .await
    .unwrap();
    migrate(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT score FROM core_immaculategridinfiniteplay")
            .fetch_one(&pool)
            .await
            .unwrap(),
        35
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT MAX(version) FROM black_rod_schema_migrations")
            .fetch_one(&pool)
            .await
            .unwrap(),
        11
    );
    let qualification_totals = sqlx::query_as::<_, (String, i64, f64, f64)>(
        "SELECT q.season,CAST(q.qual_type AS BIGINT),CAST(p.points AS DOUBLE PRECISION),
                CAST(c.points AS DOUBLE PRECISION)
         FROM core_qual q JOIN core_qualpoints p ON p.debater_id=q.debater_id AND p.season=q.season
         JOIN core_debater d ON d.id=q.debater_id
         JOIN core_coty c ON c.school_id=d.school_id AND c.season=q.season ORDER BY q.season",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        qualification_totals,
        [
            ("2025".into(), 2, 10.0, 16.0),
            ("2026".into(), 2, 10.0, 10.0)
        ]
    );
    let trusted_round: (String, String, i64, String, i64) = sqlx::query_as(
        "SELECT import_origin,stage,CAST(elim_size AS BIGINT),
                json_extract(metadata,'$.record_origin'),
                CAST(json_extract(metadata,'$.preserved_by_round_import_migration') AS BIGINT)
         FROM core_round WHERE id=1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        trusted_round,
        (
            "manual".into(),
            "outround".into(),
            8,
            "trusted_pre_import_manual_round".into(),
            1
        )
    );
    type BallotStats = (String, Option<f64>, Option<f64>, Option<String>);
    let stored_ballots = sqlx::query_as::<_, BallotStats>(
        "SELECT stage,CAST(speaks AS DOUBLE PRECISION),CAST(ranks AS DOUBLE PRECISION),debater_role
         FROM core_roundstats ORDER BY round_id,score_index",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        stored_ballots,
        [
            ("outround".into(), None, None, None),
            ("prelim".into(), Some(27.5), Some(1.0), Some("PM".into())),
            ("prelim".into(), Some(28.5), Some(2.0), Some("MO".into())),
        ]
    );
}

#[tokio::test]
async fn rejects_an_unrelated_database_without_creating_application_tables() {
    let pool = sqlite().await;
    sqlx::query("CREATE TABLE unrelated (value TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    assert!(migrate(&pool).await.is_err());
    assert!(
        sqlx::query("SELECT id FROM core_user")
            .fetch_optional(&pool)
            .await
            .is_err()
    );
}
