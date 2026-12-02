mod browser;
mod fixtures;
pub use browser::{Browser, cookie};
pub use fixtures::{profile, school, tournament};

use std::{fs::File, io::BufReader, path::PathBuf};

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Request, StatusCode, header},
};
use black_rod::{AppState, Live, PrivateTokens, app, migrations};
use flate2::read::GzDecoder;
use http_body_util::BodyExt;
use sqlx::{AnyPool, any::install_default_drivers};
use tower::ServiceExt;

pub const SECRET: &str = "disposable-local-parity-key";
const PASSWORD_HASH: &str =
    "pbkdf2_sha256$260000$local-fixture$32rSUmNHKRcomGnp0mHL7NRZV+mVKwdvZycy7GN4G44=";

pub fn data(name: &str) -> GzDecoder<BufReader<File>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    GzDecoder::new(BufReader::new(File::open(path).unwrap()))
}

pub async fn sqlite_fixture() -> (tempfile::TempDir, AnyPool) {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("standings.sqlite3");
    std::io::copy(
        &mut data("standings.sqlite3.gz"),
        &mut File::create(&database).unwrap(),
    )
    .unwrap();
    install_default_drivers();
    let database = format!("sqlite://{}?mode=rw", database.display());
    let pool = migrations::connect_for_migration(&database).await.unwrap();
    migrations::migrate(&pool).await.unwrap();
    (directory, pool)
}

pub async fn empty_sqlite() -> (tempfile::TempDir, AnyPool) {
    let directory = tempfile::tempdir().unwrap();
    install_default_drivers();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("test.sqlite").display()
    );
    let pool = migrations::connect_for_migration(&url).await.unwrap();
    migrations::migrate(&pool).await.unwrap();
    (directory, pool)
}

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned()
}

pub fn state(pool: AnyPool) -> AppState {
    AppState::new(pool, 2026)
        .with_release_root(&root())
        .with_session_secret(SECRET.to_owned())
        .with_private_tokens(PrivateTokens::new(
            "fixture-forum",
            "fixture-one, fixture-two",
        ))
        .with_live(Live::new(None, Vec::new()).unwrap())
}

pub fn router(pool: AnyPool) -> Router {
    app(state(pool))
}

pub async fn send(
    router: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1");
    for &(name, value) in headers {
        request = request.header(name, value);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (
        parts.status,
        parts.headers,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

pub async fn create_staff(pool: &AnyPool) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_user (username, password, email, first_name, last_name, date_joined,
            is_active, is_staff, is_superuser, can_view_private_videos)
         VALUES ('tab', $1, 'tab@example.invalid', 'Fixture', 'Staff',
            '2026-01-01 00:00:00', TRUE, TRUE, TRUE, FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(PASSWORD_HASH)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub async fn create_user(pool: &AnyPool, username: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos)
         VALUES ($1,$2,$3,'','',CURRENT_TIMESTAMP,TRUE,FALSE,FALSE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(username)
    .bind(PASSWORD_HASH)
    .bind(format!("{username}@example.invalid"))
    .fetch_one(pool)
    .await
    .unwrap()
}
