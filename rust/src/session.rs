mod signing;

use axum::{
    http::{HeaderMap, header},
    response::Response,
};
use chrono::{DateTime, Duration, Utc};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use sqlx::{Any, AnyConnection, AnyPool, Executor, Row};

use signing::decode_database_session;
pub(crate) use signing::{
    decode_signed, decode_timed, decode_timed_with_limits, encode_compressed, encode_signed, key,
};

const SESSION_SALT: &[u8] = b"django.contrib.sessions.SessionStoresigner";
const AUTH_SALT: &[u8] = b"django.contrib.auth.models.AbstractBaseUser.get_session_auth_hash";
const INLINE_SESSION_BYTES: usize = 1024;

#[derive(Clone, Serialize, Default)]
pub(crate) struct User {
    pub(crate) id: Option<i64>,
    pub(crate) username: String,
    pub(crate) display_name: String,
    pub(crate) avatar_initial: String,
    pub(crate) is_authenticated: bool,
    pub(crate) is_superuser: bool,
    pub(crate) is_staff: bool,
    pub(crate) is_school_admin: bool,
    pub(crate) has_exclusive_pre_access: bool,
    pub(crate) can_view_private_videos: bool,
    pub(crate) can_view_video: bool,
    /// Pending profile claims, counted for superusers, who review them.
    pub(crate) pending_claims: i64,
}

#[derive(Deserialize)]
struct DjangoSession {
    _auth_user_id: String,
    _auth_user_backend: String,
    _auth_user_hash: String,
}

async fn decode_session<T: serde::de::DeserializeOwned + Send + 'static>(
    data: String,
    secret: &[u8],
) -> Result<(String, Option<T>), sqlx::Error> {
    let decode = |data: String, secret: &[u8]| {
        let values = decode_database_session(&data, secret, SESSION_SALT)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        (data, values)
    };
    // Keep large authenticated database payloads off the async worker without imposing
    // the payload limit used for cookies and signed form fields.
    if data.len() > INLINE_SESSION_BYTES {
        let secret = secret.to_vec();
        return tokio::task::spawn_blocking(move || decode(data, &secret))
            .await
            .map_err(|error| sqlx::Error::Protocol(error.to_string()));
    }
    Ok(decode(data, secret))
}

pub(crate) fn cookie<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|cookie| cookie.split(';'))
        .filter_map(|field| field.trim().split_once('='))
        .filter(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim().trim_matches('"'))
        .next_back()
}

