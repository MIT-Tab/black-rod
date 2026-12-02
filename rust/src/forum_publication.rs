use std::{fmt, time::Duration};

use serde_json::json;
use sqlx::{AnyConnection, AnyPool};
use url::Url;

#[derive(Clone)]
pub struct ForumPublication {
    base: Url,
    origin: Url,
    token: String,
    client: reqwest::Client,
}

impl fmt::Debug for ForumPublication {
    fn fmt(&self, format: &mut fmt::Formatter<'_>) -> fmt::Result {
        format
            .debug_struct("ForumPublication")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl ForumPublication {
    pub fn new(base: &str, origin: &str, token: String) -> Result<Self, &'static str> {
        let parse = |input: &str| {
            let url = Url::parse(input).map_err(|_| "Invalid forum publication URL.")?;
            if !matches!(url.scheme(), "http" | "https")
                || url.host().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err("Invalid forum publication URL.");
            }
            Ok(url)
        };
        let base = parse(base)?;
        let origin = parse(origin)?;
        if origin.path() != "/" {
            return Err("Invalid standings origin for forum publication.");
        }
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "Could not initialize forum publication.")?;
        Ok(Self {
            base,
            origin,
            token,
            client,
        })
    }

    async fn deliver(&self, pool: &AnyPool, id: i64) -> Result<(), sqlx::Error> {
        let Some(publication) = sqlx::query_scalar::<_, String>(
            "SELECT forum_publication_id FROM core_tournament t
             WHERE id=$1 AND forum_publication_id IS NOT NULL AND NOT forum_tab_cards_synced
             AND EXISTS (SELECT 1 FROM core_round WHERE tournament_id=t.id)",
        )
        .bind(id)
        .fetch_optional(pool)
        .await?
        else {
            return Ok(());
        };
        if !valid_id(&publication) {
            return Ok(());
        }
        let mut endpoint = self.base.clone();
        endpoint
            .path_segments_mut()
            .expect("HTTP URL supports path segments")
            .pop_if_empty()
            .extend([
                "wp-json",
                "apda-forum",
                "v1",
                "tournaments",
                publication.as_str(),
                "tab-cards",
            ]);
        let url = self
            .origin
            .join(&format!("/core/tournaments/{id}#tab-cards"))
            .expect("valid tournament path");
        let result = self
            .client
            .post(endpoint)
            .header("X-APDA-Results-Token", &self.token)
            .json(&json!({"url":url.as_str()}))
            .send()
            .await;
        match result {
            Ok(response) if response.status() == reqwest::StatusCode::OK => {
                sqlx::query(
                    "UPDATE core_tournament SET forum_tab_cards_synced=TRUE
                     WHERE id=$1 AND forum_publication_id=$2",
                )
                .bind(id)
                .bind(&publication)
                .execute(pool)
                .await?;
            }
            Ok(response) => eprintln!(
                "Forum tab card delivery for tournament {id} returned HTTP {}.",
                response.status()
            ),
            Err(_) => eprintln!("Forum tab card delivery for tournament {id} failed."),
        }
        Ok(())
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) async fn associate(
    conn: &mut AnyConnection,
    tournament: i64,
    id: Option<&str>,
) -> Result<(), crate::tournament_import::Error> {
    let Some(id) = id else {
        return Ok(());
    };
    let updated = sqlx::query(
        "UPDATE core_tournament SET forum_publication_id=$2
         WHERE id=$1 AND (forum_publication_id IS NULL OR forum_publication_id=$2)",
    )
    .bind(tournament)
    .bind(id)
    .execute(conn)
    .await;
    match updated {
        Ok(value) if value.rows_affected() == 1 => Ok(()),
        Ok(_) => Err(crate::tournament_import::invalid(
            "This forum posting ID conflicts with a tournament already linked to the forum.",
        )),
        Err(error)
            if error
                .as_database_error()
                .is_some_and(|error| error.is_unique_violation()) =>
        {
            Err(crate::tournament_import::invalid(
                "This forum posting ID conflicts with a tournament already linked to the forum.",
            ))
        }
        Err(error) => Err(error.into()),
    }
}

impl crate::AppState {
    pub fn with_forum_publication(mut self, forum: ForumPublication) -> Self {
        self.forum_publication = Some(std::sync::Arc::new(forum));
        self
    }

    pub(crate) async fn publish_forum_cards(&self, tournament: i64) {
        if let Some(forum) = &self.forum_publication
            && forum.deliver(&self.pool, tournament).await.is_err()
        {
            eprintln!("Could not persist forum tab card delivery for tournament {tournament}.");
        }
    }

