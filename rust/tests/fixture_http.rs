#[path = "fixture_http/account_delivery.rs"]
mod account_delivery;
#[path = "fixture_http/account_management.rs"]
mod account_management;
#[path = "fixture_http/agent.rs"]
mod agent;
#[path = "fixture_http/browser.rs"]
mod browser;
#[path = "fixture_http/co_hosts.rs"]
mod co_hosts;
#[path = "fixture_http/duel.rs"]
mod duel;
#[path = "fixture_http/editorial.rs"]
mod editorial;
#[path = "fixture_http/grid.rs"]
mod grid;
#[path = "fixture_http/indexing.rs"]
mod indexing;
#[path = "fixture_http/link_race.rs"]
mod link_race;
#[path = "fixture_http/live.rs"]
mod live;
#[path = "fixture_http/maintenance.rs"]
mod maintenance;
#[path = "fixture_http/partnership.rs"]
mod partnership;
#[path = "fixture_http/people.rs"]
mod people;
#[path = "fixture_http/qualification.rs"]
mod qualification;
#[path = "fixture_http/recovered.rs"]
mod recovered;
#[path = "fixture_http/results_review.rs"]
mod results_review;
#[path = "fixture_http/school_roles.rs"]
mod school_roles;
#[path = "fixture_http/site_admin.rs"]
mod site_admin;
#[path = "fixture_http/speaker_positions.rs"]
mod speaker_positions;
#[path = "fixture_http/speaks_statistics.rs"]
mod speaks_statistics;
#[path = "fixture_http/statistics.rs"]
mod statistics;
mod support;
#[path = "fixture_http/synthetic.rs"]
mod synthetic;
#[path = "fixture_http/tournament_audit.rs"]
mod tournament_audit;
#[path = "fixture_http/videos.rs"]
mod videos;
#[path = "fixture_http/workflows.rs"]
mod workflows;

use std::{collections::BTreeMap, io::Read};

use axum::Router;
use flate2::read::GzDecoder;
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::{Map, Value};
use sqlx::any::install_default_drivers;

#[derive(Deserialize)]
struct Case {
    request: Request,
    status: u16,
    headers: BTreeMap<String, String>,
    body: Body,
}

