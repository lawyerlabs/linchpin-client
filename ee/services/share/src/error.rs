//! The error every handler returns: one share-v1 error code, sent as `{"error": code}`.

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use linchpin_share_workflow::wire::{ErrorBody, ErrorCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiError(pub ErrorCode);

impl From<ErrorCode> for ApiError {
    fn from(code: ErrorCode) -> Self {
        Self(code)
    }
}

/// Storage failures become `service_unavailable`. The log says only the SQLite result code:
/// error text can name a path or a value.
impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(code) => log::error!("storage error: {code:?}"),
            None => log::error!("storage error"),
        }
        Self(ErrorCode::ServiceUnavailable)
    }
}

/// Blob failures become `service_unavailable`. The log says only the error kind: a path holds
/// a share ID.
impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        log::error!("blob error: {:?}", e.kind());
        Self(ErrorCode::ServiceUnavailable)
    }
}

impl From<linchpin_share_workflow::Error> for ApiError {
    fn from(_: linchpin_share_workflow::Error) -> Self {
        Self(ErrorCode::InvalidRequest)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody { error: self.0, attempts_remaining: None };
        let status = StatusCode::from_u16(self.0.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let json = serde_json::to_vec(&body).unwrap_or_default();
        (status, [(header::CONTENT_TYPE, "application/json")], json).into_response()
    }
}

/// Test only: a failed step as text, so tests can use `?` instead of `unwrap`.
#[cfg(test)]
pub(crate) type Checked<T> = std::result::Result<T, String>;

/// Test only: turns a `Result` or `Option` into a [`Checked`] value.
#[cfg(test)]
pub(crate) trait Must<T> {
    fn must(self) -> Checked<T>;
}

#[cfg(test)]
impl<T, E: std::fmt::Debug> Must<T> for std::result::Result<T, E> {
    fn must(self) -> Checked<T> {
        self.map_err(|e| format!("{e:?}"))
    }
}

#[cfg(test)]
impl<T> Must<T> for Option<T> {
    fn must(self) -> Checked<T> {
        self.ok_or_else(|| "missing value".to_owned())
    }
}
