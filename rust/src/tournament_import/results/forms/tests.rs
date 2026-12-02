use super::*;

#[test]
fn review_panel_caps_follow_the_matching_django_formsets() {
    let mut values = FormValues::new();
    for (tab, total) in [(SCHOOL, 1300), (DEBATER, 1501), (TABS[0], 1151)] {
        values.insert(format!("{}-TOTAL_FORMS", tab.key), total.to_string());
        values.insert(format!("{}-INITIAL_FORMS", tab.key), "0".to_owned());
    }
    let panels = submitted(&values, true);
    assert!(panels[0].valid());
    assert_eq!(panels[0].rows.len(), 1300);
    assert_eq!(panels[1].rows.len(), 1500);
    assert_eq!(panels[1].errors, ["Please submit at most 500 forms."]);
    assert_eq!(panels[2].rows.len(), 1150);
    assert_eq!(panels[2].errors, ["Please submit at most 150 forms."]);
}
