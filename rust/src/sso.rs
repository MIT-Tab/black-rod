use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use moka::future::Cache;
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{AnyPool, Row};
use unicode_normalization::UnicodeNormalization;

use crate::{AppState, login, session};

pub(crate) const COOKIE_NAME: &str = "apda_sso";

static GLOBAL: OnceLock<Arc<Sso>> = OnceLock::new();

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Claims {
    pub(crate) v: u8,
    pub(crate) uid: i64,
    #[serde(default)]
    pub(crate) login: String,
    #[serde(default)]
    pub(crate) email: String,
    #[serde(default)]
    pub(crate) first: String,
    #[serde(default)]
    pub(crate) last: String,
    #[serde(default)]
    pub(crate) roles: Vec<String>,
    #[serde(default)]
    pub(crate) sid: String,
    #[serde(default)]
    pub(crate) iat: i64,
    pub(crate) exp: i64,
}

impl Claims {
    pub(crate) fn can_view_private_videos(&self) -> bool {
        self.roles.iter().any(|r| r == "private_side_viewer")
    }
}

pub struct Sso {
    secret: Vec<u8>,
    wp_origin: String,
    cookie_domain: Option<String>,
    revoked: Cache<String, ()>,
    users: Cache<(i64, bool), session::User>,
}

impl Sso {
    pub fn new(
        secret: impl Into<Vec<u8>>,
        wp_origin: impl Into<String>,
        cookie_domain: Option<String>,
    ) -> Self {
        Self {
            secret: secret.into(),
            wp_origin: wp_origin.into().trim_end_matches('/').to_owned(),
            cookie_domain: cookie_domain.filter(|d| !d.trim().is_empty()),
            revoked: Cache::builder()
                .max_capacity(10_000)
                .time_to_live(Duration::from_secs(14 * 86_400))
                .build(),
            users: Cache::builder()
                .max_capacity(4_096)
                .time_to_live(Duration::from_secs(60))
                .build(),
        }
    }

    pub(crate) fn verify_cookie(&self, raw: &str, now: i64) -> Option<Claims> {
        verify_cookie_with_secret(&self.secret, raw, now)
    }

    pub(crate) fn is_revoked(&self, sid: &str) -> bool {
        !sid.is_empty() && self.revoked.contains_key(sid)
    }

    pub(crate) async fn revoke_sid(&self, sid: &str) {
        if !sid.is_empty() {
            self.revoked.insert(sid.to_owned(), ()).await;
            self.users.invalidate_all();
        }
    }

    pub(crate) fn login_url(&self, origin: &str, next: &str) -> String {
        let return_url = absolute_return_url(origin, next);
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("apda_sso", "login")
            .append_pair("redirect_to", &return_url)
            .finish();
        format!("{}/?{query}", self.wp_origin)
    }

    pub(crate) fn logout_url(&self, origin: &str, next: &str) -> String {
        let return_url = absolute_return_url(origin, next);
        let ts = Utc::now().timestamp();
        let sig = sign_hex(&self.secret, &format!("logout|{ts}|{return_url}"));
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("apda_sso", "logout")
            .append_pair("ts", &ts.to_string())
            .append_pair("sig", &sig)
            .append_pair("redirect_to", &return_url)
            .finish();
        format!("{}/?{query}", self.wp_origin)
    }

