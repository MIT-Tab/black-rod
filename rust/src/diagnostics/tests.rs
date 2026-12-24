use super::*;

#[tokio::test]
async fn server_reports_distinguish_causes_without_database_values() {
    let (_, failure) = with_cause(async {
        remember_database(&sqlx::Error::ColumnNotFound(
            "private fixture value".to_owned(),
        ));
    })
    .await;
    let (_, timeout) = with_cause(async {
        remember_database(&sqlx::Error::PoolTimedOut);
    })
    .await;
    let route = "/core/debaters/{id}";
    let failure = event(
        route,
        &Method::GET,
        StatusCode::INTERNAL_SERVER_ERROR,
        failure,
    );
    let timeout = event(
        route,
        &Method::GET,
        StatusCode::INTERNAL_SERVER_ERROR,
        timeout,
    );

    assert_eq!(failure.transaction.as_deref(), Some(route));
    assert_eq!(failure.tags["http.status_code"], "500");
    assert_eq!(failure.exception.values[0].ty, "DatabaseColumnError");
    assert_eq!(timeout.exception.values[0].ty, "DatabasePoolTimeout");
    assert!(
        !serde_json::to_string(&failure)
            .unwrap()
            .contains("private fixture value")
    );
}

#[tokio::test]
async fn detached_work_reports_its_cause_to_the_request() {
    let (result, cause) = with_cause(detached(async {
        remember_database(&sqlx::Error::PoolTimedOut);
        7
    }))
    .await;
    assert_eq!(result.unwrap(), 7);
    assert_eq!(cause.unwrap().ty, "DatabasePoolTimeout");
}
