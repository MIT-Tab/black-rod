use super::parse;

#[test]
fn reproduces_taggit_commas_quotes_and_unclosed_input() {
    assert_eq!(parse(["economic policy"]), ["economic", "policy"]);
    assert_eq!(
        parse(["economic policy", "politics"]),
        ["economic policy", "politics"]
    );
    assert_eq!(
        parse(["\"economic, policy\" common common"]),
        ["common", "economic, policy"]
    );
    assert_eq!(parse(["\"economic, policy"]), ["economic", "policy"]);
}
