use super::*;

#[test]
fn an_empty_round_distribution_has_no_mean_correspondence_or_chart() {
    let samples = Samples::default();
    assert!(samples.finish("2026", 0).is_none());
    let summary = summary("All records", &[]);
    assert_eq!(summary["sample_size"], 0);
    assert!(summary.get("mean").unwrap().is_null());
    let correspondence = correspondence(&[]);
    assert!(correspondence.is_empty());
    assert!(chart(&correspondence).is_null());
}

#[test]
fn a_single_round_score_defines_the_quartile_mean_and_full_percentile() {
    let score = Decimal::from(30);
    let samples = Samples {
        scores: vec![score],
        by_record: BTreeMap::from([(None, vec![score])]),
        ..Samples::default()
    };
    let report = samples.finish("2026", 0).unwrap();
    let distribution = &report["round_speaks"];
    assert_eq!(distribution["sample_size"], 1);
    for metric in ["p25", "mean"] {
        let value = serde_json::from_value::<Decimal>(distribution["overall"][metric].clone());
        assert_eq!(value.unwrap(), score, "{metric}");
    }
    let hundred = Decimal::from(100);
    assert_eq!(
        distribution["correspondence"],
        json!([{
            "score":score,"sample_size":1,"cumulative_count":1,"percentile":hundred,
        }])
    );
    let chart_points = distribution["chart"]["points"].as_array().unwrap();
    assert_eq!(chart_points.len(), 1);
    assert_eq!(chart_points[0]["percentile"], json!(hundred));
}

#[test]
fn tournament_quartiles_handle_empty_samples_and_interpolate_two_scores() {
    let empty = summary("Empty tournament", &[]);
    assert_eq!(empty["sample_size"], 0);
    for quantile in ["p25", "p50", "p75"] {
        assert!(empty.get(quantile).unwrap().is_null(), "{quantile}");
    }
    let pair = summary("Two scores", &[Decimal::from(10), Decimal::from(20)]);
    assert_eq!(pair["sample_size"], 2);
    let lower_quartile = serde_json::from_value::<Decimal>(pair["p25"].clone()).unwrap();
    assert_eq!(lower_quartile, Decimal::new(125, 1));
}