    pub(crate) fn verify_revoke_sig(&self, ts: i64, sid: &str, sig_hex: &str, now: i64) -> bool {
        if sid.is_empty() || (now - ts).abs() > 180 {
            return false;
        }
        let Ok(sig_bytes) = hex::decode(sig_hex) else {
            return false;
        };
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.secret);
        let msg = format!("revoke|{ts}|{sid}");
        hmac::verify(&key, msg.as_bytes(), &sig_bytes).is_ok()
    }

    pub(crate) fn clear_cookie(&self, response: &mut Response, secure: bool) {
        let mut parts = vec![
            format!("{COOKIE_NAME}="),
            "Path=/".to_owned(),
            "Max-Age=0".to_owned(),
            "Expires=Thu, 01 Jan 1970 00:00:00 GMT".to_owned(),
            "HttpOnly".to_owned(),
            "SameSite=Lax".to_owned(),
        ];
        if let Some(domain) = &self.cookie_domain {
            parts.push(format!("Domain={domain}"));
        }
        if secure {
            parts.push("Secure".to_owned());
        }
        if let Ok(value) = HeaderValue::from_str(&parts.join("; ")) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }

    pub(crate) async fn resolve_user(
        &self,
        pool: &AnyPool,
        headers: &HeaderMap,
    ) -> Result<Option<session::User>, sqlx::Error> {
        let Some(raw) = session::cookie(headers, COOKIE_NAME) else {
            return Ok(None);
        };
        let Some(claims) = self.verify_cookie(raw, Utc::now().timestamp()) else {
            return Ok(None);
        };
        if self.is_revoked(&claims.sid) {
            return Ok(None);
        }
        let can_view = claims.can_view_private_videos();
        if let Some(cached) = self.users.get(&(claims.uid, can_view)).await {
            return Ok(Some(cached));
        }
        let Some(user) = lookup_or_provision_user(pool, &claims, can_view).await? else {
            return Ok(None);
        };
        self.users
            .insert((claims.uid, can_view), user.clone())
            .await;
        Ok(Some(user))
    }
}

pub fn install_global(sso: Arc<Sso>) {
    let _ = GLOBAL.set(sso);
}

pub(crate) fn global() -> Option<&'static Arc<Sso>> {
    GLOBAL.get()
}

pub(crate) fn session_key_for_sid(sid: &str) -> Option<String> {
    let clean: String = sid
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .take(29)
        .collect();
    if clean.len() < 8 {
        return None;
    }
    Some(format!("sso{clean}"))
}

pub(crate) fn global_session_key(headers: &HeaderMap) -> Option<String> {
    let sso = global()?;
    let raw = session::cookie(headers, COOKIE_NAME)?;
    let claims = sso.verify_cookie(raw, Utc::now().timestamp())?;
    if sso.is_revoked(&claims.sid) {
        return None;
    }
    session_key_for_sid(&claims.sid)
}

pub(crate) async fn resolve_global(
    pool: &AnyPool,
    headers: &HeaderMap,
) -> Result<Option<session::User>, sqlx::Error> {
    let Some(sso) = global() else {
        return Ok(None);
    };
    sso.resolve_user(pool, headers).await
}

pub(crate) fn login_redirect(sso: &Sso, origin: &str, next: &str) -> Response {
    let location = sso.login_url(origin, next);
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, location),
            (header::VARY, "Cookie".to_owned()),
            (
                header::CACHE_CONTROL,
                "max-age=0, no-cache, no-store, must-revalidate, private".to_owned(),
            ),
        ],
    )
        .into_response()
}

pub(crate) async fn logout_redirect(
    sso: &Sso,
    headers: &HeaderMap,
    origin: &str,
    next: &str,
) -> Response {
    if let Some(raw) = session::cookie(headers, COOKIE_NAME)
        && let Some(claims) = sso.verify_cookie(raw, Utc::now().timestamp())
    {
        sso.revoke_sid(&claims.sid).await;
    }
    let location = sso.logout_url(origin, next);
    let secure = origin.starts_with("https://");
    let mut response = (
        StatusCode::FOUND,
        [
            (header::LOCATION, location),
            (header::VARY, "Cookie".to_owned()),
            (
                header::CACHE_CONTROL,
                "max-age=0, no-cache, no-store, must-revalidate, private".to_owned(),
            ),
        ],
    )
        .into_response();
    login::set_cookie(&mut response, "sessionid", "", Some(0), secure, true);
    sso.clear_cookie(&mut response, secure);
    response
}