#[derive(Deserialize)]
struct Request {
    path: String,
    method: String,
    accept: String,
    authorization: Option<String>,
    body: Option<String>,
    content_type: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Body {
    Json(Value),
    Proxy(Value),
    Text(String),
    Html(()),
}

fn normalize(value: &mut Value, path: &str) {
    match value {
        Value::Object(fields) => {
            for (field, value) in fields {
                normalize(value, &format!("{path}.{field}"));
            }
        }
        Value::Array(rows) => {
            for row in rows.iter_mut() {
                normalize(row, &format!("{path}[]"));
            }
            if path == "$.videos" || path.ends_with(".team.debaters") {
                rows.sort_by_key(|row| row["id"].as_i64());
            } else if path.ends_with(".tags") && rows.iter().all(Value::is_string) {
                rows.sort_by(|left, right| left.as_str().cmp(&right.as_str()));
            } else if path.ends_with(".coty_breakdown")
                || (path.contains(".standings.coty[]") && path.ends_with(".breakdown"))
            {
                rows.chunk_by_mut(|a, b| a["points"] == b["points"])
                    .for_each(|tie| tie.sort_by_key(|row| row["debater"]["id"].as_i64()));
            } else if let Some(board) = path.rsplit_once(".standings.").map(|(_, board)| board)
                && let Some(identity) = match board {
                    "soty" | "noty" | "online_quals" => Some("debater"),
                    "toty" => Some("team"),
                    _ => None,
                }
            {
                rows.chunk_by_mut(same_rank)
                    .for_each(|tie| tie.sort_by_key(|row| row[identity]["id"].as_i64()));
            }
        }
        Value::Number(number) => {
            let decimal = number.to_string();
            if let Ok(number) = decimal.parse::<rust_decimal::Decimal>() {
                *value = serde_json::from_str(&number.normalize().to_string()).unwrap();
            }
        }
        _ => {}
    }
}

fn same_rank(first: &Value, second: &Value) -> bool {
    first["points"] == second["points"]
        && first["place"] == second["place"]
        && first["place_display"] == second["place_display"]
}

fn normalize_option_rosters(body: &mut Value) {
    let Some(rows) = body["results"].as_array_mut() else {
        return;
    };
    for row in rows {
        for field in ["text", "selected_text"] {
            if let Some((label, roster)) = row[field].as_str().and_then(|text| {
                text.strip_suffix(')')
                    .and_then(|label| label.rsplit_once(" ("))
            }) {
                let mut names: Vec<_> = roster.split(", ").collect();
                names.sort_unstable();
                row[field] = Value::String(format!("{label} ({})", names.join(", ")));
            }
        }
    }
}

// When a row limit bisects an exact tie, Django leaves the selected tied
// member unspecified. Use the full recorded result to verify the chosen row.
fn select_limited_boundary(expected: &mut Value, actual: &Value, complete: &Value) {
    let Some(boards) = expected.get_mut("standings").and_then(Value::as_object_mut) else {
        return;
    };
    for (name, board) in boards {
        let identity = match name.as_str() {
            "soty" | "noty" | "online_quals" => "debater",
            "toty" => "team",
            _ => continue,
        };
        let (Some(rows), Some(selected), Some(full)) = (
            board.as_array_mut(),
            actual["standings"][name].as_array(),
            complete["standings"][name].as_array(),
        ) else {
            continue;
        };
        let Some(boundary) = rows.last() else {
            continue;
        };
        if rows.len() != selected.len()
            || !selected.last().is_some_and(|row| same_rank(boundary, row))
        {
            continue;
        }
        let start = rows
            .iter()
            .rposition(|row| !same_rank(boundary, row))
            .map_or(0, |index| index + 1);
        let tail = &selected[start..];
        let ids: std::collections::BTreeSet<_> = tail
            .iter()
            .filter_map(|row| row[identity]["id"].as_i64())
            .collect();
        if ids.len() != tail.len()
            || full.iter().filter(|row| same_rank(boundary, row)).count() <= tail.len()
        {
            continue;
        }
        let records: Vec<_> = full
            .iter()
            .filter(|row| {
                same_rank(boundary, row)
                    && row[identity]["id"]
                        .as_i64()
                        .is_some_and(|id| ids.contains(&id))
            })
            .cloned()
            .collect();
        if records.len() == tail.len() {
            rows[start..].clone_from_slice(&records);
        }
    }
}

fn json_difference(expected: &Value, actual: &Value, path: &str) -> Option<String> {
    match (expected, actual) {
        (Value::Object(a), Value::Object(b)) if a.keys().eq(b.keys()) => a
            .iter()
            .find_map(|(key, item)| json_difference(item, &b[key], &format!("{path}.{key}"))),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(i, (a, b))| json_difference(a, b, &format!("{path}[{i}]"))),
        _ if expected == actual => None,
        _ => {
            let snippet = |value: &Value| value.to_string().chars().take(100).collect::<String>();
            Some(format!(
                "{path}: expected {}, got {}",
                snippet(expected),
                snippet(actual)
            ))
        }
    }
}

fn proxy(body: &str) -> Value {
    let document = Html::parse_document(body);
    let mut fields = Map::new();
    for name in ["title", "h1", "p", "pre"] {
        let selector = Selector::parse(name).unwrap();
        let mut elements = document.select(&selector).peekable();
        if elements.peek().is_none() {
            continue;
        }
        let content: String = elements.flat_map(|element| element.text()).collect();
        let value = if name == "pre" {
            serde_json::from_str(&content).unwrap_or(Value::String(content))
        } else {
            Value::String(content)
        };
        fields.insert(name.to_owned(), value);
    }
    Value::Object(fields)
}

