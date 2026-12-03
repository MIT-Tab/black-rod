use super::*;

#[tokio::test]
async fn successful_non_json_response_returns_an_html_proxy_error() {
    let endpoint = "/api/schools/";
    let response =
        proxy_response(endpoint, Html("Non-JSON fixture response").into_response()).await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert!(
        response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let page = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(page.contains("Unable to fetch endpoint"));
    assert!(page.contains("it was not JSON"));
    assert!(!page.contains("Non-JSON fixture response"));
}