pub(crate) async fn revoke_endpoint(State(state): State<AppState>, request: Request) -> Response {
    let Some(sso) = state.sso.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(body) = to_bytes(request.into_body(), 16 * 1024).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let form = login::form_values(&body);
    let sid = form.get("sid").map(String::as_str).unwrap_or_default();
    let sig = form.get("sig").map(String::as_str).unwrap_or_default();
    let Ok(ts) = form
        .get("ts")
        .map(String::as_str)
        .unwrap_or_default()
        .parse::<i64>()
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !sso.verify_revoke_sig(ts, sid, sig, Utc::now().timestamp()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    sso.revoke_sid(sid).await;
    if let Some(sso_key) = session_key_for_sid(sid) {
        let _ = sqlx::query("DELETE FROM django_session WHERE session_key = $1")
            .bind(&sso_key)
            .execute(&state.pool)
            .await;
    }
    StatusCode::NO_CONTENT.into_response()
}

fn absolute_return_url(origin: &str, next: &str) -> String {
    let base = origin.trim_end_matches('/');
    let trimmed = next.trim();
    if trimmed.is_empty() {
        return format!("{base}/");
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return trimmed.to_owned();
    }
    if trimmed.starts_with('/') {
        return format!("{base}{trimmed}");
    }
    format!("{base}/{trimmed}")
}

fn sign_hex(secret: &[u8], msg: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    hex::encode(hmac::sign(&key, msg.as_bytes()).as_ref())
}

#[cfg(test)]
pub(crate) fn sign_cookie_with_secret(secret: &[u8], claims: &Claims) -> Option<String> {
    let json = serde_json::to_vec(claims).ok()?;
    let body = URL_SAFE_NO_PAD.encode(json);
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let sig = URL_SAFE_NO_PAD.encode(hmac::sign(&key, body.as_bytes()).as_ref());
    Some(format!("{body}.{sig}"))
}

pub(crate) fn verify_cookie_with_secret(secret: &[u8], raw: &str, now: i64) -> Option<Claims> {
    let (body, sig_b64) = raw.split_once('.')?;
    if body.is_empty() || sig_b64.is_empty() || sig_b64.contains('.') {
        return None;
    }
    let sig_bytes = URL_SAFE_NO_PAD.decode(sig_b64).ok()?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    hmac::verify(&key, body.as_bytes(), &sig_bytes).ok()?;
    let json_bytes = URL_SAFE_NO_PAD.decode(body).ok()?;
    let claims: Claims = serde_json::from_slice(&json_bytes).ok()?;
    if claims.v != 1 || claims.uid <= 0 || claims.exp <= now {
        return None;
    }
    Some(claims)
}

fn sanitize_username_base(claims: &Claims) -> String {
    let sources = [
        claims.login.as_str(),
        claims.first.as_str(),
        claims.email.as_str(),
    ];
    for src in sources {
        let ascii: String = src.nfkd().filter(char::is_ascii).collect();
        let filtered: String = ascii
            .split('@')
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|ch| {
                ch.is_ascii_alphanumeric() || ch.is_ascii_whitespace() || "_+.-".contains(*ch)
            })
            .collect::<String>()
            .to_ascii_lowercase();
        let candidate = filtered.split_whitespace().collect::<Vec<_>>().join("_");
        if !candidate.is_empty() {
            return candidate.chars().take(130).collect();
        }
    }
    format!("apda_{}", claims.uid)
}

async fn lookup_or_provision_user(
    pool: &AnyPool,
    claims: &Claims,
    can_view_private: bool,
) -> Result<Option<session::User>, sqlx::Error> {
    let uid_str = claims.uid.to_string();
    let existing = sqlx::query(
        "SELECT CAST(u.id AS BIGINT) AS id,
                CAST(CASE WHEN u.is_active THEN 1 ELSE 0 END AS BIGINT) AS active,
                CAST(CASE WHEN u.can_view_private_videos THEN 1 ELSE 0 END AS BIGINT) AS private_videos
         FROM socialaccount_socialaccount sa
         JOIN core_user u ON u.id = sa.user_id
         WHERE sa.provider = 'apdaonline' AND sa.uid = $1
         LIMIT 1",
    )
    .bind(&uid_str)
    .fetch_optional(pool)
    .await?;

    let user_id = if let Some(row) = existing {
        if row.try_get::<i64, _>("active")? == 0 {
            return Ok(None);
        }
        let id = row.try_get::<i64, _>("id")?;
        let current_private = row.try_get::<i64, _>("private_videos")? != 0;
        if current_private != can_view_private {
            sqlx::query("UPDATE core_user SET can_view_private_videos = $1 WHERE id = $2")
                .bind(can_view_private)
                .bind(id)
                .execute(pool)
                .await?;
        }
        id
    } else {
        provision_user(pool, claims, &uid_str, can_view_private).await?
    };

    Ok(session::active_user(pool, user_id).await?.map(|(u, _)| u))
}