async fn compare(router: &Router, file: &str) {
    let cases: Vec<Case> = serde_json::from_reader(support::data(file)).unwrap();
    assert!(cases.len() >= 250);
    let full: BTreeMap<_, _> = cases
        .iter()
        .filter_map(|case| {
            let (path, query) = case.request.path.split_once('?')?;
            if !matches!(path, "/api/standings/" | "/api/standings/replay/") {
                return None;
            }
            let season = query.strip_prefix("season=")?.parse::<i32>().ok()?;
            let Body::Json(data) = &case.body else {
                return None;
            };
            let mut data = data.clone();
            normalize(&mut data, "$");
            Some(((path.to_owned(), season), data))
        })
        .collect();
    let mut differences = Vec::new();
    for case in cases {
        let req = &case.request;
        let mut headers = vec![("accept", req.accept.as_str())];
        if let Some(token) = &req.authorization {
            headers.push(("authorization", token));
        }
        if req.body.is_some() {
            headers.push(("content-type", &req.content_type));
        }
        let (status, actual_headers, body) = support::send(
            router,
            &req.method,
            &req.path,
            &headers,
            req.body.as_deref().unwrap_or_default(),
        )
        .await;
        let label = format!("{} {} ({})", req.method, req.path, req.accept);
        if status.as_u16() != case.status {
            differences.push(format!(
                "{label} expected status {}, got {status}",
                case.status
            ));
            continue;
        }
        for (name, expected) in case.headers {
            if actual_headers
                .get(&name)
                .and_then(|value| value.to_str().ok())
                != Some(&expected)
            {
                differences.push(format!(
                    "{label} expected {name}: {expected}, got {:?}",
                    actual_headers.get(&name)
                ));
            }
        }
        let (mut expected, mut actual) = match case.body {
            Body::Text(expected) => {
                if body != expected {
                    differences.push(format!("{label} text body differs"));
                }
                continue;
            }
            Body::Html(()) => {
                if body.is_empty()
                    || Html::parse_document(&body).root_element().value().name() != "html"
                {
                    differences.push(format!("{label} expected a nonempty HTML response"));
                }
                continue;
            }
            Body::Json(expected) => match serde_json::from_str(&body) {
                Ok(actual) => (expected, actual),
                Err(error) => {
                    differences.push(format!("{label} expected JSON: {error}"));
                    continue;
                }
            },
            Body::Proxy(expected) => (expected, proxy(&body)),
        };
        if req.path.starts_with("/api/oty-guide/")
            && let Some(recorded) = expected.get_mut("last_modified")
            && let Some(rendered) = actual.get("last_modified")
        {
            assert!(
                rendered.as_str().is_some_and(|date| {
                    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
                }),
                "{label} must expose a calendar date",
            );
            *recorded = rendered.clone();
        }
        if req.path.starts_with("/core/teams/autocomplete?") {
            normalize_option_rosters(&mut expected);
            normalize_option_rosters(&mut actual);
        }
        // The historical autocomplete recording predates primary schools.
        // Profile 7115 has 11 Chicago appearances and two unaffiliated ones.
        // Keep checking the full label and the untouched profile ID.
        if req.path.starts_with("/core/debaters/autocomplete?")
            && let Some(profile) = expected["results"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|row| row["id"] == "7115")
        {
            for key in ["text", "selected_text"] {
                profile[key] = profile[key]
                    .as_str()
                    .unwrap()
                    .replace(
                        "(Unaffiliated)",
                        "(University of Chicago) · Unaffiliated profile",
                    )
                    .into();
            }
        }
        normalize(&mut expected, "$");
        normalize(&mut actual, "$");
        if let Some((path, query)) = req.path.split_once('?') {
            let parameters: BTreeMap<_, _> =
                url::form_urlencoded::parse(query.as_bytes()).collect();
            if parameters.contains_key("limit")
                && let Some(season) = parameters
                    .get("season")
                    .and_then(|season| season.parse().ok())
                && let Some(complete) = full.get(&(path.to_owned(), season))
            {
                select_limited_boundary(&mut expected, &actual, complete);
                normalize(&mut expected, "$");
            }
        }
        if let Some(difference) = json_difference(&expected, &actual, "$") {
            differences.push(format!("{label} {difference}"));
        }
    }
    assert!(
        differences.is_empty(),
        "{} HTTP differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
}

#[tokio::test]
async fn sqlite_http_responses_match_the_reference_fixture() {
    let (_directory, pool) = support::sqlite_fixture().await;
    compare(&support::router(pool), "http-sqlite.json.gz").await;
}

#[tokio::test]
async fn postgres_http_responses_match_the_reference_fixture() {
    let Ok(url) = std::env::var("BLACK_ROD_TEST_POSTGRES_URL") else {
        return;
    };
    let parsed = url::Url::parse(&url).unwrap();
    assert_eq!(parsed.host_str(), Some("127.0.0.1"));
    assert!(parsed.path().starts_with("/black_rod_native_test"));
    install_default_drivers();
    let pool = black_rod::migrations::connect_for_migration(&url)
        .await
        .unwrap();
    let (collation, character_type) = sqlx::query_as::<_, (String, String)>(
        "SELECT datcollate, datctype FROM pg_database WHERE datname = current_database()",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        collation == "C" && character_type == "C",
        "The recorded PostgreSQL fixture requires a database initialized with --locale=C \
         (found collation {collation} and character type {character_type})"
    );
    let tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = 'public'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        tables, 0,
        "The PostgreSQL fixture needs an empty test database"
    );
    black_rod::migrations::migrate(&pool).await.unwrap();

    let mut fixture = String::new();
    GzDecoder::new(&include_bytes!("fixtures/standings.postgres.sql.gz")[..])
        .read_to_string(&mut fixture)
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(&*fixture))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    black_rod::migrations::migrate(&pool).await.unwrap();
    compare(&support::router(pool.clone()), "http-postgres.json.gz").await;
    grid::exercise_postgres_saved_daily_preview(&pool).await;
    agent::exercise(pool.clone()).await;
    let memcached = std::env::var("BLACK_ROD_TEST_MEMCACHED_ADDR")
        .ok()
        .map(|address| address.parse().unwrap());
    workflows::exercise_results_and_rankings(pool.clone(), memcached).await;
    workflows::exercise_admin_import(pool.clone()).await;
    if let Some(cache) = memcached {
        workflows::exercise_write_quotas(pool.clone(), cache).await;
    }
    people::exercise_profile_serialization(&pool).await;
    duel::exercise(&pool).await;
    link_race::exercise(&pool).await;
    people::exercise_profile_links(&pool).await;
}

