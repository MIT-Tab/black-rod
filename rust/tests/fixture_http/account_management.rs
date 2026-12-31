use axum::{
    Router,
    http::{HeaderMap, StatusCode, header},
};
use scraper::{Html, Selector};

use crate::support::{self, Browser, cookie};

fn rotate(browser: &Browser, headers: &HeaderMap) -> Browser {
    let session = cookie(headers, "sessionid").unwrap().0;
    let csrf = cookie(headers, "csrftoken").map_or(browser.csrf.as_str(), |(value, _)| value);
    Browser {
        cookie: format!("csrftoken={csrf}; sessionid={session}"),
        csrf: csrf.to_owned(),
    }
}

#[tokio::test]
async fn generated_codes_are_unique_account_bound_and_shown_once() {
    let (_directory, pool) = support::empty_sqlite().await;
    let id = support::create_user(&pool, "code-reader").await;
    support::create_staff(&pool).await;
    let app = support::router(pool.clone());
    let path = "/core/generated-codes/";
    let anonymous = support::send(&app, "GET", path, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::FOUND);
    assert!(
        anonymous.1[header::LOCATION]
            .to_str()
            .unwrap()
            .contains(path)
    );
    let (mut reader, _) = Browser::signin_as(&app, "code-reader", false, "/").await;
    let home = reader.get(&app, "/").await;
    assert_eq!(home.0, StatusCode::OK);
    assert!(!home.2.contains(path));
    let entered = reader.get(&app, path).await;
    assert_eq!(entered.0, StatusCode::OK);
    assert!(!entered.2.contains("Latest code"));
    let selector = Selector::parse("code").unwrap();
    let mut codes = Vec::new();
    for _ in 0..2 {
        let (status, headers, _) = reader.submit(&app, path, &[]).await;
        assert_eq!(status, StatusCode::FOUND);
        assert_eq!(headers[header::LOCATION], path);
        reader = rotate(&reader, &headers);
        let (status, headers, page) = reader.get(&app, path).await;
        assert_eq!(status, StatusCode::OK);
        let markup = Html::parse_document(&page);
        let code = markup
            .select(&selector)
            .next()
            .unwrap()
            .text()
            .collect::<String>();
        assert_eq!(code.len(), 12);
        assert!(
            code.bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        );
        reader = rotate(&reader, &headers);
        let refreshed = reader.get(&app, path).await;
        assert_eq!(refreshed.0, StatusCode::OK);
        assert!(!refreshed.2.contains(&code));
        codes.push(code);
    }
    assert_ne!(codes[0], codes[1]);
    let stored = sqlx::query_as::<_, (String, i64)>(
        "SELECT code,CAST(user_id AS BIGINT) FROM core_generatedcode ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(stored, [(codes[0].clone(), id), (codes[1].clone(), id)]);
    let repeated = sqlx::query(
        "INSERT INTO core_generatedcode (user_id,code,created_at) VALUES ($1,$2,CURRENT_TIMESTAMP)",
    )
    .bind(id)
    .bind(&codes[0])
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(repeated.as_database_error().unwrap().is_unique_violation());
    let (admin, _) = Browser::signin(&app, false, "/admin/").await;
    let index = admin.get(&app, "/admin/").await;
    assert_eq!(index.0, StatusCode::OK);
    assert!(!index.2.contains("/admin/core/generatedcode/"));
    assert_eq!(
        admin.get(&app, "/admin/core/generatedcode/").await.0,
        StatusCode::NOT_FOUND
    );
}

async fn read_email_notice(app: &Router, browser: &Browser, headers: &HeaderMap) -> String {
    let messages = cookie(headers, "messages")
        .expect("email action should set a notice")
        .0;
    let cookies = format!("{}; messages={messages}", browser.cookie);
    let response = support::send(app, "GET", "/accounts/email/", &[("cookie", &cookies)], "").await;
    assert_eq!(response.0, StatusCode::OK);
    response.2
}

#[tokio::test]
async fn password_changes_rotate_the_session_and_require_the_current_password() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let app = support::router(pool);
    let (browser, _) = Browser::signin(&app, true, "/").await;
    let (other, _) = Browser::signin(&app, false, "/").await;
    let current = "/accounts/password/change/";
    for (legacy, target) in [
        ("/auth/password_change/", current),
        ("/auth/password_change/done/", current),
        ("/auth/password_reset/", "/accounts/password/reset/"),
        (
            "/auth/password_reset/done/",
            "/accounts/password/reset/done/",
        ),
        ("/auth/reset/done/", "/accounts/password/reset/key/done/"),
        ("/auth/reset/MQ/old-token/", "/accounts/password/reset/"),
    ] {
        let moved = support::send(&app, "GET", legacy, &[], "").await;
        assert_eq!(moved.0, StatusCode::MOVED_PERMANENTLY, "{legacy}");
        assert_eq!(moved.1[header::LOCATION], target, "{legacy}");
    }
    let anonymous = support::send(&app, "GET", current, &[], "").await;
    assert_eq!(anonymous.0, StatusCode::FOUND);
    assert!(
        anonymous.1[header::LOCATION]
            .to_str()
            .unwrap()
            .contains("next=/accounts/password/change/")
    );
    assert_eq!(browser.get(&app, current).await.0, StatusCode::OK);
    let legacy_secret = "Climbing!7412-Ridge";
    let wrong = browser
        .submit(
            &app,
            current,
            &[
                ("oldpassword", "wrong"),
                ("password1", legacy_secret),
                ("password2", legacy_secret),
            ],
        )
        .await;
    assert_eq!(wrong.0, StatusCode::OK);
    assert!(wrong.2.contains("Please type your current password."));
    let changed = browser
        .submit(
            &app,
            current,
            &[
                ("oldpassword", "password"),
                ("password1", legacy_secret),
                ("password2", legacy_secret),
            ],
        )
        .await;
    assert_eq!(changed.0, StatusCode::FOUND);
    assert_eq!(changed.1[header::LOCATION], current);
    assert!(
        cookie(&changed.1, "sessionid")
            .unwrap()
            .1
            .contains("Max-Age=2592000")
    );
    let updated = rotate(&browser, &changed.1);
    assert_ne!(updated.cookie, browser.cookie);
    for previous in [&browser, &other] {
        assert_eq!(previous.get(&app, "/admin/").await.0, StatusCode::FOUND);
    }
    assert_eq!(updated.get(&app, current).await.0, StatusCode::OK);

    let misplaced = updated.get(&app, "/accounts/password/set/").await;
    assert_eq!(misplaced.0, StatusCode::FOUND);
    assert_eq!(misplaced.1[header::LOCATION], current);
    let invalid = updated
        .submit(
            &app,
            current,
            &[
                ("oldpassword", legacy_secret),
                ("password1", "12345678"),
                ("password2", "12345678"),
            ],
        )
        .await;
    assert_eq!(invalid.0, StatusCode::OK);
    assert!(invalid.2.contains("This password is too common."));
    assert!(invalid.2.contains("This password is entirely numeric."));
    let fresh_secret = "Valley%88-river-long";
    let changed = updated
        .submit(
            &app,
            current,
            &[
                ("oldpassword", legacy_secret),
                ("password1", fresh_secret),
                ("password2", fresh_secret),
                ("next", "/accounts/email/"),
            ],
        )
        .await;
    assert_eq!(changed.0, StatusCode::FOUND);
    assert_eq!(changed.1[header::LOCATION], "/accounts/email/");
    let latest = rotate(&updated, &changed.1);
    assert_eq!(latest.get(&app, "/admin/").await.0, StatusCode::OK);
    assert_eq!(updated.get(&app, "/admin/").await.0, StatusCode::FOUND);

    let reauthenticate = "/accounts/reauthenticate/";
    let wrong = latest
        .submit(&app, reauthenticate, &[("password", legacy_secret)])
        .await;
    assert_eq!(wrong.0, StatusCode::OK);
    assert!(wrong.2.contains("Incorrect password."));
    let verified = latest
        .submit(
            &app,
            reauthenticate,
            &[("password", fresh_secret), ("next", "/accounts/email/")],
        )
        .await;
    assert_eq!(verified.0, StatusCode::FOUND);
    assert_eq!(verified.1[header::LOCATION], "/accounts/email/");
    assert_eq!(
        rotate(&latest, &verified.1).get(&app, "/admin/").await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn account_email_management_requires_verified_primary_and_preserves_other_users() {
    let (_directory, pool) = support::empty_sqlite().await;
    let user = support::create_staff(&pool).await;
    let other = support::create_user(&pool, "secondary-user").await;
    for (address, verified, primary, owner) in [
        ("tab@example.invalid", true, true, user),
        ("pending@example.invalid", false, false, user),
        ("secondary@example.invalid", true, false, user),
        ("unrelated@example.invalid", true, true, other),
    ] {
        sqlx::query(r#"INSERT INTO account_emailaddress (email,verified,"primary",user_id) VALUES ($1,$2,$3,$4)"#)
            .bind(address).bind(verified).bind(primary).bind(owner).execute(&pool).await.unwrap();
    }
    let app = support::router(pool.clone());
    let (browser, _) = Browser::signin(&app, false, "/").await;
    let path = "/accounts/email/";
    let page = browser.get(&app, path).await;
    assert_eq!(page.0, StatusCode::OK);
    assert!(page.2.contains("pending@example.invalid"));
    assert!(!page.2.contains("unrelated@example.invalid"));
    let scenarios = [
        (
            "PENDING@EXAMPLE.INVALID",
            "This email address is already associated with this account.",
        ),
        (
            "UNRELATED@EXAMPLE.INVALID",
            "This email address is already associated with another account.",
        ),
        ("bad address", "Enter a valid email address."),
    ];
    for (email, expected) in scenarios {
        let invalid = browser
            .submit(&app, path, &[("email", email), ("action_add", "1")])
            .await;
        assert_eq!(invalid.0, StatusCode::OK);
        assert!(invalid.2.contains(expected), "{email}");
    }
    let unverified = browser
        .submit(
            &app,
            path,
            &[
                ("email", "pending@example.invalid"),
                ("action_primary", "1"),
            ],
        )
        .await;
    assert_eq!(unverified.0, StatusCode::OK);
    assert!(
        read_email_notice(&app, &browser, &unverified.1)
            .await
            .contains("Your primary email address must be verified.")
    );
    let protected = browser
        .submit(
            &app,
            path,
            &[("email", "tab@example.invalid"), ("action_remove", "1")],
        )
        .await;
    assert_eq!(protected.0, StatusCode::OK);
    assert!(
        read_email_notice(&app, &browser, &protected.1)
            .await
            .contains("You cannot remove your primary email address")
    );
    assert_eq!(
        browser
            .submit(
                &app,
                path,
                &[
                    ("email", "secondary@example.invalid"),
                    ("action_primary", "1")
                ]
            )
            .await
            .0,
        StatusCode::FOUND
    );
    assert_eq!(
        browser
            .submit(
                &app,
                path,
                &[("email", "tab@example.invalid"), ("action_remove", "1")]
            )
            .await
            .0,
        StatusCode::FOUND
    );
    let records = sqlx::query_as::<_, (String, i64, i64)>(r#"SELECT email,CAST(user_id AS BIGINT),CAST(CASE WHEN "primary" THEN 1 ELSE 0 END AS BIGINT) FROM account_emailaddress ORDER BY email"#)
        .fetch_all(&pool).await.unwrap();
    assert_eq!(
        records,
        [
            ("pending@example.invalid".into(), user, 0),
            ("secondary@example.invalid".into(), user, 1),
            ("unrelated@example.invalid".into(), other, 1)
        ]
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT email FROM core_user WHERE id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "secondary@example.invalid"
    );
}
