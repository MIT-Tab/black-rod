use sqlx::{AnyPool, any::AnyPoolOptions};

const SQLITE_BASELINE: &str = include_str!("../migrations/sqlite/0001_baseline.sql");
const POSTGRES_BASELINE: &str = include_str!("../migrations/postgres/0001_baseline.sql");
const LEGACY_BASELINE: &str = "0080_immaculate_grid_infinite_play";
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
    if applied != 0 {
        let versions = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM black_rod_schema_migrations ORDER BY version",
        )
        .fetch_all(&mut *transaction)
        .await?;
        if versions != [1] {
            return Err(sqlx::Error::Protocol(format!(
                "Unsupported Black Rod schema versions: {versions:?}"
            )));
        }
        return transaction.commit().await;
    }

    let legacy = sqlx::query_scalar::<_, i64>(table)
        .bind("django_migrations")
        .fetch_one(&mut *transaction)
        .await?;
    if legacy != 0 {
        let current = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM django_migrations WHERE app = 'core' AND name = $1",
        )
        .bind(LEGACY_BASELINE)
        .fetch_one(&mut *transaction)
        .await?;
        let grid = sqlx::query_scalar::<_, i64>(table)
            .bind("core_immaculategridinfiniteplay")
            .fetch_one(&mut *transaction)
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
            .fetch_one(&mut *transaction)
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
        .execute(&mut *transaction)
        .await?;
    }
    sqlx::query(LEDGER).execute(&mut *transaction).await?;
    sqlx::query("INSERT INTO black_rod_schema_migrations (version) VALUES (1)")
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await
}

pub async fn connect_for_migration(database: &str) -> Result<AnyPool, sqlx::Error> {
    AnyPoolOptions::new()
        .max_connections(1)
        .connect(database)
        .await
}
