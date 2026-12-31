use std::{
    net::TcpListener as StdListener,
    process::{Child, Command, Stdio},
    time::Duration,
};

use reqwest::{Client, StatusCode, header};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::{sleep, timeout},
};

use crate::support;

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn mail_connection(socket: TcpStream, out: mpsc::Sender<String>) -> std::io::Result<()> {
    let mut socket = BufReader::new(socket);
    socket.write_all(b"220 fixture SMTP\r\n").await?;
    let mut line = String::new();
    while socket.read_line(&mut line).await? != 0 {
        let command = line.split_ascii_whitespace().next().unwrap_or_default();
        let reply = match command {
            "DATA" => {
                socket.write_all(b"354 Start mail input\r\n").await?;
                let mut message = String::new();
                line.clear();
                while socket.read_line(&mut line).await? != 0 {
                    if line == ".\r\n" {
                        break;
                    }
                    message.push_str(&line);
                    line.clear();
                }
                let _ = out.send(message).await;
                "250 Mail queued\r\n"
            }
            "EHLO" | "HELO" | "MAIL" | "RCPT" | "RSET" | "NOOP" => "250 ok\r\n",
            "QUIT" => {
                socket.write_all(b"221 Bye\r\n").await?;
                return Ok(());
            }
            _ => "500 Unknown command\r\n",
        };
        socket.write_all(reply.as_bytes()).await?;
        line.clear();
    }
    Ok(())
}

fn cookie(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|header| {
            let (pair, _) = header.to_str().ok()?.split_once(';')?;
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| value.to_owned())
        })
}

