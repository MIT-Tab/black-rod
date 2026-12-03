use axum::{
    Router,
    http::{HeaderMap, StatusCode, header},
};

use super::send;

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<(&'a str, &'a str)> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|header| {
            let value = header.to_str().unwrap();
            let (pair, _) = value.split_once(';')?;
            let (key, contents) = pair.split_once('=')?;
            (key == name).then_some((contents, value))
        })
}

#[derive(Clone)]
pub struct Browser {
    pub cookie: String,
    pub csrf: String,
}

impl Browser {
    pub async fn signin(router: &Router, remember: bool, next: &str) -> (Self, HeaderMap) {
        Self::signin_as(router, "tab", remember, next).await
    }

    pub async fn signin_as(
        router: &Router,
        username: &str,
        remember: bool,
        next: &str,
    ) -> (Self, HeaderMap) {
        let (status, headers, markup) = send(router, "GET", "/auth/login/", &[], "").await;
        assert_eq!(status, StatusCode::OK, "{markup}");
        assert!(cookie(&headers, "sessionid").is_none());
        let (token, _) = cookie(&headers, "csrftoken").unwrap();
        let returned = Self {
            cookie: format!("csrftoken={token}"),
            csrf: token.to_owned(),
        };
        let (status, headers, markup) = returned
            .submit(
                router,
                "/auth/login/",
                &[
                    ("username", username),
                    ("password", "password"),
                    ("remember", if remember { "on" } else { "" }),
                    ("next", next),
                ],
            )
            .await;
        assert_eq!(status, StatusCode::FOUND, "{markup}");
        let (session, _) = cookie(&headers, "sessionid").unwrap();
        let updated = cookie(&headers, "csrftoken").map_or(token, |token| token.0);
        let client = Self {
            cookie: format!("csrftoken={updated}; sessionid={session}"),
            csrf: updated.to_owned(),
        };
        (client, headers)
    }

    pub async fn get(&self, router: &Router, url: &str) -> (StatusCode, HeaderMap, String) {
        send(router, "GET", url, &[("cookie", &self.cookie)], "").await
    }

    pub async fn submit(
        &self,
        router: &Router,
        url: &str,
        fields: &[(&str, &str)],
    ) -> (StatusCode, HeaderMap, String) {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("csrfmiddlewaretoken", &self.csrf)
            .extend_pairs(fields)
            .finish();
        send(
            router,
            "POST",
            url,
            &[
                ("cookie", &self.cookie),
                ("content-type", "application/x-www-form-urlencoded"),
                ("origin", "http://127.0.0.1"),
            ],
            &body,
        )
        .await
    }
}
