use super::*;

#[test]
fn admin_season_choices_follow_the_running_season() {
    for slug in [
        "coty",
        "noty",
        "qual",
        "qualpoints",
        "reaff",
        "soty",
        "totyreaff",
    ] {
        let model = schema().model("core", slug).unwrap();
        for form in [&model.form_add, &model.form_change] {
            let widget = &form.widgets["season"];
            let choices = widget.choices(2027);
            assert_eq!(choices[0].0, "2027");
            assert_eq!(choices[0].1, "2027-28");
            assert_eq!(choices[23].0, "2004");
            assert_eq!(choices[23].1, "2004-05");
            assert_eq!(choices[28].1, "1999-00");
            assert_eq!(choices.last().unwrap().1, "1980-81");
            assert_eq!(choices.len(), 48);
            assert_eq!(widget.choices(2025).first().unwrap().0, "2025");
        }
    }
    assert!(
        schema()
            .model("core", "tournament")
            .unwrap()
            .form_add
            .widgets["season"]
            .choices(2027)
            .is_empty()
    );
}
