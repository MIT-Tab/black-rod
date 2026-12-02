use std::io::Write;

use axum::{body::Body, http::Request};
use flate2::read::GzDecoder;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn legacy_and_archived_cards_use_separate_mittab_judges_and_honor_withholding() {
    let mut fixture = tempfile::NamedTempFile::new().unwrap();
    std::io::copy(
        &mut GzDecoder::new(
            &include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/standings.sqlite3.gz"
            ))[..],
        ),
        &mut fixture,
    )
    .unwrap();
    fixture.flush().unwrap();
    sqlx::any::install_default_drivers();
    let pool = crate::migrations::connect_for_migration(&format!(
        "sqlite://{}?mode=rw",
        fixture.path().display(),
    ))
    .await
    .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    let tournament = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(tournament_id AS BIGINT) FROM core_teamresult ORDER BY id LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let state = AppState::new(pool.clone(), 2026);
    let router = crate::app(state.clone());
    let card_path = format!("/core/tournaments/{tournament}/tab-cards/");
    let card_page = || {
        router.clone().oneshot(
            Request::get(&card_path)
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
    };

    let mut document = json!({
        "schema_version":1, "source":"mit_tab_black_rod_bundle", "schools":[],
        "debaters":[{"id":1,"apda_id":1,"name":"Speaker A"}, {"id":2,"apda_id":2,"name":"Speaker B"}],
        "rounds":[{
            "import_key":"fixture-1","round_number":1,"stage":"prelim","victor":1,
            "gov":{"debater_ids":[1],"source_names":["Speaker A"]},
            "opp":{"debater_ids":[2],"source_names":["Speaker B"]},
            "judges":[{"id":36,"original_name":"Imported Judge","is_chair":true}]
        }]
    });
    let original = card_page().await.unwrap();
    assert_eq!(original.status(), axum::http::StatusCode::NOT_FOUND);
    apply(&state, tournament, &document, "legacy.json", "legacy")
        .await
        .unwrap();
    let legacy = card_page().await.unwrap();
    assert_eq!(legacy.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(legacy.into_body(), 2_000_000)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&body).contains("Some details may be missing."));
    let (key, alias) = sqlx::query_as::<_, (String, Option<i64>)>(
        "SELECT j.source_key, CAST(a.debater_alias_id AS BIGINT)
             FROM core_judge j JOIN core_importedroundjudge a ON a.judge_id=j.id
             WHERE j.source_tournament_id=$1",
    )
    .bind(tournament)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(key, "id:36");
    assert_eq!(alias, None);

    document["tab_cards"] = json!([{
        "speakers":[{"name":"Archived speaker","status":"N"},{"name":"Archived partner","status":"V"}],
        "rounds":[{"side":"G","result":"W","opponents":["An opponent"],"judges":"Imported Judge","scores":[[27,1],[26,2],[53,3]]}],
        "totals":[[27,1],[26,2],[53,3]]
    }]);
    apply(&state, tournament, &document, "archive.json", "archive")
        .await
        .unwrap();
    let archive = card_page().await.unwrap();
    assert_eq!(archive.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(archive.into_body(), 2_000_000)
        .await
        .unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("Archived speaker"));
    assert!(body.contains("An opponent"));
    assert!(!body.contains("Some details may be missing."));

    document["tab_cards"] = Value::Null;
    apply(&state, tournament, &document, "withheld.json", "withheld")
        .await
        .unwrap();
    assert_eq!(
        card_page().await.unwrap().status(),
        axum::http::StatusCode::NOT_FOUND
    );
    assert!(
        apply(&state, tournament, &document, "duplicate.json", "withheld")
            .await
            .is_err()
    );
}
