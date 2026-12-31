//! The apps in the menu that only some people can use. Each page needs the answer before it draws the menu.

use super::{AppState, app_service, draft, host_ok};
use crate::app_service::{FINANCE, TIME};
use axum::{
    extract::{Request, State},
    http::HeaderMap,
    middleware::Next,
    response::Response,
};

/// The apps that this person can use.
#[derive(Clone, Copy, Default)]
pub(super) struct Shown {
    pub draft: bool,
    pub finance: bool,
    pub time: bool,
}

impl Shown {
    /// `here`: the address of the page. Its own app is not asked and stays `false`, because the page finds that itself.
    pub async fn read(s: &AppState, headers: &HeaderMap, here: &str) -> Self {
        let served = async |home: &str, service| !here.starts_with(home) && app_service::shown_in_menu(service, headers).await;
        let draft = async { !here.starts_with(draft::HOME) && draft::shown_in_menu(s, headers).await };
        let (draft, finance, time) = tokio::join!(draft, served(FINANCE.home, &s.finance), served(TIME.home, &s.time));
        Self { draft, finance, time }
    }
}

tokio::task_local! {
    static SHOWN: Shown;
}

/// Set by [`find`] for each page. Without it, the menu shows none of these apps.
pub(super) fn shown() -> Shown {
    SHOWN.try_with(|shown| *shown).unwrap_or_default()
}

/// Finds which apps the person can use, before a page draws the menu.
pub(super) async fn find(State(s): State<AppState>, request: Request, next: Next) -> Response {
    let (path, headers) = (request.uri().path(), request.headers());
    // Files, API answers and the pages of a served app do not need the check. A dot marks a file, but not in the ID of a plugin.
    let plugin = path.starts_with("/app/plugins/") || path.starts_with("/app/admin/plugins/");
    let is_page = path.starts_with("/app")
        && (plugin || !path.contains('.'))
        && !path.contains("/api/")
        && !app_service::SERVED.iter().any(|(app, _)| path.starts_with(app.home));
    let shown = if is_page && host_ok(headers, &s.expected_hostname) { Shown::read(&s, headers, path).await } else { Shown::default() };
    SHOWN.scope(shown, next.run(request)).await
}
