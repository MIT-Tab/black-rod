use super::*;

#[test]
fn parses_flexible_dates_quoted_tags_and_google_sheet_labels() {
    let schools = ",,,,,9/8,1/6\n,# of Tournaments,,,,,\nSchool Name,Region,Desired,Priority,Tags,,,,\n\"University, College\",North,1,2,\"Novice, Open\",Rank 1,Rank 3\n";
    let dates = "Date,Count,Tags\n9/8,1-2,\"Unopposed,Novice\"\n1/6,0,\n";
    let summary = summarize(schools, dates).unwrap();
    assert_eq!(
        summary.counts(),
        json!({"school_count":1,"date_count":2,"active_date_count":1,
            "flexible_date_count":1,"scenario_count":2,"tags":["Novice","Open"]})
    );
    assert_eq!(summary.preview_dates[0].tags, ["Novice"]);
    assert_eq!(summary.preview_schools[0].name, "University, College");
    assert_eq!(
        summarize(schools, &dates.replace("1/6", "1/7"))
            .err()
            .unwrap(),
        "Schools CSV includes dates that are missing from the dates CSV: 1/6"
    );
}

#[test]
fn schools_without_date_preferences_accept_a_blank_date_header() {
    for newline in ["\n", "\r\n"] {
        let data = format!(
            "{newline}School Name,Region,Desired,Priority,Tags{newline}Alpha,East,1,2,Open{newline}"
        );
        let overview = summarize(&data, "Date,Tournaments,Tags\n9/8,1,Open\n").unwrap();
        assert_eq!(overview.school_count, 1);
        assert_eq!(overview.preview_schools[0].name, "Alpha");
    }
}
