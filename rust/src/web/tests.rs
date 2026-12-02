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
