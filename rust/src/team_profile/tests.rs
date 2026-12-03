use super::*;

#[test]
fn result_labels_keep_byes_forfeits_and_double_results_consistent() {
    assert_eq!(round_result(true, false, 1), "W");
    assert_eq!(round_result(false, true, 2), "W");
    assert_eq!(round_result(false, false, 2), "L");
    assert_eq!(round_result(true, false, 3), "WF");
    assert_eq!(round_result(false, true, 4), "WF");
    assert_eq!(round_result(false, false, 4), "LF");
    assert_eq!(round_result(false, false, 5), "AL");
    assert_eq!(round_result(true, true, 6), "AW");
    assert_eq!(round_result(false, false, 7), "LF");
}
