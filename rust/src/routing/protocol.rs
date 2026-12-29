use std::sync::LazyLock;

use axum::{
    extract::{OriginalUri, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};

use crate::{AppState, agent, drf, is_django_integer, json_error, private_api, web};

pub(super) async fn read_options() -> impl IntoResponse {
    [
        (header::ALLOW, "GET, HEAD, OPTIONS"),
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CONTENT_LENGTH, "0"),
    ]
}

fn numeric_path_segment(value: &str) -> bool {
    percent_encoding::percent_decode_str(value)
        .decode_utf8()
        .is_ok_and(|value| is_django_integer(&value))
}

pub(crate) fn public_api_path(path: &str) -> bool {
    matches!(
        path,
        "/api/schools/"
            | "/api/schools/all/"
            | "/api/schedule/"
            | "/api/oty-guide/"
            | "/api/standings/"
            | "/api/standings/replay/"
            | "/api/standings/through-date/"
    ) || path
        .strip_prefix("/api/debaters/")
        .and_then(|tail| tail.strip_suffix('/'))
        .is_some_and(numeric_path_segment)
        || [
            "/api/schools/",
            "/api/teams/",
            "/api/tournaments/",
            "/api/debaters/",
        ]
        .into_iter()
        .any(|prefix| {
            path.strip_prefix(prefix)
                .and_then(|tail| tail.strip_suffix("/detail/"))
                .is_some_and(numeric_path_segment)
        })
}

pub(crate) fn protected_api_path(path: &str) -> bool {
    if matches!(
        path,
        "/api/private/forum-profiles/" | "/api/private/debater-emails/"
    ) {
        return true;
    }
    let Some(tail) = path.strip_prefix("/api/agent/v1/") else {
        return false;
    };
    let mut segments = tail.split('/');
    match (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) {
        (Some(""), None, None, None, None)
        | (Some("guide" | "batches"), Some(""), None, None, None) => true,
        (Some("records"), Some(resource), Some(""), None, None) => !resource.is_empty(),
        (Some("records"), Some(resource), Some(id), Some(""), None) => {
            !resource.is_empty() && is_django_integer(id)
        }
        (Some("batches"), Some(id), Some(""), None, None)
        | (Some("batches"), Some(id), Some("undo"), Some(""), None) => is_django_integer(id),
        _ => false,
    }
}

fn normalized_public_uri(uri: &Uri) -> Option<Uri> {
    let path = uri.path();
    if !path.contains('%') {
        return None;
    }
    let target = uri.path_and_query()?.as_str();
    let decoded = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    format!("{decoded}{}", &target[path.len()..]).parse().ok()
}