pub(crate) fn session_id(headers: &HeaderMap) -> Option<&str> {
    cookie(headers, "sessionid").filter(|value| {
        (8..=40).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

pub(crate) fn random_token(
    alphabet: &[u8],
    count: usize,
) -> Result<String, ring::error::Unspecified> {
    let rng = SystemRandom::new();
    let mut token = String::with_capacity(count);
    let max = 256 - 256 % alphabet.len();
    let mut random = [0; 64];
    while token.len() < count {
        rng.fill(&mut random)?;
        for byte in random {
            let byte = usize::from(byte);
            if byte < max {
                token.push(char::from(alphabet[byte % alphabet.len()]));
                if token.len() == count {
                    break;
                }
            }
        }
    }
    Ok(token)
}

fn encode_session(serialized: &str, secret: &[u8]) -> Result<String, sqlx::Error> {
    encode_compressed(&crate::django_json::ascii(serialized), secret, SESSION_SALT)
        .map_err(|error| sqlx::Error::Protocol(error.to_string()))
}

type SessionValues = std::collections::BTreeMap<String, Box<RawValue>>;

fn session_expiry(values: &SessionValues, now: DateTime<Utc>) -> (DateTime<Utc>, Option<u32>) {
    let policy = values
        .get("_session_expiry")
        .and_then(|value| serde_json::from_str::<Value>(value.get()).ok())
        .unwrap_or(Value::Null);
    let duration = policy.as_i64();
    let deadline = policy
        .as_str()
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.to_utc())
        .or_else(|| {
            duration
                .filter(|seconds| *seconds != 0)
                .and_then(Duration::try_seconds)
                .and_then(|duration| now.checked_add_signed(duration))
        })
        .unwrap_or_else(|| now + Duration::seconds(i64::from(crate::login::SESSION_AGE)));
    let age = (duration != Some(0)).then(|| {
        let seconds = deadline.signed_duration_since(now).num_seconds();
        seconds.clamp(0, i64::from(u32::MAX)) as u32
    });
    (deadline, age)
}

async fn encode_values(values: &SessionValues, secret: &[u8]) -> Result<String, sqlx::Error> {
    let serialized =
        serde_json::to_string(values).map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    if serialized.len() > INLINE_SESSION_BYTES {
        let secret = secret.to_vec();
        return tokio::task::spawn_blocking(move || encode_session(&serialized, &secret))
            .await
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    }
    encode_session(&serialized, secret)
}

pub(crate) struct RefreshedSession {
    id: String,
    age: Option<u32>,
    sso_backed: bool,
}

impl RefreshedSession {
    pub(crate) fn set_cookie(self, response: &mut Response, secure: bool) {
        let headers = response.headers_mut();
        if !headers.get_all(header::VARY).iter().any(|value| {
            value.to_str().is_ok_and(|value| {
                value.split(',').any(|name| {
                    let name = name.trim();
                    name == "*" || name.eq_ignore_ascii_case("cookie")
                })
            })
        }) {
            headers.append(header::VARY, header::HeaderValue::from_static("Cookie"));
        }
        if !self.sso_backed {
            crate::login::set_cookie(response, "sessionid", &self.id, self.age, secure, true);
        }
    }
}

pub(crate) struct StoredSession {
    pub(crate) values: SessionValues,
    id: String,
    original: String,
    sso_backed: bool,
}

impl StoredSession {
    pub(crate) async fn read(
        pool: &AnyPool,
        headers: &HeaderMap,
        secret: &[u8],
    ) -> Result<Option<Self>, sqlx::Error> {
        Self::read_with_sso_key(
            pool,
            headers,
            secret,
            crate::sso::global_session_key(headers),
        )
        .await
    }

    pub(crate) async fn read_with_sso_key(
        pool: &AnyPool,
        headers: &HeaderMap,
        secret: &[u8],
        sso_key: Option<String>,
    ) -> Result<Option<Self>, sqlx::Error> {
        if let Some(session) = Self::read_from(pool, headers, secret, false).await? {
            return Ok(Some(session));
        }
        let Some(sso_key) = sso_key else {
            return Ok(None);
        };
        let original = sqlx::query_scalar::<_, String>(
            "SELECT session_data FROM django_session WHERE session_key=$1 AND expire_date>CURRENT_TIMESTAMP",
        )
        .bind(&sso_key)
        .fetch_optional(pool)
        .await?;
        if let Some(original) = original {
            let (original, values) = decode_session(original, secret).await?;
            if let Some(values) = values {
                return Ok(Some(Self {
                    id: sso_key,
                    values,
                    original,
                    sso_backed: true,
                }));
            }
        }
        Ok(Some(Self {
            id: sso_key,
            values: SessionValues::new(),
            original: String::new(),
            sso_backed: true,
        }))
    }

    async fn read_from<'a>(
        db: impl Executor<'a, Database = Any>,
        headers: &HeaderMap,
        secret: &[u8],
        lock: bool,
    ) -> Result<Option<Self>, sqlx::Error> {
        let Some(id) = session_id(headers) else {
            return Ok(None);
        };
        let query = if lock {
            "SELECT session_data FROM django_session WHERE session_key=$1 AND expire_date>CURRENT_TIMESTAMP FOR UPDATE"
        } else {
            "SELECT session_data FROM django_session WHERE session_key=$1 AND expire_date>CURRENT_TIMESTAMP"
        };
        let original = sqlx::query_scalar::<_, String>(query)
            .bind(id)
            .fetch_optional(db)
            .await?;
        let Some(original) = original else {
            return Ok(None);
        };
        let (original, values) = decode_session(original, secret).await?;
        Ok(values.map(|values| Self {
            id: id.to_owned(),
            values,
            original,
            sso_backed: false,
        }))
    }

    pub(crate) fn string(&self, key: &str) -> Option<String> {
        serde_json::from_str(self.values.get(key)?.get()).ok()
    }

    pub(crate) fn remove(&mut self, key: &str) {
        self.values.remove(key);
    }

    pub(crate) fn set_string(&mut self, key: &str, value: &str) -> Result<(), sqlx::Error> {
        let value = serde_json::value::to_raw_value(value)
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
        self.values.insert(key.to_owned(), value);
        Ok(())
    }

    pub(crate) async fn rotate_password(
        mut self,
        conn: &mut AnyConnection,
        secret: &[u8],
        password_hash: &str,
    ) -> Result<(String, Option<u32>), sqlx::Error> {
        let id = random_token(b"abcdefghijklmnopqrstuvwxyz0123456789", 32)
            .map_err(|_| sqlx::Error::Protocol("Unable to generate a session key".into()))?;
        let digest = hmac::sign(&key(AUTH_SALT, secret), password_hash.as_bytes());
        let auth = serde_json::value::to_raw_value(&hex::encode(digest))
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
        self.values.insert("_auth_user_hash".to_owned(), auth);
        let (deadline, age) = session_expiry(&self.values, Utc::now());
        let sqlite = conn.backend_name() == "SQLite";
        let expiry = if sqlite {
            deadline.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
        } else {
            deadline.to_rfc3339()
        };
        let data = encode_values(&self.values, secret).await?;
        let query = if sqlite {
            "UPDATE django_session SET session_key=$1,session_data=$2,expire_date=$3
             WHERE session_key=$4 AND session_data=$5 AND expire_date>CURRENT_TIMESTAMP"
        } else {
            "UPDATE django_session SET session_key=$1,session_data=$2,expire_date=CAST($3 AS TIMESTAMPTZ)
             WHERE session_key=$4 AND session_data=$5 AND expire_date>CURRENT_TIMESTAMP"
        };
        let changed = sqlx::query(query)
            .bind(&id)
            .bind(data)
            .bind(expiry)
            .bind(self.id)
            .bind(self.original)
            .execute(conn)
            .await?;
        if changed.rows_affected() != 1 {
            return Err(sqlx::Error::RowNotFound);
        }
        Ok((id, age))
    }

    pub(crate) async fn refresh(
        self,
        pool: &AnyPool,
        secret: &[u8],
    ) -> Result<Option<RefreshedSession>, sqlx::Error> {
        self.refresh_on(&mut *pool.acquire().await?, secret).await
    }

    pub(crate) async fn refresh_on(
        self,
        conn: &mut AnyConnection,
        secret: &[u8],
    ) -> Result<Option<RefreshedSession>, sqlx::Error> {
        let (deadline, age) = session_expiry(&self.values, Utc::now());
        let cookie = if self.values.is_empty() {
            RefreshedSession {
                id: String::new(),
                age: Some(0),
                sso_backed: self.sso_backed,
            }
        } else {
            RefreshedSession {
                id: self.id.clone(),
                age,
                sso_backed: self.sso_backed,
            }
        };
        let updated = encode_values(&self.values, secret).await?;
        let sqlite = conn.backend_name() == "SQLite";
        let expiry = if sqlite {
            deadline.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
        } else {
            deadline.to_rfc3339()
        };
        if self.sso_backed && self.original.is_empty() {
            sqlx::query(
                "DELETE FROM django_session WHERE session_key=$1 AND expire_date<=CURRENT_TIMESTAMP",
            )
            .bind(&self.id)
            .execute(&mut *conn)
            .await?;
            let insert = if sqlite {
                "INSERT OR IGNORE INTO django_session (session_key, session_data, expire_date) VALUES ($1, $2, $3)"
            } else {
                "INSERT INTO django_session (session_key, session_data, expire_date) VALUES ($1, $2, CAST($3 AS TIMESTAMPTZ)) ON CONFLICT (session_key) DO NOTHING"
            };
            let result = sqlx::query(insert)
                .bind(self.id)
                .bind(updated)
                .bind(expiry)
                .execute(conn)
                .await?;
            return Ok((result.rows_affected() == 1).then_some(cookie));
        }
        let query = if sqlite {
            "UPDATE django_session SET session_data=$1,expire_date=$4
             WHERE session_key=$2 AND session_data=$3 AND expire_date>CURRENT_TIMESTAMP"
        } else {
            "UPDATE django_session SET session_data=$1,expire_date=CAST($4 AS TIMESTAMPTZ)
             WHERE session_key=$2 AND session_data=$3 AND expire_date>CURRENT_TIMESTAMP"
        };
        let result = sqlx::query(query)
            .bind(updated)
            .bind(self.id)
            .bind(self.original)
            .bind(expiry)
            .execute(conn)
            .await?;
        Ok((result.rows_affected() == 1).then_some(cookie))
    }
}

pub(crate) async fn create_anonymous(
    pool: &AnyPool,
    secret: &[u8],
    payload: &Value,
) -> Result<String, sqlx::Error> {
    let id = random_token(b"abcdefghijklmnopqrstuvwxyz0123456789", 32)
        .map_err(|_| sqlx::Error::Protocol("Unable to generate a session key".into()))?;
    let mut expiry = (Utc::now() + Duration::days(30))
        .format("%Y-%m-%d %H:%M:%S%.6f")
        .to_string();
    let query = if pool.connect_options().database_url.scheme() == "sqlite" {
        "INSERT INTO django_session (session_key, session_data, expire_date) VALUES ($1, $2, $3)"
    } else {
        expiry.push_str("+00");
        "INSERT INTO django_session (session_key, session_data, expire_date) VALUES ($1, $2, CAST($3 AS TIMESTAMPTZ))"
    };
    sqlx::query(query)
        .bind(&id)
        .bind(encode_session(&payload.to_string(), secret)?)
        .bind(expiry)
        .execute(pool)
        .await?;
    Ok(id)
}

pub(crate) async fn oauth_start(
    pool: &AnyPool,
    headers: &HeaderMap,
    secret: &[u8],
    state_id: &str,
    next: &str,
    remember: bool,
) -> Result<Option<RefreshedSession>, sqlx::Error> {
    if let Some(session) = StoredSession::read(pool, headers, secret).await? {
        return stash_oauth(session, pool, secret, state_id, next, Some(remember)).await;
    }
    let value = json!({
        "socialaccount_states": {(state_id): [{"process": "login", "next": next, "data": {"results_remember": remember}}, Utc::now().timestamp()]},
        "apda_remember_login": remember,
    });
    let id = create_anonymous(pool, secret, &value).await?;
    Ok(Some(RefreshedSession {
        id,
        age: Some(crate::login::SESSION_AGE),
        sso_backed: false,
    }))
}

pub(crate) async fn oauth_connect(
    pool: &AnyPool,
    headers: &HeaderMap,
    secret: &[u8],
    state_id: &str,
    next: &str,
) -> Result<Option<RefreshedSession>, sqlx::Error> {
    let Some(session) = StoredSession::read(pool, headers, secret).await? else {
        return Ok(None);
    };
    stash_oauth(session, pool, secret, state_id, next, None).await
}

async fn stash_oauth(
    mut session: StoredSession,
    pool: &AnyPool,
    secret: &[u8],
    state_id: &str,
    next: &str,
    remember: Option<bool>,
) -> Result<Option<RefreshedSession>, sqlx::Error> {
    let process = if let Some(remember) = remember {
        let value = serde_json::value::to_raw_value(&remember)
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
        session
            .values
            .insert("apda_remember_login".to_owned(), value);
        "login"
    } else {
        "connect"
    };
    let mut states: serde_json::Map<String, Value> = session
        .values
        .get("socialaccount_states")
        .and_then(|states| serde_json::from_str(states.get()).ok())
        .unwrap_or_default();
    let now = Utc::now().timestamp() as f64;
    states.retain(|_, state| state[1].as_f64().is_some_and(|time| now - time <= 600.0));
    if states.len() >= 10
        && let Some(oldest) = states
            .iter()
            .min_by(|(_, a), (_, b)| {
                a[1].as_f64()
                    .unwrap_or_default()
                    .total_cmp(&b[1].as_f64().unwrap_or_default())
            })
            .map(|(key, _)| key.clone())
    {
        states.remove(&oldest);
    }
    let data = remember.map_or_else(
        || json!({}),
        |remember| json!({"results_remember": remember}),
    );
    states.insert(
        state_id.to_owned(),
        json!([{"process":process,"next":next,"data":data},now]),
    );
    let state = serde_json::value::to_raw_value(&states)
        .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    session
        .values
        .insert("socialaccount_states".to_owned(), state);
    session.refresh(pool, secret).await
}

pub(crate) struct OAuthContext {
    pub(crate) next: String,
    pub(crate) remember: bool,
    pub(crate) connect: bool,
}

pub(crate) async fn consume_oauth(
    pool: &AnyPool,
    headers: &HeaderMap,
    secret: &[u8],
    state_id: &str,
) -> Result<Option<(OAuthContext, RefreshedSession)>, sqlx::Error> {
    let Some(mut session) = StoredSession::read(pool, headers, secret).await? else {
        return Ok(None);
    };
    let Some(mut states) = session
        .values
        .get("socialaccount_states")
        .and_then(|states| {
            serde_json::from_str::<serde_json::Map<String, Value>>(states.get()).ok()
        })
    else {
        return Ok(None);
    };
    let state = states.remove(state_id);
    let Some(state) = state else {
        return Ok(None);
    };
    let Some(stashed_at) = state[1].as_f64() else {
        return Ok(None);
    };
    if Utc::now().timestamp() as f64 - stashed_at > 600.0 {
        return Ok(None);
    }
    let connect = match state[0]["process"].as_str() {
        Some("connect") => true,
        None | Some("login") => false,
        _ => return Ok(None),
    };
    let remaining = serde_json::value::to_raw_value(&states)
        .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    session
        .values
        .insert("socialaccount_states".to_owned(), remaining);
    let remember = state[0]["data"]["results_remember"]
        .as_bool()
        .or_else(|| {
            session
                .values
                .get("apda_remember_login")
                .and_then(|value| serde_json::from_str::<bool>(value.get()).ok())
        })
        .unwrap_or(true);
    let Some(refreshed) = session.refresh(pool, secret).await? else {
        return Ok(None);
    };
    let next = state[0]["next"].as_str().unwrap_or_default().to_owned();
    Ok(Some((
        OAuthContext {
            next,
            remember,
            connect,
        },
        refreshed,
    )))
}

pub(crate) async fn create(
    pool: &AnyPool,
    headers: &HeaderMap,
    secret: &[u8],
    id: i64,
    password_hash: &str,
    remember: bool,
    backend: &str,
) -> Result<String, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let current = sqlx::query("UPDATE core_user SET last_login = CURRENT_TIMESTAMP WHERE id = $1 AND is_active AND password = $2")
        .bind(id).bind(password_hash).execute(&mut *tx).await?;
    if current.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound);
    }
    let sqlite = tx.backend_name() == "SQLite";
    let mut old = StoredSession::read_from(&mut *tx, headers, secret, !sqlite).await?;
    let user_id = id.to_string();
    let auth_key = key(AUTH_SALT, secret);
    let keep_key = old.as_ref().is_some_and(|session| {
        session.string("_auth_user_id").as_deref() == Some(&user_id)
            && session
                .string("_auth_user_hash")
                .and_then(|hash| hex::decode(hash).ok())
                .is_some_and(|hash| {
                    hmac::verify(&auth_key, password_hash.as_bytes(), &hash).is_ok()
                })
    });
    let mut values = old
        .as_mut()
        .filter(|session| keep_key || !session.values.contains_key("_auth_user_id"))
        .map(|session| std::mem::take(&mut session.values))
        .unwrap_or_default();
    values.remove("apda_remember_login");
    values.remove("socialaccount_sociallogin");
    let session_key = if let Some(previous) = old.as_ref().filter(|_| keep_key) {
        previous.id.clone()
    } else {
        random_token(b"abcdefghijklmnopqrstuvwxyz0123456789", 32)
            .map_err(|_| sqlx::Error::Protocol("Unable to generate a session key".into()))?
    };
    let fields = [
        ("_auth_user_id", json!(user_id)),
        ("_auth_user_backend", json!(backend)),
        (
            "_auth_user_hash",
            json!(hex::encode(hmac::sign(&auth_key, password_hash.as_bytes()))),
        ),
        (
            "_session_expiry",
            json!(if remember {
                crate::login::SESSION_AGE
            } else {
                0
            }),
        ),
    ];
    for (field, value) in fields {
        let raw = serde_json::value::to_raw_value(&value)
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
        values.insert(field.to_owned(), raw);
    }
    let now = Utc::now();
    let session_data = encode_values(&values, secret).await?;
    let mut expiry = (now + Duration::days(30))
        .format("%Y-%m-%d %H:%M:%S%.6f")
        .to_string();
    if !sqlite {
        expiry.push_str("+00");
    }
    let query = if sqlite {
        "INSERT INTO django_session (session_key, session_data, expire_date) VALUES ($1, $2, $3)"
    } else {
        "INSERT INTO django_session (session_key, session_data, expire_date) VALUES ($1, $2, CAST($3 AS TIMESTAMPTZ))"
    };
    if let Some(previous) = old {
        let changed =
            sqlx::query("DELETE FROM django_session WHERE session_key=$1 AND session_data=$2")
                .bind(previous.id)
                .bind(previous.original)
                .execute(&mut *tx)
                .await?;
        if changed.rows_affected() != 1 {
            return Err(sqlx::Error::RowNotFound);
        }
    }
    sqlx::query(query)
        .bind(&session_key)
        .bind(session_data)
        .bind(expiry)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(session_key)
}

