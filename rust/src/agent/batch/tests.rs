use super::*;

#[test]
fn journal_undo_matches_legacy_zero_millisecond_timestamps() {
    let table = &TABLES["core.SyntheticResolutionLog"];
    let timestamp = "2026-11-27T15:25:41.000001Z";
    assert_eq!(
        catalog::datetime(timestamp, true),
        "2026-11-27T15:25:41.000Z"
    );
    assert_eq!(
        catalog::datetime(timestamp, false),
        "2026-11-27T15:25:41.000001Z"
    );

    let restored = json!({"created_at": "2026-11-27T15:25:41Z", "reason": "same"});
    let mut legacy = json!({"created_at": "2026-11-27T15:25:41.000Z", "reason": "same"});
    assert!(matches_journal_row(table, &restored, &legacy));
    assert!(matches_journal_row(table, &legacy, &restored));
    legacy["reason"] = json!("changed");
    assert!(!matches_journal_row(table, &restored, &legacy));
    legacy["reason"] = json!("same");
    legacy["created_at"] = json!("2026-11-27T15:25:41.001Z");
    assert!(!matches_journal_row(table, &restored, &legacy));
}