pub(super) async fn api_protocol(
    State(state): State<AppState>,
    mut request: Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path();
    let public = public_api_path(path);
    let private = matches!(
        path,
        "/api/private/forum-profiles/" | "/api/private/debater-emails/"
    ) || path.starts_with("/api/agent/v1/");
    if !public && !private {
        return next.run(request).await;
    }
    let head = *request.method() == Method::HEAD;
    let format = url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .filter(|(name, _)| name == "format")
        .map(|(_, value)| value.into_owned())
        .last();
    let browse = format
        .as_deref()
        .is_none_or(|format| matches!(format, "" | "json" | "api"))
        && drf::wants_html(request.headers(), format.as_deref());
    let canonical_uri = if public {
        normalized_public_uri(request.uri())
    } else {
        None
    };
    let view = browse.then(|| {
        (
            canonical_uri
                .as_ref()
                .unwrap_or_else(|| request.uri())
                .clone(),
            request.method().clone(),
            request.headers().clone(),
        )
    });
    let mut indent = 0;
    let mut suitable = false;
    for media in request
        .headers()
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
    {
        let mut parts = media.split(';');
        let media = parts.next().unwrap_or_default().trim();
        let json = drf::matches_media(media, drf::JSON_MEDIA);
        let html = drf::matches_media(media, drf::HTML_MEDIA);
        suitable |= match format.as_deref() {
            Some("json") => json,
            Some("api") => html,
            _ => json || html,
        };
        if json {
            indent = parts
                .filter_map(|part| part.trim().split_once('='))
                .filter(|(key, _)| key.trim().eq_ignore_ascii_case("indent"))
                .filter_map(|(_, value)| value.trim().trim_matches('"').parse::<u8>().ok())
                .map(|width| width.min(8))
                .next()
                .unwrap_or(indent);
        }
    }
    let error = if format
        .as_deref()
        .is_some_and(|format| !matches!(format, "" | "json" | "api"))
    {
        Some((StatusCode::NOT_FOUND, "Not found."))
    } else if !suitable && request.headers().contains_key(header::ACCEPT) {
        Some((
            StatusCode::NOT_ACCEPTABLE,
            "Could not satisfy the request Accept header.",
        ))
    } else {
        None
    };
    let rejection = error.map(|(status, detail)| {
        if private {
            if path.starts_with("/api/agent/v1/") {
                agent::negotiation_failure(path, status, detail)
            } else {
                private_api::negotiation_failure(path, status, detail)
            }
        } else {
            negotiation_error(status, detail)
        }
    });
    // Axum's implicit HEAD handler strips the body before the API renderers can negotiate it.
    if head {
        *request.method_mut() = Method::GET;
    }
    let response = if let Some(response) = rejection {
        response
    } else if public {
        match drf::public_user(&state, &mut request).await {
            Err(response) => response,
            Ok(user)
                if matches!(
                    *request.method(),
                    Method::GET | Method::HEAD | Method::OPTIONS
                ) =>
            {
                request.extensions_mut().insert(user);
                if let Some(uri) = canonical_uri {
                    request.extensions_mut().insert(OriginalUri(uri));
                }
                next.run(request).await
            }
            Ok(_) => json_error(
                StatusCode::METHOD_NOT_ALLOWED,
                &format!("Method \"{}\" not allowed.", request.method()),
            ),
        }
    } else {
        next.run(request).await
    };
    let response = if let Some((uri, method, headers)) = view {
        drf::response(&state, &uri, &method, &headers, response).await
    } else {
        indent_json(response, indent).await
    };
    if head {
        let (mut parts, body) = response.into_parts();
        use axum::body::HttpBody;
        if !parts.headers.contains_key(header::CONTENT_LENGTH)
            && !matches!(
                parts.status,
                StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED
            )
            && let Some(size) = body.size_hint().exact()
            && let Ok(length) = HeaderValue::from_str(&size.to_string())
        {
            parts.headers.insert(header::CONTENT_LENGTH, length);
        }
        Response::from_parts(parts, axum::body::Body::empty())
    } else {
        response
    }
}

async fn indent_json(response: Response, indent: u8) -> Response {
    if indent == 0
        || response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_none_or(|value| value != "application/json")
    {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return Response::from_parts(parts, bytes.into()),
    };
    let mut output = Vec::new();
    let spacing = [b' '; 8];
    let formatter = serde_json::ser::PrettyFormatter::with_indent(&spacing[..usize::from(indent)]);
    let mut serializer = serde_json::Serializer::with_formatter(&mut output, formatter);
    if serde::Serialize::serialize(&value, &mut serializer).is_err() {
        return Response::from_parts(parts, bytes.into());
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, output.into())
}

pub(super) async fn validate_host(
    State(state): State<AppState>,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    if !state.host_allowed(request.headers()) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    next.run(request).await
}

pub(super) async fn report_server_errors(
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .cloned();
    if !sentry::Hub::current()
        .client()
        .is_some_and(|client| client.is_enabled())
    {
        return next.run(request).await;
    }
    let method = request.method().clone();
    let (response, cause) = crate::diagnostics::with_cause(next.run(request)).await;
    let status = response.status();
    if status.is_server_error() {
        let route = route
            .as_ref()
            .map_or("Unmatched route", |route| route.as_str());
        sentry::capture_event(crate::diagnostics::event(route, &method, status, cause));
    }
    response
}

pub(crate) fn protect_private_response(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("max-age=0, no-cache, no-store, must-revalidate, private"),
    );
    let varies_by_cookie = headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|value| value.trim().eq_ignore_ascii_case("cookie"));
    if !varies_by_cookie {
        headers.append(header::VARY, HeaderValue::from_static("Cookie"));
    }
}

pub(super) async fn private_responses(request: Request, next: axum::middleware::Next) -> Response {
    let mut response = next.run(request).await;
    protect_private_response(response.headers_mut());
    response
}

