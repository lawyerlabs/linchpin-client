//! The Sent page: reads Share's own-shares answer and shows each share in plain words. Share never
//! receives file names or messages, so a row has only dates, size and state. No share id, link or
//! key is ever part of a label.

use super::icons::{Icon, Tone, counted_heading, icon, state_html};
use super::sign::lists::problem;
use super::{AppState, Shell, gate, html_escape, navigation, page, session_tag, share_delete, share_list, signed_out, time_html};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use linchpin_share_workflow::strict_json;
use linchpin_share_workflow::wire::{MAX_SHARE_LIST_BYTES, ShareList, ShareState, ShareSummary, size_label};

/// One Sent row: every string is HTML that is ready to show. The flags are text, so the page never relies on
/// colour.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    id: String,
    /// When the share was made. It names the share.
    shared: String,
    size: String,
    /// The finished status label.
    state: String,
    expires: String,
    flags: Vec<&'static str>,
    opens: Vec<String>,
}

/// A parsed Sent list: the rows to show and how many older shares the server left out.
#[derive(Debug, Clone, PartialEq, Eq)]
struct List {
    rows: Vec<Row>,
    omitted: usize,
}

/// Parses Share's list answer. A body that does not match the contract is `None`; the page then
/// asks the person to try again.
fn parse(body: &[u8]) -> Option<List> {
    let list: ShareList = strict_json::from_slice(body).ok()?;
    list.validate().ok()?;
    Some(List { rows: list.shares.iter().map(row).collect(), omitted: list.omitted })
}

/// The note for older shares the server left out, so an empty list is never mistaken for none.
fn omitted_note(omitted: usize) -> String {
    if omitted == 1 { "1 older share not shown.".to_owned() } else { format!("{omitted} older shares not shown.") }
}

fn row(s: &ShareSummary) -> Row {
    let mut flags = Vec::new();
    if s.has_password {
        flags.push("Password");
    }
    if s.read_once {
        flags.push("Opens once");
    }
    Row {
        id: s.share_id.clone(),
        shared: time(&s.created_at.to_string()),
        size: size_label(s.total_size),
        state: state_label(s.state),
        expires: format!("Expires {}", time(&s.expires_at.to_string())),
        flags,
        opens: s.opens.iter().map(|o| format!("{} · {}", time(&o.at.to_string()), if o.completed { "completed" } else { "not completed" })).collect(),
    }
}

/// The state in plain words. `Uploading` is not yet available to the recipient.
fn state_label(state: ShareState) -> String {
    let (words, which, tone) = match state {
        ShareState::Uploading => ("Still uploading", Icon::Clock, Tone::Plain),
        ShareState::Ready => ("Ready to open", Icon::Check, Tone::Good),
        ShareState::Claimed => ("Opened by the recipient", Icon::Check, Tone::Info),
        ShareState::Consumed => ("Opened and used up", Icon::Check, Tone::Info),
        ShareState::Locked => ("Locked", Icon::Cross, Tone::Bad),
        ShareState::Expired => ("Expired", Icon::Calendar, Tone::Bad),
    };
    state_html(words, which, tone)
}

/// The `<time>` element for the wire form `2026-12-17T10:00:00Z`.
fn time(wire: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(wire).map_or_else(|_| "unavailable".to_owned(), |at| time_html(at.timestamp()))
}

const SENT: &str = "/app/share/sent";

/// The person's own shares, through the same proxy route the browser module's API uses.
async fn own_shares(s: &AppState, headers: &HeaderMap) -> Result<List, Box<Response>> {
    let reply = share_list(State(s.clone()), headers.clone()).await;
    let status = reply.status();
    if status != StatusCode::OK && status != StatusCode::NOT_FOUND {
        return Err(Box::new(reply));
    }
    let unreadable = || Box::new(StatusCode::BAD_GATEWAY.into_response());
    let body = axum::body::to_bytes(reply.into_body(), MAX_SHARE_LIST_BYTES).await.map_err(|_| unreadable())?;
    if status == StatusCode::NOT_FOUND {
        // Share makes a person's sender at their first publication. Until then its list answers `not_available`.
        let code = serde_json::from_slice::<serde_json::Value>(&body).ok();
        let never_published = code.is_some_and(|code| code["error"] == "not_available");
        return if never_published { Ok(List { rows: vec![], omitted: 0 }) } else { Err(Box::new(status.into_response())) };
    }
    parse(&body).ok_or_else(unreadable)
}

