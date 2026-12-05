use serde::de::DeserializeOwned;
use sqlx::{AnyConnection, AssertSqlSafe};

use crate::ApiError;

pub(crate) fn is_postgres(conn: &AnyConnection) -> bool {
    conn.backend_name() == "PostgreSQL"
}

/// Fetches a JSON-packed array of rows in a single round-trip/channel transfer.
pub(crate) async fn json_rows<T: DeserializeOwned>(
    conn: &mut AnyConnection,
    sqlite_sql: &str,
    postgres_sql: &str,
) -> Result<Vec<T>, ApiError> {
    let sql = if is_postgres(conn) {
        postgres_sql
    } else {
        sqlite_sql
    };
    let raw: String = sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(conn)
        .await?;
    Ok(serde_json::from_str(&raw)?)
}

/// Fetches a JSON-packed array of rows with one string parameter ($1).
pub(crate) async fn json_rows_1<T: DeserializeOwned>(
    conn: &mut AnyConnection,
    sqlite_sql: &str,
    postgres_sql: &str,
    first: &str,
) -> Result<Vec<T>, ApiError> {
    let sql = if is_postgres(conn) {
        postgres_sql
    } else {
        sqlite_sql
    };
    let raw: String = sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(first)
        .fetch_one(conn)
        .await?;
    Ok(serde_json::from_str(&raw)?)
}

/// Fetches a JSON-packed array of rows with two string parameters ($1, $2).
pub(crate) async fn json_rows_2<T: DeserializeOwned>(
    conn: &mut AnyConnection,
    sqlite_sql: &str,
    postgres_sql: &str,
    first: &str,
    second: &str,
) -> Result<Vec<T>, ApiError> {
    let sql = if is_postgres(conn) {
        postgres_sql
    } else {
        sqlite_sql
    };
    let raw: String = sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(first)
        .bind(second)
        .fetch_one(conn)
        .await?;
    Ok(serde_json::from_str(&raw)?)
}

/// Fetches packed `a,b;a,b;...` integer pairs in a single row transfer.
pub(crate) async fn int_pairs(
    conn: &mut AnyConnection,
    sqlite_sql: &str,
    postgres_sql: &str,
    mut on_pair: impl FnMut(i64, i64),
) -> Result<(), ApiError> {
    let sql = if is_postgres(conn) {
        postgres_sql
    } else {
        sqlite_sql
    };
    let raw: String = sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(conn)
        .await?;
    parse_int_pairs(&raw, &mut on_pair)
}

pub(crate) async fn int_pairs_2(
    conn: &mut AnyConnection,
    sqlite_sql: &str,
    postgres_sql: &str,
    first: &str,
    second: &str,
    mut on_pair: impl FnMut(i64, i64),
) -> Result<(), ApiError> {
    let sql = if is_postgres(conn) {
        postgres_sql
    } else {
        sqlite_sql
    };
    let raw: String = sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(first)
        .bind(second)
        .fetch_one(conn)
        .await?;
    parse_int_pairs(&raw, &mut on_pair)
}

pub(crate) fn parse_int_pairs(
    raw: &str,
    mut on_pair: impl FnMut(i64, i64),
) -> Result<(), ApiError> {
    if raw.is_empty() {
        return Ok(());
    }
    for entry in raw.split(';') {
        let Some((a, b)) = entry.split_once(',') else {
            return Err(ApiError::Serialization);
        };
        let a: i64 = a.parse().map_err(|_| ApiError::Serialization)?;
        let b: i64 = b.parse().map_err(|_| ApiError::Serialization)?;
        on_pair(a, b);
    }
    Ok(())
}

pub(crate) async fn int_triples(
    conn: &mut AnyConnection,
    sqlite_sql: &str,
    postgres_sql: &str,
    mut on_triple: impl FnMut(i64, i64, i64),
) -> Result<(), ApiError> {
    let sql = if is_postgres(conn) {
        postgres_sql
    } else {
        sqlite_sql
    };
    let raw: String = sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(conn)
        .await?;
    if raw.is_empty() {
        return Ok(());
    }
    for entry in raw.split(';') {
        let mut parts = entry.split(',');
        let a: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        let b: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        let c: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        on_triple(a, b, c);
    }
    Ok(())
}

pub(crate) async fn int_five(
    conn: &mut AnyConnection,
    sqlite_sql: &str,
    postgres_sql: &str,
    mut on_row: impl FnMut(i64, i64, i64, i64, i64),
) -> Result<(), ApiError> {
    let sql = if is_postgres(conn) {
        postgres_sql
    } else {
        sqlite_sql
    };
    let raw: String = sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(conn)
        .await?;
    if raw.is_empty() {
        return Ok(());
    }
    for entry in raw.split(';') {
        let mut parts = entry.split(',');
        let a: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        let b: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        let c: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        let d: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        let e: i64 = parts
            .next()
            .ok_or(ApiError::Serialization)?
            .parse()
            .map_err(|_| ApiError::Serialization)?;
        on_row(a, b, c, d, e);
    }
    Ok(())
}