pub(super) async fn security_headers(request: Request, next: axum::middleware::Next) -> Response {
    let path = request.uri().path();
    let head = *request.method() == Method::HEAD;
    let may_embed = path == "/core/widgets/recent-results/";
    let summernote =
        path.starts_with("/summernote/editor/") || path == "/summernote/upload_attachment/";
    let mut response = next.run(request).await;
    if !response.headers().contains_key(header::CONTENT_TYPE) {
        let template = match response.status() {
            StatusCode::BAD_REQUEST => Some("400.html"),
            StatusCode::FORBIDDEN => Some("403.html"),
            StatusCode::NOT_FOUND => Some("404.html"),
            StatusCode::INTERNAL_SERVER_ERROR => Some("500.html"),
            _ => None,
        };
        if let Some(template) = template
            && let Ok(page) = web::render(template, minijinja::context! {})
        {
            let headers = response.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            headers.remove(header::CONTENT_LENGTH);
            if !head {
                *response.body_mut() = axum::body::Body::from(page);
            }
        }
    }
    let redirect = response.status() == StatusCode::MOVED_PERMANENTLY;
    let embeddable_response = may_embed && response.status().is_success();
    let headers = response.headers_mut();
    let same_origin = summernote
        && headers
            .get(header::X_FRAME_OPTIONS)
            .is_some_and(|value| value == "SAMEORIGIN");
    if !redirect && !embeddable_response && !same_origin {
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("same-origin"));
    headers.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

static SLASH_ROUTES: LazyLock<regex::RegexSet> = LazyLock::new(|| {
    regex::RegexSet::new(include_str!("../../schema/slash_routes.txt").lines())
        .expect("Django append-slash route patterns")
});

pub(super) fn normalize_path(mut request: Request) -> Request {
    static ESCAPE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"%([0-9A-Fa-f]{2})").expect("URI escape"));
    let uri = request.uri();
    if !uri.path().contains('%') {
        return request;
    }
    let path = ESCAPE.replace_all(uri.path(), |matched: &regex::Captures<'_>| {
        let byte = u8::from_str_radix(&matched[1], 16).expect("matched hex escape");
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            char::from(byte).to_string()
        } else {
            matched[0].to_owned()
        }
    });
    if path != uri.path() {
        let target = match uri.query() {
            Some(query) => format!("{path}?{query}"),
            None => path.into_owned(),
        };
        if let Ok(target) = target.parse() {
            let mut parts = uri.clone().into_parts();
            parts.path_and_query = Some(target);
            if let Ok(normalized) = Uri::from_parts(parts) {
                *request.uri_mut() = normalized;
                request.extensions_mut().remove::<OriginalUri>();
            }
        }
    }
    request
}

pub(super) async fn append_slash(OriginalUri(uri): OriginalUri) -> Response {
    missing_route(&uri)
}

pub(crate) fn missing_route(uri: &Uri) -> Response {
    let path = uri.path();
    if path.ends_with('/') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let decoded = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    if path != "/admin" && !SLASH_ROUTES.is_match(&format!("{decoded}/")) {
        return StatusCode::NOT_FOUND.into_response();
    }
    slash_redirect(uri)
}

pub(crate) fn slash_redirect(uri: &Uri) -> Response {
    let mut location = uri.path().to_owned();
    location.push('/');
    if let Some(query) = uri.query() {
        location.push('?');
        location.push_str(query);
    }
    (
        StatusCode::MOVED_PERMANENTLY,
        [
            (header::LOCATION, location),
            (header::CONTENT_TYPE, "text/html; charset=utf-8".into()),
        ],
    )
        .into_response()
}

fn negotiation_error(status: StatusCode, detail: &str) -> Response {
    let mut response = json_error(status, detail);
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    response
}

pub(crate) fn limit(raw: &str) -> Option<i64> {
    let value = url::form_urlencoded::parse(raw.as_bytes())
        .filter(|(name, _)| name == "limit")
        .map(|(_, value)| value)
        .last()?;
    let value = value.trim();
    let value = value.strip_prefix('+').unwrap_or(value);
    let mut digits = 0;
    let mut limit = 0;
    let mut previous_digit = false;
    for ch in value.chars() {
        if ch == '_' && previous_digit {
            previous_digit = false;
            continue;
        }
        let digit = crate::decimal_digit(ch)?;
        digits += 1;
        limit = (limit * 10 + digit).min(200);
        previous_digit = true;
    }
    (previous_digit && digits <= 4300 && limit > 0).then_some(limit)
}

pub(crate) fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|token| {
            let mut parts = token.split(';').map(str::trim);
            let Some(encoding) = parts.next() else {
                return false;
            };
            if !encoding.eq_ignore_ascii_case("gzip") {
                return false;
            }
            !parts.any(|param| {
                param
                    .strip_prefix("q=")
                    .or_else(|| param.strip_prefix("Q="))
                    .and_then(|q| q.trim().parse::<f32>().ok())
                    .is_some_and(|q| q <= 0.0)
            })
        })
}

