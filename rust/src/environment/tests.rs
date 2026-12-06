use super::*;

#[test]
fn preserves_django_values_through_environment_installation() {
    let source = concat!(
        "ENV_SOURCE=file\n",
        "EMPTY=\n",
        "BARE\n",
        "SECRET_KEY=synthetic$ENV_SOURCE\\key stays intact # comment\n",
        "DATABASE_PASSWORD=\"quoted\\tvalue\\\\path\\$ENV_SOURCE\"\n",
        "SENTRY_DSN='${ENV_SOURCE}/${MISSING:-fallback}/${EMPTY:-fallback}/${BARE:-fallback}'\n",
        "LITERAL='line one\nline two'\n",
        "DUPLICATE=first\nDUPLICATE=last\n",
    );
    let process = BTreeMap::from([("ENV_SOURCE".to_owned(), "process".to_owned())]);
    let values = resolved_values(source, &process);
    let assignments = render_assignments(values, |key| process.contains_key(key)).unwrap();
    let installed = dotenvy::from_read_iter(assignments.as_bytes())
        .collect::<Result<BTreeMap<_, _>, _>>()
        .unwrap();
    assert_eq!(
        installed.get("SECRET_KEY").unwrap(),
        r"synthetic$ENV_SOURCE\key stays intact"
    );
    assert_eq!(
        installed.get("DATABASE_PASSWORD").unwrap(),
        "quoted\tvalue\\path\\$ENV_SOURCE"
    );
    assert_eq!(installed.get("SENTRY_DSN").unwrap(), "process/fallback//");
    assert_eq!(installed.get("LITERAL").unwrap(), "line one\nline two");
    assert_eq!(installed.get("DUPLICATE").unwrap(), "last");
    assert!(!installed.contains_key("ENV_SOURCE"));
    assert!(!installed.contains_key("BARE"));
}