pub(super) async fn list(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let (status, body) = match own_shares(&s, &headers).await {
        Ok(list) => (StatusCode::OK, list_html(&list)),
        Err(r) => match problem(&r, "Sent") {
            Some(shown) => shown,
            None => return signed_out(),
        },
    };
    navigation(page(status, "Sent", SENT, &shell, &body), &headers, &session_tag(&token))
}

fn list_html(list: &List) -> String {
    const PRIVATE: &str = "<p>Linchpin cannot read the file names or messages in a share, so this list shows dates and sizes.</p>";
    if list.rows.is_empty() && list.omitted == 0 {
        return format!("<h1>Sent</h1>{PRIVATE}<p>No sent shares yet.</p>");
    }
    let total = list.rows.len();
    let mut out = counted_heading("Sent", &total.to_string(), &format!("Number of shares: {total}."));
    out.push_str(PRIVATE);
    if list.omitted > 0 {
        out.push_str(&format!("<p>{}</p>", omitted_note(list.omitted)));
    }
    let lines = |lines: &mut dyn Iterator<Item = String>| lines.map(|line| format!("<div>{line}</div>")).collect::<String>();
    let rows: String = list
        .rows
        .iter()
        .enumerate()
        .map(|(n, row)| {
            format!(
                "<tr><th scope=\"row\"><span id=\"share-{n}\">{shared}</span><div>{size}</div><div class=\"narrow\">{expires}{flags}</div></th><td>{state}{opens}</td><td class=\"wide\">{expires}{flags}</td>\
                 <td><a href=\"{SENT}/{id}/delete\" id=\"delete-{n}\" class=\"row-action\" data-delete aria-labelledby=\"delete-{n} share-{n}\">{bin}Delete</a></td></tr>",
                shared = row.shared,
                size = html_escape(&row.size),
                state = row.state,
                opens = lines(&mut row.opens.iter().map(|open| format!("Opened {open}"))),
                expires = row.expires,
                flags = lines(&mut row.flags.iter().map(|flag| (*flag).to_owned())),
                id = html_escape(&row.id),
                bin = icon(Icon::Bin),
            )
        })
        .collect();
    out.push_str(&format!(
        "<div class=\"table-scroll\" role=\"region\" aria-labelledby=\"list-h\" tabindex=\"0\"><table class=\"list-table\"><thead><tr>\
         <th scope=\"col\">Shared</th><th scope=\"col\">State</th><th scope=\"col\" class=\"wide\">Link</th><th scope=\"col\">Delete</th></tr></thead><tbody>{rows}</tbody></table></div>"
    ));
    out
}

/// Asks before a share is deleted, because its link stops working.
pub(super) async fn delete_confirm(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let found = own_shares(&s, &headers)
        .await
        .and_then(|list| list.rows.into_iter().find(|row| row.id == id).ok_or_else(|| Box::new(StatusCode::NOT_FOUND.into_response())));
    let (status, body) = match found {
        Ok(row) => (
            StatusCode::OK,
            format!(
                "<h1>Delete share</h1><p>Delete the share from <strong>{}</strong> ({})? The link will stop working.</p>\
                 <form method=\"post\" action=\"{SENT}/{}/delete\"><p><button type=\"submit\">Delete share</button> <a href=\"{SENT}\">Keep share</a></p></form>",
                row.shared,
                html_escape(&row.size),
                html_escape(&row.id),
            ),
        ),
        Err(r) => match problem(&r, "Delete share") {
            Some(shown) => shown,
            None => return signed_out(),
        },
    };
    navigation(page(status, "Delete share", SENT, &shell, &body), &headers, &session_tag(&token))
}

