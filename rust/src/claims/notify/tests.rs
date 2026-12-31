use super::*;

#[test]
fn review_notice_names_the_claim_and_links_the_queue() {
    let claim = Submission {
        claimant: "Riley Example".to_owned(),
        username: "riley".to_owned(),
        debater: "Riley Debater".to_owned(),
        school: "Fixture College".to_owned(),
    };
    let body = submitted_body("APDA", "https://standings.example", &claim);
    assert!(body.contains("Riley Example (riley) has asked to claim"));
    assert!(body.contains("Riley Debater (Fixture College)"));
    assert!(body.contains("https://standings.example/core/claim-debater/review/"));
    let unnamed = Submission {
        claimant: "riley".to_owned(),
        ..claim
    };
    assert!(
        submitted_body("APDA", "https://standings.example", &unnamed)
            .contains("\n\nriley has asked to claim")
    );
}

#[test]
fn decision_notice_reports_the_outcome_and_any_reason() {
    let mut decision = Decision {
        email: "claimant@example.invalid".to_owned(),
        debater: "Riley Debater".to_owned(),
        approved: true,
        reason: String::new(),
    };
    let approved = decided_body("APDA", "https://standings.example", &decision);
    assert!(approved.contains("Riley Debater was approved"));
    assert!(approved.contains("https://standings.example/core/my-profile/"));
    decision.approved = false;
    let denied = decided_body("APDA", "https://standings.example", &decision);
    assert!(denied.contains("Riley Debater was not approved."));
    assert!(!denied.contains("Reason given"));
    decision.reason = " Wrong school ".to_owned();
    assert!(
        decided_body("APDA", "https://standings.example", &decision)
            .contains("Reason given: Wrong school\n")
    );
}