async fn provision_user(
    pool: &AnyPool,
    claims: &Claims,
    uid_str: &str,
    can_view_private: bool,
) -> Result<i64, sqlx::Error> {
    let sqlite = pool.connect_options().database_url.scheme() == "sqlite";
    let mut tx = pool.begin().await?;

    // Re-check inside transaction in case of concurrent first-visit requests.
    if let Some(id) = sqlx::query_scalar::<_, i64>(
        "SELECT CAST(user_id AS BIGINT) FROM socialaccount_socialaccount
         WHERE provider = 'apdaonline' AND uid = $1 LIMIT 1",
    )
    .bind(uid_str)
    .fetch_optional(&mut *tx)
    .await?
    {
        tx.commit().await?;
        return Ok(id);
    }

    let base = sanitize_username_base(claims);
    let first: String = claims.first.chars().take(150).collect();
    let last: String = claims.last.chars().take(150).collect();
    let email: String = claims
        .email
        .trim()
        .to_ascii_lowercase()
        .chars()
        .take(254)
        .collect();

    let mut inserted_id = None;
    for attempt in 0u32..50 {
        let username = if attempt == 0 {
            base.clone()
        } else if attempt == 1 {
            format!("{base}_{}", claims.uid)
        } else {
            format!("{base}_{}_{attempt}", claims.uid)
        };
        let row = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_user (username, password, first_name, last_name, email,
                is_superuser, is_staff, is_active, date_joined, can_view_private_videos)
             VALUES ($1, '!', $2, $3, $4, FALSE, FALSE, TRUE, CURRENT_TIMESTAMP, $5)
             ON CONFLICT (username) DO NOTHING
             RETURNING CAST(id AS BIGINT)",
        )
        .bind(&username)
        .bind(&first)
        .bind(&last)
        .bind(&email)
        .bind(can_view_private)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(id) = row {
            inserted_id = Some(id);
            break;
        }
    }
    let user_id = inserted_id
        .ok_or_else(|| sqlx::Error::Protocol("Unable to allocate unique SSO username".into()))?;

    let extra_data = json!({
        "ID": uid_str,
        "user_login": claims.login,
        "user_email": email,
        "first_name": first,
        "last_name": last,
        "user_roles": claims.roles,
    })
    .to_string();

    let sa_query = if sqlite {
        "INSERT INTO socialaccount_socialaccount (provider, uid, last_login, date_joined, extra_data, user_id)
         VALUES ('apdaonline', $1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, $2, $3)"
    } else {
        "INSERT INTO socialaccount_socialaccount (provider, uid, last_login, date_joined, extra_data, user_id)
         VALUES ('apdaonline', $1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, CAST($2 AS JSONB), $3)"
    };
    sqlx::query(sa_query)
        .bind(uid_str)
        .bind(&extra_data)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

    if !email.is_empty() {
        let _ = sqlx::query(
            r#"INSERT INTO account_emailaddress (user_id, email, verified, "primary")
               VALUES ($1, $2, TRUE, TRUE)
               ON CONFLICT (email) DO NOTHING"#,
        )
        .bind(user_id)
        .bind(&email)
        .execute(&mut *tx)
        .await;
    }

    tx.commit().await?;
    Ok(user_id)
}

#[cfg(test)]
mod tests;