async fn legacy_password_recovery(
    client: &Client,
    base: &str,
    csrf: &str,
    messages: &mut mpsc::Receiver<String>,
) {
    let submit = |path: &str, fields: &[(&str, &str)], session: Option<&str>| {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("csrfmiddlewaretoken", csrf)
            .extend_pairs(fields)
            .finish();
        let mut cookies = format!("csrftoken={csrf}");
        if let Some(session) = session {
            cookies.push_str(&format!("; sessionid={session}"));
        }
        client
            .post(format!("{base}{path}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::ORIGIN, base)
            .header(header::COOKIE, cookies)
            .body(body)
            .send()
    };
    let reset = "/auth/password_reset/";
    let malformed = submit(reset, &[("email", "no address")], None)
        .await
        .unwrap();
    assert_eq!(malformed.status(), StatusCode::OK);
    assert!(
        malformed
            .text()
            .await
            .unwrap()
            .contains("Enter a valid email address.")
    );
    let unknown = submit(reset, &[("email", "missing@example.invalid")], None)
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::FOUND);
    assert_eq!(
        unknown.headers()[header::LOCATION],
        "/auth/password_reset/done/"
    );
    assert!(messages.try_recv().is_err());
    let known = submit(reset, &[("email", "recipient@example.invalid")], None)
        .await
        .unwrap();
    assert_eq!(known.status(), StatusCode::FOUND);
    assert_eq!(
        unknown.headers()[header::LOCATION],
        known.headers()[header::LOCATION]
    );
    let message = timeout(Duration::from_secs(5), messages.recv())
        .await
        .unwrap()
        .unwrap();
    let unfolded = message.replace("=\r\n", "");
    let prefix = format!("{base}/auth/reset/");
    let link = unfolded
        .split_whitespace()
        .find(|part| part.starts_with(&prefix))
        .unwrap();
    assert!(unfolded.contains("native_mail_fixture"));
    let staged = client.get(link).send().await.unwrap();
    assert_eq!(staged.status(), StatusCode::FOUND);
    let path = staged.headers()[header::LOCATION].to_str().unwrap();
    assert!(path.ends_with("/set-password/"));
    let session = cookie(&staged, "sessionid").unwrap();
    let form = client
        .get(format!("{base}{path}"))
        .header(header::COOKIE, format!("sessionid={session}"))
        .send()
        .await
        .unwrap();
    assert_eq!(form.status(), StatusCode::OK);
    assert!(form.text().await.unwrap().contains("Enter new password"));
    let password = "River!640-tree-arch";
    let updated = submit(
        path,
        &[("new_password1", password), ("new_password2", password)],
        Some(&session),
    )
    .await
    .unwrap();
    assert_eq!(updated.status(), StatusCode::FOUND);
    assert_eq!(updated.headers()[header::LOCATION], "/auth/reset/done/");
    let replay = client.get(link).send().await.unwrap();
    assert_eq!(replay.status(), StatusCode::OK);
    assert!(
        replay
            .text()
            .await
            .unwrap()
            .contains("Password reset unsuccessful")
    );
}

async fn claim_decision_mail(
    client: &Client,
    base: &str,
    pool: &sqlx::AnyPool,
    session: &str,
    csrf: &str,
    messages: &mut mpsc::Receiver<String>,
) {
    let campus = support::school(pool, "Mail Claim College").await;
    let debater = support::profile(pool, "Mail ClaimTarget", campus, None).await;
    let user = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(id AS BIGINT) FROM core_user WHERE username='native_mail_fixture'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let claim = sqlx::query_scalar::<_, i64>(
        "INSERT INTO core_claimdebaterrequest (requested_by_id,debater_id,status,created_at,denial_reason)
         VALUES ($1,$2,'pending',CURRENT_TIMESTAMP,'') RETURNING CAST(id AS BIGINT)",
    )
    .bind(user)
    .bind(debater)
    .fetch_one(pool)
    .await
    .unwrap();
    let superuser = |flag: bool| {
        sqlx::query("UPDATE core_user SET is_superuser=$2 WHERE id=$1")
            .bind(user)
            .bind(flag)
            .execute(pool)
    };
    superuser(true).await.unwrap();
    let fields = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("csrfmiddlewaretoken", csrf)
        .append_pair("request_id", &claim.to_string())
        .append_pair("action", "deny")
        .append_pair("denial_reason", "Different school")
        .finish();
    let denied = client
        .post(format!("{base}/core/claim-debater/review/"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, base)
        .header(
            header::COOKIE,
            format!("csrftoken={csrf}; sessionid={session}"),
        )
        .body(fields)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FOUND);
    superuser(false).await.unwrap();
    let message = timeout(Duration::from_secs(5), messages.recv())
        .await
        .unwrap()
        .unwrap();
    let unfolded = message.replace("=\r\n", "");
    assert!(unfolded.contains("recipient@example.invalid"));
    assert!(unfolded.contains("Mail ClaimTarget was not approved."));
    assert!(unfolded.contains("Reason given: Different school"));
    assert!(unfolded.contains(&format!("{base}/core/my-profile/")));
}

#[tokio::test]
async fn signup_email_confirmation_and_password_recovery_use_real_delivery() {
    let (directory, pool) = support::sqlite_fixture().await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let smtp = format!("smtp://{}", listener.local_addr().unwrap());
    let (sender, mut messages) = mpsc::channel(2);
    let publisher = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let sender = sender.clone();
            tokio::spawn(async move {
                let _ = mail_connection(socket, sender).await;
            });
        }
    });

    let port = StdListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let bind = format!("127.0.0.1:{port}");
    let base = format!("http://{bind}");
    sqlx::query("UPDATE django_site SET domain=$1 WHERE id=1")
        .bind(&bind)
        .execute(&pool)
        .await
        .unwrap();
    let files = directory.path();
    std::fs::create_dir_all(files.join("apda/assets")).unwrap();
    std::fs::create_dir_all(files.join("rust/static/vendor")).unwrap();
    std::fs::write(
        files.join("webpack-stats.json"),
        r#"{"status":"done","chunks":{"main":["main.js"]}}"#,
    )
    .unwrap();

    let database = pool.connect_options();
    let mut service = Service(
        Command::new(env!("CARGO_BIN_EXE_black-rod"))
            .args(["serve"])
            .env("DOT_ENV_FILE", "/dev/null")
            .env("ENV", "production")
            .env_remove("SENTRY_DSN")
            .env("SECRET_KEY", support::SECRET)
            .env("BLACK_ROD_RELEASE_ROOT", files)
            .env("BLACK_ROD_DATABASE_URL", database.database_url.as_str())
            .env("BLACK_ROD_BIND", &bind)
            .env("BLACK_ROD_PUBLIC_ORIGIN", &base)
            .env("BLACK_ROD_ALLOWED_HOSTS", "127.0.0.1")
            .env("BLACK_ROD_DIRECT_CONNECTIONS", "1")
            .env("BLACK_ROD_CURRENT_SEASON", "2026")
            .env("BLACK_ROD_MEMCACHED_ADDR", "127.0.0.1:1")
            .env("BLACK_ROD_SMTP_URL", smtp)
            .env("BLACK_ROD_FROM_EMAIL", "sender@example.invalid")
            .env("LIVE_MITTAB_DIRECTORY_URL", "")
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let ready = format!("{base}/robots.txt");
    let mut serving = false;
    for _ in 0..100 {
        assert!(
            service.0.try_wait().unwrap().is_none(),
            "Rust server exited before binding"
        );
        if client
            .get(&ready)
            .send()
            .await
            .is_ok_and(|r| r.status() == StatusCode::OK)
        {
            serving = true;
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    assert!(serving);

    let signup = format!("{base}/accounts/signup/");
    let form = client.get(&signup).send().await.unwrap();
    assert_eq!(form.status(), StatusCode::OK);
    let csrf = cookie(&form, "csrftoken").unwrap();
    let fields = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("username", "native_mail_fixture")
        .append_pair("email", "recipient@example.invalid")
        .append_pair("password1", "eV9yQ7!_rust6b")
        .append_pair("password2", "eV9yQ7!_rust6b")
        .append_pair("csrfmiddlewaretoken", &csrf)
        .finish();
    let registered = client
        .post(&signup)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, &base)
        .header(header::COOKIE, format!("csrftoken={csrf}"))
        .body(fields)
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), StatusCode::FOUND);
    let session = cookie(&registered, "sessionid").unwrap();
    let csrf = cookie(&registered, "csrftoken").unwrap_or(csrf);
    let email = timeout(Duration::from_secs(5), messages.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(email.contains("recipient@example.invalid"));
    let unfolded = email.replace("=\r\n", "");
    let prefix = format!("{base}/accounts/confirm-email/");
    let link = unfolded
        .split_whitespace()
        .find(|part| part.starts_with(&prefix))
        .expect("confirmation email should include the account link");
    let pending = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM account_emailaddress WHERE email='recipient@example.invalid' AND NOT verified",
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(pending, 1);
    claim_decision_mail(&client, &base, &pool, &session, &csrf, &mut messages).await;

    let confirmed = client
        .post(link)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, &base)
        .header(
            header::COOKIE,
            format!("csrftoken={csrf}; sessionid={session}"),
        )
        .body(format!("csrfmiddlewaretoken={csrf}"))
        .send()
        .await
        .unwrap();
    assert_eq!(confirmed.status(), StatusCode::FOUND);
    let verified = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM account_emailaddress WHERE email='recipient@example.invalid' AND verified",
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(verified, 1);
    let reset = format!("{base}/accounts/password/reset/");
    let form = client.get(&reset).send().await.unwrap();
    assert_eq!(form.status(), StatusCode::OK);
    let csrf = cookie(&form, "csrftoken").unwrap();
    let requested = client
        .post(&reset)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, &base)
        .header(header::COOKIE, format!("csrftoken={csrf}"))
        .body(format!(
            "csrfmiddlewaretoken={csrf}&email=recipient%40example.invalid"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(requested.status(), StatusCode::FOUND);
    assert_eq!(
        requested.headers()[header::LOCATION],
        "/accounts/password/reset/done/"
    );
    let email = timeout(Duration::from_secs(5), messages.recv())
        .await
        .unwrap()
        .unwrap();
    let unfolded = email.replace("=\r\n", "");
    let prefix = format!("{base}/accounts/password/reset/key/");
    let link = unfolded
        .split_whitespace()
        .find(|part| part.starts_with(&prefix))
        .expect("password reset email should include the key link");
    let staged = client.get(link).send().await.unwrap();
    assert_eq!(staged.status(), StatusCode::FOUND);
    let destination = staged.headers()[header::LOCATION].to_str().unwrap();
    assert!(destination.ends_with("-set-password/"));
    let session = cookie(&staged, "sessionid").unwrap();

    let password = "Fz5v2Q-rotated6";
    let fields = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("password1", password)
        .append_pair("password2", password)
        .append_pair("csrfmiddlewaretoken", &csrf)
        .finish();
    let recovered = client
        .post(format!("{base}{destination}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, &base)
        .header(
            header::COOKIE,
            format!("csrftoken={csrf}; sessionid={session}"),
        )
        .body(fields)
        .send()
        .await
        .unwrap();
    assert_eq!(recovered.status(), StatusCode::FOUND);
    assert_eq!(
        recovered.headers()[header::LOCATION],
        "/accounts/password/reset/key/done/"
    );
    let reused = client.get(link).send().await.unwrap();
    assert_eq!(reused.status(), StatusCode::OK);
    assert!(cookie(&reused, "sessionid").is_none());
    legacy_password_recovery(&client, &base, &csrf, &mut messages).await;
    #[cfg(unix)]
    {
        drop(reused);
        drop(client);
        let termination = Command::new("kill")
            .args(["-TERM", &service.0.id().to_string()])
            .status()
            .unwrap();
        assert!(termination.success());
        // Let the real server finish so LLVM can flush its subprocess profile.
        let result = timeout(Duration::from_secs(5), async {
            loop {
                if let Some(status) = service.0.try_wait().unwrap() {
                    break status;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("Rust server must shut down after SIGTERM");
        assert!(result.success(), "{result}");
    }
    publisher.abort();
}
