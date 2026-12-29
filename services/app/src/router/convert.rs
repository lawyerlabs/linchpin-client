//! `POST /app/convert/api/files`: the body is one file, the answer is its text.
//!
//! The answer goes only to the request that sent the file. There is no address for a result, so no
//! other session can ask for one. The file name stays in the browser.

use super::{AppState, NOSNIFF, api_error, exact_origin, identity, media_type_is};
use crate::convert::{Converted, MAX_FILE_BYTES, Refusal};
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use std::time::Instant;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/app/convert/api/files", post(convert))
}

/// The session check of [`identity`], with an answer for a script instead of a page.
async fn signed_in(s: &AppState, headers: &HeaderMap) -> Result<String, Box<Response>> {
    let (status, code) = match identity(s, headers).await {
        Ok((_, user, _)) => return Ok(user),
        Err(refused) => match refused.status() {
            StatusCode::MISDIRECTED_REQUEST => return Err(refused),
            StatusCode::UNAUTHORIZED => (StatusCode::UNAUTHORIZED, "signed_out"),
            StatusCode::FORBIDDEN => (StatusCode::FORBIDDEN, "not_permitted"),
            _ => (StatusCode::SERVICE_UNAVAILABLE, "disconnected"),
        },
    };
    Err(Box::new(api_error(status, code)))
}

async fn convert(State(s): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    answer(&s, &headers, body).await.unwrap_or_else(|refused| *refused)
}

async fn answer(s: &AppState, headers: &HeaderMap, body: Body) -> Result<Response, Box<Response>> {
    let error = |status, code| Box::new(api_error(status, code));
    let user = signed_in(s, headers).await?;
    if !exact_origin(headers, &s.expected_hostname) {
        return Err(error(StatusCode::FORBIDDEN, "forbidden_origin"));
    }
    let Some(convert) = s.convert.clone() else { return Err(error(StatusCode::NOT_FOUND, "not_set_up")) };
    if !media_type_is(headers, "application/octet-stream") {
        return Err(error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type"));
    }
    let place = convert.place().ok_or_else(|| refused(Refusal::Busy))?;
    let Ok(file) = tokio::time::timeout(convert.upload_limit(), super::bounded(body, MAX_FILE_BYTES)).await else {
        return Err(error(StatusCode::REQUEST_TIMEOUT, "upload_timed_out"));
    };
    let started = Instant::now();
    let result = convert.run(&place, file?).await;
    // The only record of a conversion. It has no person, no file name and no text.
    log::info!("convert: {} in {} ms", outcome(&result), started.elapsed().as_millis());
    let converted = result.map_err(refused)?;
    // The person can sign out, or lose access, during the work.
    if signed_in(s, headers).await? != user {
        return Err(error(StatusCode::UNAUTHORIZED, "signed_out"));
    }
    Ok(([(header::CACHE_CONTROL, "no-store"), (NOSNIFF, "nosniff")], Json(converted)).into_response())
}

fn outcome(result: &Result<Converted, Refusal>) -> String {
    match result {
        Ok(done) => format!("{} pages={} complete={}", done.kind, done.pages.len(), done.complete),
        Err(refusal) => refusal.code().to_owned(),
    }
}

fn refused(refusal: Refusal) -> Box<Response> {
    let status = match refusal {
        Refusal::Busy => StatusCode::SERVICE_UNAVAILABLE,
        Refusal::TimedOut => StatusCode::GATEWAY_TIMEOUT,
        Refusal::Failed => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    Box::new(api_error(status, refusal.code()))
}
