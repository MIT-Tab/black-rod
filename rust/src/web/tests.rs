use super::*;

#[test]
fn shared_templates_compile() {
    for (name, template) in VIEWS {
        let adapted = adapt_template(name, template);
        let environment = Environment::new();
        environment
            .template_from_str(&adapted)
            .unwrap_or_else(|error| {
                let line = error.line().and_then(|line| adapted.lines().nth(line - 1));
                panic!("{name}: {error}: {line:?}")
            });
    }
    assert!(TEMPLATES.is_ok());
}

#[test]
fn template_number_and_range_render_the_archived_values() {
    let environment = TEMPLATES.as_ref().unwrap();
    for (input, formatted) in [
        ("'10.00'", "10"),
        ("'10.50'", "10.5"),
        ("15", "15"),
        ("'0'", "0"),
        ("'100.123'", "100.123"),
        ("7.25", "7.25"),
    ] {
        let template = format!("{{{{ {input}|number }}}}");
        assert_eq!(
            environment.render_str(&template, context! {}).unwrap(),
            formatted
        );
    }
    for (start, end, expected) in [(1, 5, "1 2 3 4 "), (0, 3, "0 1 2 "), (10, 12, "10 11 ")] {
        let template = format!("{{% for n in range({start}, {end}) %}}{{{{ n }}}} {{% endfor %}}");
        assert_eq!(
            environment.render_str(&template, context! {}).unwrap(),
            expected
        );
    }
}
