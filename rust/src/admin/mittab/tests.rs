use super::*;

#[test]
fn extracts_anchors_in_order_and_resolves_relative_links_to_the_displayed_host() {
    let data = r#"<a href="/outside">outside.nu-tab.com</a>
            <div id="content">
                <a href="/invalid">invalid.test</a>
                <a href="/alpha"> alpha<em>.nu-tab.com</em> </a>
                <a href="https://beta.example.test/mittab">beta.nu-tab.com</a>
                <a>no-href.nu-tab.com</a>
            </div>"#;
    assert_eq!(
        tournaments(data),
        Some(vec![
            Tournament {
                name: "alpha".into(),
                url: "http://alpha.nu-tab.com".into()
            },
            Tournament {
                name: "beta".into(),
                url: "https://beta.example.test/mittab".into()
            },
        ])
    );
    assert_eq!(tournaments("<div id='content'></div>"), Some(Vec::new()));
    assert_eq!(tournaments("<p>Missing content</p>"), None);
}