#[test]
fn rust_registers_every_route_in_the_reference_inventory() {
    let registration = regex::Regex::new(r#"\.route\(\s*"(/[^"\n]*)""#).unwrap();
    let parameter = regex::Regex::new(r"\{[^{}]+}").unwrap();
    let registered: std::collections::BTreeSet<_> = registration
        .captures_iter(include_str!("../src/routing.rs"))
        .map(|capture| parameter.replace_all(capture.get(1).unwrap().as_str(), "{}"))
        .collect();
    let missing: Vec<_> = include_str!("fixtures/routes.txt")
        .lines()
        .filter(|route| !registered.contains(*route))
        .collect();
    assert!(missing.is_empty(), "Missing Rust routes: {missing:#?}");
}

#[tokio::test]
async fn llm_proxy_wraps_team_and_school_data_and_preserves_the_request_host() {
    use axum::{
        body::Body,
        http::{Request, StatusCode, header},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    let (_directory, pool) = support::empty_sqlite().await;
    let school = support::school(&pool, "Proxy University").await;
    let person = support::profile(&pool, "Fixture Debater", school, Some("2026")).await;
    sqlx::query(
        "INSERT INTO core_team (id,name,short_name,synthetic)
                 VALUES (1,'Fixture Team','Fixture',FALSE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1)")
        .bind(person)
        .execute(&pool)
        .await
        .unwrap();
    let router = black_rod::app(support::state(pool).with_allowed_hosts("standings.example.test"));
    let read = async |endpoint: &str| {
        let mut path = url::Url::parse("http://standings.example.test/llm/").unwrap();
        path.query_pairs_mut().append_pair("endpoint", endpoint);
        let response = router
            .clone()
            .oneshot(
                Request::get(path.as_str())
                    .header(header::HOST, "standings.example.test")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{endpoint}");
        assert!(
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        proxy(std::str::from_utf8(&body).unwrap())
    };
    for query in ["", "?format=api"] {
        let team = read(&format!("/api/teams/1/detail/{query}")).await;
        assert_eq!(team["pre"]["team"]["id"], 1);
        assert_eq!(team["pre"]["team"]["name"], "Fixture Team");
    }
    let debaters = read(&format!("/api/debaters/{school}/")).await;
    assert_eq!(debaters["pre"]["school"]["name"], "Proxy University");
    assert_eq!(debaters["pre"]["debaters"][0]["id"], person);
    let schema = read("/.well-known/openapi.json").await;
    assert_eq!(
        schema["pre"]["servers"][0]["url"],
        "https://standings.example.test"
    );
    assert!(
        schema["pre"]["paths"]
            .get("/api/standings/through-date/")
            .is_some()
    );
    assert!(schema["pre"]["paths"].get("/api/oty-guide/").is_some());
    let manifest = read("/.well-known/ai-plugin.json").await;
    assert_eq!(
        manifest["pre"]["api"]["url"],
        "http://standings.example.test/.well-known/openapi.json"
    );
}

#[tokio::test]
async fn fixture_and_generated_code_exports_follow_their_data_contracts() {
    let (_directory, pool) = support::sqlite_fixture().await;
    let staff = support::create_staff(&pool).await;
    sqlx::query(
        "INSERT INTO core_generatedcode (code, created_at, user_id)
         VALUES ('FIXTURECODE1', CURRENT_TIMESTAMP, $1)",
    )
    .bind(staff)
    .execute(&pool)
    .await
    .unwrap();

    let output = tempfile::tempdir().unwrap();
    let state = support::state(pool);
    let codes = output.path().join("codes.csv");
    state
        .run_command(
            "export_generated_codes",
            &["--output".to_owned(), codes.to_str().unwrap().to_owned()],
        )
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(codes).unwrap(),
        "code,username,email\r\nFIXTURECODE1,tab,tab@example.invalid\r\n"
    );

    let snapshot = output.path().join("fixtures.json");
    state
        .run_command(
            "create_dev_fixtures",
            &["--output".to_owned(), snapshot.to_str().unwrap().to_owned()],
        )
        .await
        .unwrap();
    let records: Vec<Value> = serde_json::from_reader(std::io::BufReader::new(
        std::fs::File::open(snapshot).unwrap(),
    ))
    .unwrap();
    let user = records
        .iter()
        .find(|row| {
            row["model"] == "core.user" && row["fields"]["username"] == format!("user_{staff}")
        })
        .unwrap();
    assert_eq!(user["fields"]["email"], format!("user_{staff}@example.com"));
    assert_eq!(
        user["fields"]["password"],
        "pbkdf2_sha256$260000$fake$fakehashfordev"
    );
    let code = records
        .iter()
        .find(|row| row["model"] == "core.generatedcode")
        .unwrap();
    assert_eq!(
        code["fields"]["code"],
        format!("{:012X}", code["pk"].as_i64().unwrap())
    );
    assert!(records.iter().any(|row| row["model"] == "core.tournament"));
}

#[tokio::test]
async fn development_fixture_export_rewrites_personal_fields_and_preserves_user_relations() {
    use serde_json::json;

    let (directory, pool) = support::empty_sqlite().await;
    let requester = support::create_staff(&pool).await;
    let reviewer: i64 = sqlx::query_scalar(
        "INSERT INTO core_user (username,password,email,first_name,last_name,date_joined,
            is_active,is_staff,is_superuser,can_view_private_videos)
         SELECT 'reviewer',password,'reviewer@example.invalid','','',date_joined,TRUE,TRUE,FALSE,FALSE
         FROM core_user WHERE id=$1 RETURNING CAST(id AS BIGINT)",
    )
    .bind(requester)
    .fetch_one(&pool)
    .await
    .unwrap();
    let school = support::school(&pool, "Fixture University").await;
    let person = support::profile(&pool, "Casey Example", school, Some("2026")).await;
    let email = "private-registration@example.test";
    sqlx::query("UPDATE core_debater SET user_id=$1,email=$2 WHERE id=$3")
        .bind(requester)
        .bind(email)
        .bind(person)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO auth_group (id,name) VALUES (1,'Fixture Group')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core_user_groups (user_id,group_id) VALUES ($1,1)")
        .bind(requester)
        .execute(&pool)
        .await
        .unwrap();
    let permission = sqlx::query(
        "INSERT INTO core_user_user_permissions (user_id,permission_id)
         SELECT $1,p.id FROM auth_permission p
         JOIN django_content_type c ON c.id=p.content_type_id
         WHERE p.codename='exclusive_pre_access' AND c.app_label='core' AND c.model='user'",
    )
    .bind(requester)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(permission.rows_affected(), 1);
    sqlx::query(
        "INSERT INTO core_claimdebaterrequest
         (requested_by_id,processed_by_id,debater_id,status,created_at,denial_reason)
         VALUES ($1,$2,$3,'denied',CURRENT_TIMESTAMP,'Needs more information')",
    )
    .bind(requester)
    .bind(reviewer)
    .bind(person)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core_syntheticresolutionlog
         (actor_id,entity_type,synthetic_id,synthetic_name,resolved_to_id,resolved_to_name,
          reason,source_context,synthetic_snapshot,created_at,action)
         VALUES ($1,'debater',9001,'Synthetic Casey',$2,'Casey Example',
                 'Fixture cleanup','{}','{}',CURRENT_TIMESTAMP,'resolve')",
    )
    .bind(reviewer)
    .bind(person)
    .execute(&pool)
    .await
    .unwrap();

    let output = directory.path().join("fixture.json");
    support::state(pool.clone())
        .run_command(
            "create_dev_fixtures",
            &[format!("--output={}", output.display())],
        )
        .await
        .unwrap();
    let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
    let index = |model| rows.iter().position(|row| row["model"] == model).unwrap();
    let records = |model| &rows[index(model)]["fields"];
    let requester_name = format!("user_{requester}");
    let reviewer_name = format!("user_{reviewer}");
    let users: std::collections::BTreeMap<_, _> = rows
        .iter()
        .filter(|row| row["model"] == "core.user")
        .map(|row| {
            let fields = &row["fields"];
            (fields["username"].as_str().unwrap(), fields)
        })
        .collect();
    assert_eq!(users.len(), 2);
    assert!(users.contains_key(reviewer_name.as_str()));
    let user = users[requester_name.as_str()];
    assert_eq!(user["groups"], json!([["Fixture Group"]]));
    assert_eq!(
        user["user_permissions"],
        json!([["exclusive_pre_access", "core", "user"]])
    );
    assert_eq!(
        records("core.claimdebaterrequest")["requested_by"],
        json!([requester_name])
    );
    assert_eq!(
        records("core.claimdebaterrequest")["processed_by"],
        json!([reviewer_name])
    );
    assert_eq!(
        records("core.syntheticresolutionlog")["actor"],
        json!([reviewer_name])
    );
    assert_eq!(records("core.debater")["user"], json!([requester_name]));
    assert_eq!(
        records("core.debater")["email"],
        format!("debater-{person}@example.invalid")
    );
    assert!(index("auth.group") < index("core.user"));
    assert!(index("auth.permission") < index("core.user"));
    assert!(index("core.user") < index("core.claimdebaterrequest"));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT email FROM core_debater WHERE id=$1")
            .bind(person)
            .fetch_one(&pool)
            .await
            .unwrap(),
        email
    );
}

#[test]
fn comparison_keeps_distinct_ranks_and_checks_the_full_tied_record() {
    use serde_json::json;
    let team = |id, place, markers| {
        json!({
            "team": {"id": id, "debaters": [{"id":4}, {"id":9}]},
            "points": 40, "place": place, "place_display": "Semi-Finalist", "markers": markers,
        })
    };
    let normalized = |rows| {
        let mut result = json!({"standings":{"toty": rows}});
        normalize(&mut result, "$");
        result
    };
    let first = team(4, 3, json!([1, 2]));
    let second = team(7, 3, json!([3, 4]));
    let original = normalized(vec![first.clone(), second.clone()]);
    assert_eq!(original, normalized(vec![second.clone(), first.clone()]));
    assert_ne!(
        original,
        normalized(vec![team(7, 3, json!([4, 3])), first.clone()])
    );
    assert_ne!(
        normalized(vec![first.clone(), team(7, 4, json!([3, 4]))]),
        normalized(vec![team(7, 4, json!([3, 4])), first]),
    );
}

#[test]
fn speaker_ties_can_move_only_within_their_complete_rank() {
    use serde_json::json;
    let speaker =
        |id, points, place| json!({"debater":{"id":id},"points":points,"place_display":place});
    let normalized = |rows| {
        let mut body = json!({"standings":{"soty":rows}});
        normalize(&mut body, "$");
        body
    };
    let leader = speaker(8, 50.0, "1st");
    let first = speaker(10, 22.5, "2nd");
    let second = speaker(21, 22.5, "2nd");
    let expected = normalized(vec![leader.clone(), first.clone(), second.clone()]);
    assert_eq!(
        expected,
        normalized(vec![leader.clone(), second.clone(), first.clone()])
    );
    assert_ne!(expected, normalized(vec![leader.clone(), first.clone()]));
    assert_ne!(
        expected,
        normalized(vec![leader, speaker(21, 22.5, "3rd"), first])
    );
}

#[test]
fn roster_comparison_checks_each_members_complete_record() {
    use serde_json::json;
    let normalized = |members| {
        let mut body = json!({"standings":{"toty":[{"team":{"id":7,"debaters":members}}]}});
        normalize(&mut body, "$");
        body
    };
    let first = json!({"id":10,"name":"First"});
    let second = json!({"id":21,"name":"Second"});
    let expected = normalized(vec![first.clone(), second.clone()]);
    assert_eq!(expected, normalized(vec![second.clone(), first.clone()]));
    assert_ne!(expected, normalized(vec![second.clone()]));
    assert_ne!(
        expected,
        normalized(vec![second, json!({"id":10,"name":"Changed"})])
    );
}

#[test]
fn clubs_keep_their_defined_replay_order() {
    use serde_json::json;
    let club = |id| json!({"school":{"id":id},"points":4,"place":1,"all_markers":[]});
    let mut expected = json!({"standings":{"coty":[club(7),club(9)]}});
    let mut reversed = json!({"standings":{"coty":[club(9),club(7)]}});
    normalize(&mut expected, "$");
    normalize(&mut reversed, "$");
    assert_ne!(expected, reversed);
}