pub(crate) async fn delete(pool: &AnyPool, headers: &HeaderMap) -> Result<(), sqlx::Error> {
    if let Some(id) = session_id(headers) {
        sqlx::query("DELETE FROM django_session WHERE session_key = $1")
            .bind(id)
            .execute(pool)
            .await?;
    }
    if let Some(sso_key) = crate::sso::global_session_key(headers) {
        sqlx::query("DELETE FROM django_session WHERE session_key = $1")
            .bind(sso_key)
            .execute(pool)
            .await?;
    }
    Ok(())
}

pub(crate) async fn user(
    pool: &AnyPool,
    headers: &HeaderMap,
    secret: Option<&[u8]>,
) -> Result<User, sqlx::Error> {
    if let Some(sso_user) = crate::sso::resolve_global(pool, headers).await? {
        return Ok(sso_user);
    }
    let (Some(secret), Some(session_id)) = (secret, session_id(headers)) else {
        return Ok(User::default());
    };
    let Some(session_data): Option<String> = sqlx::query_scalar(
        "
        SELECT session_data FROM django_session
        WHERE session_key = $1 AND expire_date > CURRENT_TIMESTAMP
    ",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await?
    else {
        return Ok(User::default());
    };
    let (_, Some(session)) = decode_session::<DjangoSession>(session_data, secret).await? else {
        return Ok(User::default());
    };
    if !matches!(
        session._auth_user_backend.as_str(),
        "django.contrib.auth.backends.ModelBackend"
            | "allauth.account.auth_backends.AuthenticationBackend"
    ) {
        return Ok(User::default());
    }
    let (Ok(user_id), Ok(auth_hash)) = (
        session._auth_user_id.parse::<i64>(),
        hex::decode(session._auth_user_hash),
    ) else {
        return Ok(User::default());
    };
    let Some((user, password_hash)) = active_user(pool, user_id).await? else {
        return Ok(User::default());
    };
    if hmac::verify(
        &key(AUTH_SALT, secret),
        password_hash.as_bytes(),
        &auth_hash,
    )
    .is_err()
    {
        return Ok(User::default());
    }
    Ok(user)
}

pub(crate) async fn active_user(
    pool: &AnyPool,
    user_id: i64,
) -> Result<Option<(User, String)>, sqlx::Error> {
    let Some(row) = sqlx::query(
        "
        SELECT u.password,
               u.username,
               u.first_name,
               u.last_name,
               CAST(CASE WHEN u.is_superuser THEN 1 ELSE 0 END AS BIGINT) AS superuser,
               CAST(CASE WHEN u.is_staff THEN 1 ELSE 0 END AS BIGINT) AS staff,
               CAST(CASE WHEN EXISTS (
                   SELECT 1 FROM core_schooladmin a WHERE a.user_id = u.id
               ) THEN 1 ELSE 0 END AS BIGINT) AS school_admin,
               CAST(CASE WHEN u.is_superuser OR EXISTS (
                   SELECT 1 FROM auth_permission p
                   JOIN django_content_type ct ON ct.id = p.content_type_id
                   WHERE ct.app_label = 'core' AND p.codename = 'exclusive_pre_access'
                     AND (
                        EXISTS (SELECT 1 FROM core_user_user_permissions up
                                WHERE up.user_id = u.id AND up.permission_id = p.id)
                        OR EXISTS (SELECT 1 FROM core_user_groups ug JOIN auth_group_permissions gp
                                   ON gp.group_id = ug.group_id
                                   WHERE ug.user_id = u.id AND gp.permission_id = p.id)
                     )
               ) THEN 1 ELSE 0 END AS BIGINT) AS exclusive_pre_access,
               CAST(CASE WHEN u.is_superuser OR EXISTS (
                   SELECT 1 FROM auth_permission p
                   JOIN django_content_type ct ON ct.id = p.content_type_id
                   WHERE ct.app_label = 'core' AND p.codename = 'view_video'
                     AND (
                        EXISTS (SELECT 1 FROM core_user_user_permissions up
                                WHERE up.user_id = u.id AND up.permission_id = p.id)
                        OR EXISTS (SELECT 1 FROM core_user_groups ug JOIN auth_group_permissions gp
                                   ON gp.group_id = ug.group_id
                                   WHERE ug.user_id = u.id AND gp.permission_id = p.id)
                     )
               ) THEN 1 ELSE 0 END AS BIGINT) AS view_video,
               CAST(CASE WHEN u.can_view_private_videos THEN 1 ELSE 0 END AS BIGINT) AS private_videos,
               CAST(CASE WHEN u.is_superuser THEN (
                   SELECT COUNT(*) FROM core_claimdebaterrequest c WHERE c.status = 'pending'
               ) ELSE 0 END AS BIGINT) AS pending_claims
        FROM core_user u WHERE u.id = $1 AND u.is_active
    ",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    let username: String = row.try_get("username")?;
    let first_name: String = row.try_get("first_name").unwrap_or_default();
    let last_name: String = row.try_get("last_name").unwrap_or_default();
    let full_name = format!("{} {}", first_name.trim(), last_name.trim())
        .trim()
        .to_owned();
    let display_name = if full_name.is_empty() {
        username.clone()
    } else {
        full_name
    };
    let avatar_initial = display_name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "A".to_owned());
    let user = User {
        id: Some(user_id),
        username,
        display_name,
        avatar_initial,
        is_authenticated: true,
        is_superuser: row.try_get::<i64, _>("superuser")? != 0,
        is_staff: row.try_get::<i64, _>("staff")? != 0,
        is_school_admin: row.try_get::<i64, _>("school_admin")? != 0,
        has_exclusive_pre_access: row.try_get::<i64, _>("exclusive_pre_access")? != 0,
        can_view_private_videos: row.try_get::<i64, _>("private_videos")? != 0,
        can_view_video: row.try_get::<i64, _>("view_video")? != 0,
        pending_claims: row.try_get("pending_claims")?,
    };
    Ok(Some((user, row.try_get("password")?)))
}

pub(crate) async fn has_permission(
    pool: &AnyPool,
    user: &User,
    code: &str,
) -> Result<bool, sqlx::Error> {
    if user.is_superuser {
        return Ok(true);
    }
    let Some(id) = user.id else { return Ok(false) };
    let (app, code) = code.split_once('.').unwrap_or(("core", code));
    let result = sqlx::query_scalar::<_, i64>("
        SELECT CAST(CASE WHEN EXISTS (
            SELECT 1 FROM auth_permission p JOIN django_content_type ct ON ct.id = p.content_type_id
            WHERE ct.app_label = $3 AND p.codename = $2 AND (
                EXISTS (SELECT 1 FROM core_user_user_permissions up WHERE up.user_id = $1 AND up.permission_id = p.id)
                OR EXISTS (SELECT 1 FROM core_user_groups ug JOIN auth_group_permissions gp ON gp.group_id = ug.group_id
                           WHERE ug.user_id = $1 AND gp.permission_id = p.id)
            )
        ) THEN 1 ELSE 0 END AS BIGINT)
    ").bind(id).bind(code).bind(app).fetch_one(pool).await?;
    Ok(result != 0)
}

#[cfg(test)]
mod tests;
