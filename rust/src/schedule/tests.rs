use super::*;

#[tokio::test]
async fn schedule_page_preserves_day_qualification_and_legacy_month_order() {
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect("sqlite::memory:").await.unwrap();
    let rows = sqlx::query(
        "SELECT CAST(id AS BIGINT) AS id, name, date, CAST(qual_type AS BIGINT) AS qual_type
             FROM (
                 SELECT 1 AS id, 'First July' AS name, '2025-07-12' AS date, 0 AS qual_type
                 UNION ALL SELECT 2, 'Earlier November', '2025-11-15', 0
                 UNION ALL SELECT 3, 'Special', '2025-11-15', 2
                 UNION ALL SELECT 4, 'Second November', '2025-11-15', 0
                 UNION ALL SELECT 5, 'Second July', '2026-07-25', 0
             ) ORDER BY date, id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    let months = page_months(&rows).unwrap();
    assert_eq!(months.len(), 2);
    assert_eq!(months[0]["display"], "July");
    assert_eq!(
        months[0]["weeks"][0]["tournaments"][0]["name"],
        "First July"
    );
    assert_eq!(
        months[0]["weeks"][1]["tournaments"][0]["name"],
        "Second July"
    );
    assert_eq!(
        months[1]["weeks"][0]["tournaments"],
        json!([
            {"name": "Earlier November", "url": "/core/tournaments/2"},
            {"name": "Second November", "url": "/core/tournaments/4"},
            {"name": "Special", "url": "/core/tournaments/3"}
        ])
    );
}