fn cacheable_public_html_path(path: &str) -> bool {
    if matches!(
        path,
        "/core/debaters/"
            | "/core/schools/"
            | "/core/teams/"
            | "/core/tournaments/"
            | "/core/videos/"
            | "/core/motions/"
            | "/core/resources/"
            | "/core/toty"
            | "/core/soty"
            | "/core/noty"
            | "/core/coty"
            | "/core/dino-judges/"
            | "/core/dino-tos/"
            | "/core/schedules/"
            | "/DOTY"
            | "/stats/"
            | "/games/"
    ) {
        return true;
    }
    for prefix in [
        "/core/debaters/",
        "/core/schools/",
        "/core/teams/",
        "/core/tournaments/",
        "/core/videos/",
        "/core/motions/",
        "/core/resources/",
    ] {
        if let Some(rest) = path.strip_prefix(prefix)
            && !rest.is_empty()
            && !rest.contains('/')
            && numeric_path_segment(rest)
        {
            return true;
        }
    }
    if let Some(rest) = path
        .strip_prefix("/core/videos/tags/")
        .or_else(|| path.strip_prefix("/core/resources/tags/"))
        && !rest.is_empty()
        && !rest.contains('/')
    {
        return true;
    }
    false
}

/// Signing in or out and playing the grid write sessions, sign-in times and
/// grid scores. No cached public page shows any of them.
fn changes_only_the_player(path: &str) -> bool {
    matches!(path, "/auth/login/" | "/auth/logout/" | "/admin/logout/")
        || path.starts_with("/immaculate-grid/")
}

fn compressible_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| {
            let ct = ct.to_ascii_lowercase();
            ct.starts_with("text/")
                || ct.starts_with("application/javascript")
                || ct.starts_with("application/json")
                || ct.starts_with("application/xml")
                || ct.starts_with("image/svg+xml")
        })
}

fn append_vary_accept_encoding(headers: &mut HeaderMap) {
    let existing: Vec<String> = headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect();
    if existing
        .iter()
        .any(|v| v.eq_ignore_ascii_case("accept-encoding"))
    {
        return;
    }
    let merged = if existing.is_empty() {
        "Accept-Encoding".to_owned()
    } else {
        format!("{}, Accept-Encoding", existing.join(", "))
    };
    if let Ok(value) = HeaderValue::from_str(&merged) {
        headers.insert(header::VARY, value);
    }
}

pub(super) async fn static_cache_headers(
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path().to_owned();
    let mut response = next.run(request).await;
    if response.status() == StatusCode::OK {
        let immutable =
            path.starts_with("/webpack_bundles/") || path.starts_with("/static/webpack_bundles/");
        let value = if immutable {
            HeaderValue::from_static("public, max-age=31536000, immutable")
        } else {
            HeaderValue::from_static("public, max-age=14400, stale-while-revalidate=86400")
        };
        response.headers_mut().insert(header::CACHE_CONTROL, value);
    }
    response
}

