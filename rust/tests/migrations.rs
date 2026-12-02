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
        "DROP INDEX core_tournament_forum_publication_id;
         ALTER TABLE core_tournament DROP COLUMN forum_publication_id;
         ALTER TABLE core_tournament DROP COLUMN forum_tab_cards_synced;
         DROP INDEX core_importedroundjudge_judge;
         ALTER TABLE core_importedroundjudge DROP COLUMN judge_id;
         ALTER TABLE core_tournamentimport DROP COLUMN tab_cards;
         DROP TABLE core_judge;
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
    migrate(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT MAX(version) FROM black_rod_schema_migrations")
            .fetch_one(&pool)
            .await
            .unwrap(),
        3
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
