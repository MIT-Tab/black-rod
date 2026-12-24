use std::{cell::RefCell, future::Future};

use axum::http::{Method, StatusCode};
use sentry::protocol::{Event, Exception};

tokio::task_local! {
    static CAUSE: RefCell<Option<Exception>>;
}

pub(crate) async fn with_cause<T>(request: impl Future<Output = T>) -> (T, Option<Exception>) {
    CAUSE
        .scope(RefCell::new(None), async {
            let response = request.await;
            (response, CAUSE.with(RefCell::take))
        })
        .await
}

/// Runs work that outlives its caller, passing any recorded cause back to it.
pub(crate) async fn detached<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
    let (result, found) = tokio::spawn(with_cause(work)).await?;
    let _ = CAUSE.try_with(|cause| {
        let mut cause = cause.borrow_mut();
        if cause.is_none() {
            *cause = found;
        }
    });
    Ok(result)
}

fn remember(kind: &str, detail: Option<String>) {
    // Capture classifications and the original call stack without values from a
    // database row, HTTP body, or template context.
    let _ = CAUSE.try_with(|cause| {
        let mut cause = cause.borrow_mut();
        if cause.is_none() {
            *cause = Some(Exception {
                ty: kind.to_owned(),
                value: detail,
                stacktrace: sentry::integrations::backtrace::current_stacktrace(),
                ..Default::default()
            });
        }
    });
}

pub(crate) fn remember_database(error: &sqlx::Error) {
    use sqlx::Error;
    let (name, code) = match error {
        Error::Database(error) => {
            let code = error.code().filter(|code| {
                !code.is_empty()
                    && code.len() <= 5
                    && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
            });
            ("DatabaseError", code.map(|code| code.into_owned()))
        }
        Error::RowNotFound => ("DatabaseRowNotFound", None),
        Error::PoolTimedOut => ("DatabasePoolTimeout", None),
        Error::PoolClosed => ("DatabasePoolClosed", None),
        Error::ColumnDecode { .. } | Error::Decode(_) => ("DatabaseDecodeError", None),
        Error::ColumnNotFound(_) | Error::ColumnIndexOutOfBounds { .. } => {
            ("DatabaseColumnError", None)
        }
        Error::Io(_) | Error::Tls(_) | Error::Protocol(_) => ("DatabaseConnectionError", None),
        _ => ("DatabaseQueryError", None),
    };
    remember(name, code);
}

pub(crate) fn remember_json(error: &serde_json::Error) {
    remember("JsonError", Some(format!("{:?}", error.classify())));
}

pub(crate) fn remember_template(kind: minijinja::ErrorKind) {
    remember("TemplateError", Some(format!("{kind:?}")));
}

pub(crate) fn event(
    route: &str,
    method: &Method,
    status: StatusCode,
    cause: Option<Exception>,
) -> Event<'static> {
    Event {
        level: sentry::Level::Error,
        transaction: Some(route.to_owned()),
        message: Some(format!("HTTP {} in {route}", status.as_u16())),
        tags: [
            ("http.method".to_owned(), method.to_string()),
            ("http.status_code".to_owned(), status.as_u16().to_string()),
        ]
        .into_iter()
        .collect(),
        exception: cause.into_iter().collect::<Vec<_>>().into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests;