pub(super) async fn public_page_cache(
    State(state): State<AppState>,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let method = request.method().clone();
    // A race click only changes a private game, never the public results it links.
    if method == Method::POST && request.uri().path().starts_with(crate::link_race::LOBBY) {
        return next.run(request).await;
    }
    if matches!(
        method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) {
        let private = changes_only_the_player(request.uri().path());
        let response = next.run(request).await;
        if !private && !response.status().is_client_error() && !response.status().is_server_error()
        {
            state.invalidate_page_html();
        }
        return response;
    }
    if method != Method::GET || state.cache_lifetime.is_zero() {
        return next.run(request).await;
    }
    let path = request.uri().path();
    let headers = request.headers();
    let anonymous = crate::session::cookie(headers, "sessionid").is_none()
        && crate::session::cookie(headers, "messages").is_none()
        && !headers.contains_key(header::AUTHORIZATION);
    let wants_json = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|accept| accept.contains("application/json"));
    if !anonymous || wants_json || !cacheable_public_html_path(path) {
        return next.run(request).await;
    }
    let page_request = crate::PageRequest::new(headers);
    let uri_key = request
        .uri()
        .path_and_query()
        .map_or_else(|| path.to_owned(), |pq| pq.as_str().to_owned());
    let profiles = if path.starts_with("/core/debaters/")
        || matches!(path, "/stats/" | "/core/dino-judges/" | "/core/dino-tos/")
    {
        Some(crate::search::generation(&state).await)
    } else {
        None
    };
    let key = (
        state.page_html_generation(),
        profiles,
        uri_key,
        state.bundles(),
    );
    if let Some(cached) = state.page_html.get(&key).await {
        return cached.to_response(&page_request, crate::CacheStatus::Hit);
    }
    // Moka runs one initializer per key. Only share responses that passed all
    // cache checks. A rejected response belongs solely to the originating request.
    let mut pending = Some(request);
    let mut private = None;
    let mut original_headers = None;
    let cached = state
        .page_html
        .optionally_get_with(key, async {
            let response = next.clone().run(pending.take().unwrap()).await;
            match cacheable_html(response).await {
                Ok((cached, headers)) => {
                    original_headers = Some(headers);
                    Some(cached)
                }
                Err(response) => {
                    private = Some(response);
                    None
                }
            }
        })
        .await;
    let Some(cached) = cached else {
        return match private {
            Some(response) => response,
            None => next.run(pending.unwrap()).await,
        };
    };
    let Some(headers) = original_headers else {
        return cached.to_response(&page_request, crate::CacheStatus::Hit);
    };
    let mut out = cached.to_response(&page_request, crate::CacheStatus::Miss);
    // Preserve any non-conflicting headers set by inner layers.
    for (name, value) in &headers {
        if !matches!(
            *name,
            header::CONTENT_TYPE
                | header::CONTENT_LENGTH
                | header::CONTENT_ENCODING
                | header::CACHE_CONTROL
                | header::VARY
        ) {
            out.headers_mut().entry(name).or_insert(value.clone());
        }
    }
    out
}

async fn cacheable_html(
    response: Response,
) -> Result<(std::sync::Arc<crate::CachedHtml>, HeaderMap), Response> {
    let is_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.starts_with("text/html"));
    let has_private_cache = response
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|cc| cc.contains("no-store") || cc.contains("private"));
    let can_store = response.status() == StatusCode::OK
        && is_html
        && !has_private_cache
        && !response.headers().contains_key(header::SET_COOKIE)
        && !response.headers().contains_key(header::CONTENT_ENCODING);
    if !can_store {
        return Err(response);
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 2 * 1024 * 1024).await else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
    };
    let cached = std::sync::Arc::new(crate::CachedHtml::new(bytes));
    Ok((cached, parts.headers))
}

pub(super) async fn compression_and_timing(
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let started = std::time::Instant::now();
    let wants_gzip = *request.method() != Method::HEAD && accepts_gzip(request.headers());
    let mut response = next.run(request).await;
    let cache_status = response.extensions().get::<crate::CacheStatus>().copied();

    if wants_gzip
        && response.status() == StatusCode::OK
        && !response.headers().contains_key(header::CONTENT_ENCODING)
        && compressible_content_type(response.headers())
    {
        let (mut parts, body) = response.into_parts();
        if let Ok(bytes) = axum::body::to_bytes(body, 4 * 1024 * 1024).await {
            if bytes.len() >= 1024
                && let Some(compressed) = match parts.extensions.get::<crate::cache::CachedBody>() {
                    // Negotiation can replace JSON with HTML or indented JSON.
                    Some(cached) if cached.bytes == bytes => cached.gzip(),
                    _ => crate::gzip_bytes(&bytes),
                }
            {
                parts
                    .headers
                    .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                parts.headers.remove(header::CONTENT_LENGTH);
                append_vary_accept_encoding(&mut parts.headers);
                response = Response::from_parts(parts, axum::body::Body::from(compressed));
            } else {
                response = Response::from_parts(parts, axum::body::Body::from(bytes));
            }
        } else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }

    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let timing = match cache_status {
        Some(crate::CacheStatus::Hit) => format!("app;dur={elapsed_ms:.2}, cache;desc=\"hit\""),
        Some(crate::CacheStatus::Miss) => format!("app;dur={elapsed_ms:.2}, cache;desc=\"miss\""),
        None => format!("app;dur={elapsed_ms:.2}"),
    };
    if let Ok(value) = HeaderValue::from_str(&timing) {
        response
            .headers_mut()
            .insert(header::HeaderName::from_static("server-timing"), value);
    }
    response
}

#[cfg(test)]
mod tests;