pub(super) async fn delete(State(s): State<AppState>, id: Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = gate(&s, &headers).await {
        return *r;
    }
    // The proxy route checks this site's exact origin and the id.
    let reply = share_delete(State(s.clone()), id, headers).await;
    if reply.status() == StatusCode::NO_CONTENT {
        return Redirect::to(SENT).into_response();
    }
    let Some((status, body)) = problem(&reply, "Delete share") else { return signed_out() };
    let body = format!("{body}<p>The delete was not confirmed. <a href=\"{SENT}\">Check Sent</a> before you try again.</p>");
    page(status, "Delete share", SENT, &Shell::read(&s).await, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "AAAAAAAAAAAAAAAAAAAAAA";

    fn body(state: &str, opens: &str) -> String {
        format!(
            r#"{{"shares":[{{"share_id":"{ID}","created_at":"2026-12-17T10:00:00Z","expires_at":"2026-12-24T10:00:00Z","read_once":true,"has_password":true,"total_size":2500,"state":"{state}","opens":[{opens}]}}]}}"#
        )
    }

    /// The words of a status label, which come after its icon.
    fn words(label: &str) -> &str {
        label.strip_suffix("</span>").and_then(|label| label.rsplit('>').next()).unwrap_or_default()
    }

    #[test]
    fn state_words_cover_every_state_and_none_is_a_debug_string() {
        for s in [ShareState::Uploading, ShareState::Ready, ShareState::Claimed, ShareState::Consumed, ShareState::Locked, ShareState::Expired] {
            let label = state_label(s);
            let w = words(&label);
            assert!(!w.is_empty() && !w.contains('_') && w.chars().next().is_some_and(char::is_uppercase), "{w}");
        }
    }

    #[test]
    fn a_row_has_a_human_label_and_no_raw_id() -> Result<(), &'static str> {
        let list = parse(body("ready", "").as_bytes()).ok_or("valid list")?;
        let row = &list.rows[0];
        assert_eq!(row.shared, "<time datetime=\"2026-12-17T10:00:00Z\" data-local>2026-12-17 10:00 UTC</time>");
        assert_eq!(row.size, "3 KB");
        assert_eq!(row.id, ID);
        assert_eq!(words(&row.state), "Ready to open");
        assert!(row.expires.contains("2026-12-24"));
        assert_eq!(row.flags, ["Password", "Opens once"]);
        Ok(())
    }

    #[test]
    fn opens_show_time_and_completion_without_ip() -> Result<(), &'static str> {
        let opens = r#"{"at":"2026-12-17T11:30:00Z","ip":"203.0.113.9","completed":false}"#;
        let list = parse(body("claimed", opens).as_bytes()).ok_or("valid list")?;
        assert_eq!(list.rows[0].opens, ["<time datetime=\"2026-12-17T11:30:00Z\" data-local>2026-12-17 11:30 UTC</time> · not completed"]);
        assert!(!list.rows[0].opens.iter().any(|o| o.contains("203.0.113.9")));
        Ok(())
    }

    /// The old body form has no `omitted` field; it means nothing was left out.
    #[test]
    fn a_body_without_omitted_means_nothing_was_left_out() -> Result<(), &'static str> {
        let list = parse(body("ready", "").as_bytes()).ok_or("valid list")?;
        assert_eq!(list.omitted, 0);
        Ok(())
    }

    #[test]
    fn a_body_carries_the_count_of_older_shares_left_out() -> Result<(), &'static str> {
        let text = body("ready", "");
        let with = format!("{},\"omitted\":4}}", text.strip_suffix('}').ok_or("body ends in }")?);
        let list = parse(with.as_bytes()).ok_or("valid list")?;
        assert_eq!(list.omitted, 4);
        assert_eq!(list.rows.len(), 1, "the rows are unaffected");
        Ok(())
    }

    #[test]
    fn the_omission_note_counts_what_was_left_out() {
        assert_eq!(omitted_note(1), "1 older share not shown.");
        assert_eq!(omitted_note(7), "7 older shares not shown.");
    }

    #[test]
    fn a_body_outside_the_contract_is_refused() {
        assert!(parse(br#"{"shares":[{"share_id":"short"}]}"#).is_none());
        assert!(parse(b"not json").is_none());
    }
}
