//! The apps in the menu that only some people can use. Each page needs the answer before it draws the menu.

use super::{AppState, draft, finance, host_ok};
use axum::{
    extract::{Request, State},
    middleware::Next,
    response::Response,
};

/// The apps that this person can use.
#[derive(Clone, Copy, Default)]
pub(super) struct Shown {
    pub draft: bool,
    pub finance: bool,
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
    // Files, API answers and the pages of these apps do not need the check. A dot marks a file, but not in the ID of a plugin.
    let plugin = path.starts_with("/app/plugins/") || path.starts_with("/app/admin/plugins/");
    let is_page = path.starts_with("/app")
        && (plugin || !path.contains('.'))
        && !path.contains("/api/")
        && !path.starts_with(draft::HOME)
        && !path.starts_with(finance::HOME);
    let shown = if is_page && host_ok(headers, &s.expected_hostname) {
        let (draft, finance) = tokio::join!(draft::shown_in_menu(&s, headers), finance::shown_in_menu(&s, headers));
        Shown { draft, finance }
    } else {
        Shown::default()
    };
    SHOWN.scope(shown, next.run(request)).await
}