    pub(crate) async fn retry_forum_cards(&self) -> Result<(), sqlx::Error> {
        let Some(forum) = &self.forum_publication else {
            return Ok(());
        };
        let pending = sqlx::query_scalar::<_, i64>(
            "SELECT CAST(id AS BIGINT) FROM core_tournament t
             WHERE forum_publication_id IS NOT NULL AND NOT forum_tab_cards_synced
             AND EXISTS (SELECT 1 FROM core_round WHERE tournament_id=t.id) ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await?;
        for tournament in pending {
            forum.deliver(&self.pool, tournament).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::{
        Json, Router,
        extract::Path,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    use flate2::read::GzDecoder;
    use serde_json::Value;
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn retries_only_committed_linked_results_and_keeps_the_successful_delivery() {
        let mut fixture = tempfile::NamedTempFile::new().unwrap();
        std::io::copy(
            &mut GzDecoder::new(&include_bytes!("../tests/fixtures/standings.sqlite3.gz")[..]),
            &mut fixture,
        )
        .unwrap();
        sqlx::any::install_default_drivers();
        let pool = crate::migrations::connect_for_migration(&format!(
            "sqlite://{}?mode=rw",
            fixture.path().display(),
        ))
        .await
        .unwrap();
        crate::migrations::migrate(&pool).await.unwrap();
        let event = sqlx::query_scalar::<_, i64>(
            "SELECT CAST(tournament_id AS BIGINT) FROM core_round ORDER BY id LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let other_event = sqlx::query_scalar::<_, i64>(
            "SELECT CAST(t.id AS BIGINT) FROM core_tournament t
             WHERE NOT EXISTS (SELECT 1 FROM core_round r WHERE r.tournament_id=t.id)
             ORDER BY t.id LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        let publication = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let requests = std::sync::Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let router = Router::new().route("/wp-json/apda-forum/v1/tournaments/{id}/tab-cards", post(
            move |Path(id): Path<String>, headers: HeaderMap, Json(payload): Json<Value>| {
                let count = count.clone();
                async move {
                    assert_eq!(id, publication);
                    assert_eq!(headers["x-apda-results-token"], "local-test-token");
                    assert_eq!(payload, json!({"url":format!("https://results.example.test/core/tournaments/{event}#tab-cards")}));
                    if count.fetch_add(1, Ordering::SeqCst) == 0 {
                        StatusCode::SERVICE_UNAVAILABLE
                    } else {
                        StatusCode::OK
                    }
                }
            }
        ));
        let server = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
        let state = crate::AppState::new(pool.clone(), 2026).with_forum_publication(
            ForumPublication::new(
                &endpoint,
                "https://results.example.test",
                "local-test-token".to_owned(),
            )
            .unwrap(),
        );

        let mut rollback = pool.begin().await.unwrap();
        associate(&mut rollback, event, Some(publication))
            .await
            .unwrap();
        rollback.rollback().await.unwrap();
        state.retry_forum_cards().await.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 0);

        let mut commit = pool.begin().await.unwrap();
        associate(&mut commit, event, Some(publication))
            .await
            .unwrap();
        associate(
            &mut commit,
            other_event,
            Some("abcdef0123456789abcdef0123456789"),
        )
        .await
        .unwrap();
        commit.commit().await.unwrap();
        let mut duplicate = pool.begin().await.unwrap();
        assert!(
            associate(&mut duplicate, other_event, Some(publication))
                .await
                .is_err()
        );
        duplicate.rollback().await.unwrap();

        state.publish_forum_cards(event).await;
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        state.retry_forum_cards().await.unwrap();
        state.retry_forum_cards().await.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        let synced = sqlx::query_scalar::<_, i64>(
            "SELECT CAST(CASE WHEN forum_tab_cards_synced THEN 1 ELSE 0 END AS BIGINT)
             FROM core_tournament WHERE id=$1",
        )
        .bind(event)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(synced, 1);
        server.abort();
    }

    #[test]
    fn accepts_only_lowercase_hexadecimal_publication_ids() {
        assert!(valid_id("0123456789abcdef0123456789abcdef"));
        assert!(!valid_id("0123456789abcdef0123456789ABCDEf"));
        assert!(!valid_id("0123456789abcdef0123456789abcde"));
        assert!(!valid_id("0123456789abcdef0123456789abcdég"));
    }
}
