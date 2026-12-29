mod co_hosts;
mod tab_cards;

use sqlx::{AnyPool, any::AnyPoolOptions};

const SQLITE_BASELINE: &str = include_str!("../migrations/sqlite/0001_baseline.sql");
const POSTGRES_BASELINE: &str = include_str!("../migrations/postgres/0001_baseline.sql");
const LEGACY_BASELINE: &str = "0080_immaculate_grid_infinite_play";
const MIGRATIONS: &[(&str, &str)] = &[
    (
        include_str!("../migrations/sqlite/0002_tab_cards.sql"),
        include_str!("../migrations/postgres/0002_tab_cards.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0003_forum_publication.sql"),
        include_str!("../migrations/postgres/0003_forum_publication.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0004_grid_score_explanations.sql"),
        include_str!("../migrations/postgres/0004_grid_score_explanations.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0005_immaculate_grid_duels.sql"),
        include_str!("../migrations/postgres/0005_immaculate_grid_duels.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0006_recovered_records.sql"),
        include_str!("../migrations/postgres/0006_recovered_records.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0007_co_hosts.sql"),
        include_str!("../migrations/postgres/0007_co_hosts.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0008_link_race.sql"),
        include_str!("../migrations/postgres/0008_link_race.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0009_link_race_scores.sql"),
        include_str!("../migrations/postgres/0009_link_race_scores.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0010_grid_scores.sql"),
        include_str!("../migrations/postgres/0010_grid_scores.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0011_grid_archive.sql"),
        include_str!("../migrations/postgres/0011_grid_archive.sql"),
    ),
    (
        include_str!("../migrations/sqlite/0012_grid_daily_scores.sql"),
        include_str!("../migrations/postgres/0012_grid_daily_scores.sql"),
    ),
];

const LEDGER: &str = "CREATE TABLE black_rod_schema_migrations (version BIGINT PRIMARY KEY)";

pub async fn migrate(pool: &AnyPool) -> Result<(), sqlx::Error> {
    let sqlite = pool.acquire().await?.backend_name() == "SQLite";
    let mut transaction = if sqlite {
        pool.begin_with("BEGIN IMMEDIATE").await?
    } else {
        let mut transaction = pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(1807750150)")
            .execute(&mut *transaction)
            .await?;
        transaction
    };
    let table = if sqlite {
        "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = $1"
    } else {
        "SELECT COUNT(*) FROM information_schema.tables
          WHERE table_schema = 'public' AND table_type = 'BASE TABLE' AND table_name = $1"
    };
    let applied = sqlx::query_scalar::<_, i64>(table)
        .bind("black_rod_schema_migrations")
        .fetch_one(&mut *transaction)
        .await?;
    let previous = if applied != 0 {
        let versions = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM black_rod_schema_migrations ORDER BY version",
        )
        .fetch_all(&mut *transaction)
        .await?;
        if versions.is_empty()
            || versions.len() > MIGRATIONS.len() + 1
            || versions.iter().copied().ne(1..=versions.len() as i64)
        {
            return Err(sqlx::Error::Protocol(format!(
                "Unsupported Black Rod schema versions: {versions:?}"
            )));
        }
        versions.len() - 1
    } else {
        initialize(&mut transaction, table, sqlite).await?;
        0
    };
    for (index, (lite, postgres)) in MIGRATIONS.iter().enumerate().skip(previous) {
        sqlx::raw_sql(if sqlite { *lite } else { *postgres })
            .execute(&mut *transaction)
            .await?;
        let version = index as i64 + 2;
        match version {
            2 => tab_cards::backfill(&mut transaction).await?,
            7 => co_hosts::backfill(&mut transaction).await?,
            // Populate the version 11 columns once using the latest rules, including
            // on upgrades where the previous host limit already archived games.
            12 => crate::immaculate::archive::backfill(&mut transaction).await?,
            _ => {}
        }
        sqlx::query("INSERT INTO black_rod_schema_migrations (version) VALUES ($1)")
            .bind(version)
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await
}

async fn initialize(
    conn: &mut sqlx::AnyConnection,
    table: &'static str,
    sqlite: bool,
) -> Result<(), sqlx::Error> {
    let legacy = sqlx::query_scalar::<_, i64>(table)
        .bind("django_migrations")
        .fetch_one(&mut *conn)
        .await?;
    if legacy != 0 {
        let current = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM django_migrations WHERE app = 'core' AND name = $1",
        )
        .bind(LEGACY_BASELINE)
        .fetch_one(&mut *conn)
        .await?;
        let grid = sqlx::query_scalar::<_, i64>(table)
            .bind("core_immaculategridinfiniteplay")
            .fetch_one(&mut *conn)
            .await?;
        if current == 0 || grid == 0 {
            return Err(sqlx::Error::Protocol(format!(
                "The existing Black Rod database must be upgraded through {LEGACY_BASELINE} before this release."
            )));
        }
    } else {
        let occupied = if sqlite {
            "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'"
        } else {
            "SELECT COUNT(*) FROM information_schema.tables
              WHERE table_schema = 'public' AND table_type = 'BASE TABLE'"
        };
        if sqlx::query_scalar::<_, i64>(occupied)
            .fetch_one(&mut *conn)
            .await?
            != 0
        {
            return Err(sqlx::Error::Protocol(
                "Black Rod migrations require an empty database or a recorded legacy schema."
                    .into(),
            ));
        }
        sqlx::raw_sql(if sqlite {
            SQLITE_BASELINE
        } else {
            POSTGRES_BASELINE
        })
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query(LEDGER).execute(&mut *conn).await?;
    sqlx::query("INSERT INTO black_rod_schema_migrations (version) VALUES (1)")
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn connect_for_migration(database: &str) -> Result<AnyPool, sqlx::Error> {
    AnyPoolOptions::new()
        .max_connections(1)
        .connect(database)
        .await
}
