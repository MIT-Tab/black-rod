use super::sanitize_name;

#[test]
fn strips_reassembled_tags_and_keeps_plain_names() {
    assert_eq!(sanitize_name("<<i>b>Alex</b>", "Removed"), "Alex");
    assert_eq!(sanitize_name("<b title='a>b'>Alex</b>", ""), "Alex");
    assert_eq!(sanitize_name(" <!-- comment --> ", "Removed"), "Removed");
    assert_eq!(sanitize_name("  Éva & Jay <3  ", ""), "Éva & Jay <3");
    assert_eq!(sanitize_name("<b>Jay &amp; Éva</b>", ""), "Jay &amp; Éva");
}

#[test]
fn blank_names_use_the_supplied_model_fallback() {
    assert_eq!(sanitize_name("", "Removed"), "Removed");
    assert_eq!(sanitize_name("\t  ", "Removed"), "Removed");
    assert_eq!(sanitize_name("", ""), "");
    assert_eq!(sanitize_name("  Doe  ", ""), "Doe");
}
