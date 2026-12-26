//! Server-rendered lists of a person's saved drafts and filed records. They work without
//! JavaScript. The filter text can hold a client name, so it travels in a form body, never a URL.
use super::super::{AppState, Shell, exact_origin, gate, html_escape, navigation, page, session_tag, signed_out, time_html};
use super::{Access, Fault, check_id, delete_filed, failure, record_error, record_store, store_error};
use crate::sign_drafts::SubmissionStatus;
use axum::{
    Form,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use chrono::{DateTime, Utc};
use linchpin_auth_client::admission::{Phase, SignOperation};
use serde::Deserialize;

const DRAFTS: &str = "/app/sign/drafts";
const RECORDS: &str = "/app/sign/records";

#[derive(Default, Deserialize)]
#[serde(default)]
pub(in crate::router) struct Filter {
    q: String,
    sort: String,
}

/// One list row. `cells` is finished HTML for every column after the title.
pub(in crate::router) struct Row {
    title: String,
    href: Option<String>,
    at: Option<DateTime<Utc>>,
    cells: String,
}

pub(in crate::router) struct List {
    path: &'static str,
    pub(in crate::router) heading: &'static str,
    /// The items in plain words, such as "drafts".
    items: &'static str,
    empty: &'static str,
    columns: &'static [&'static str],
}

pub(in crate::router) const DRAFT_LIST: List =
    List { path: DRAFTS, heading: "Drafts", items: "drafts", empty: "No saved drafts yet.", columns: &["Title", "State", "Saved"] };
pub(in crate::router) const RECORD_LIST: List = List {
    path: RECORDS,
    heading: "Filed records",
    items: "filed records",
    empty: "No filed records yet.",
    columns: &["Title", "Filed", "Document", "Delete"],
};

pub(in crate::router) async fn drafts(State(s): State<AppState>, headers: HeaderMap) -> Response {
    show(&s, &headers, &DRAFT_LIST, Filter::default(), draft_rows).await
}

pub(in crate::router) async fn drafts_filtered(State(s): State<AppState>, headers: HeaderMap, Form(filter): Form<Filter>) -> Response {
    filtered(&s, &headers, &DRAFT_LIST, filter, draft_rows).await
}

pub(in crate::router) async fn records(State(s): State<AppState>, headers: HeaderMap) -> Response {
    show(&s, &headers, &RECORD_LIST, Filter::default(), record_rows).await
}

pub(in crate::router) async fn records_filtered(State(s): State<AppState>, headers: HeaderMap, Form(filter): Form<Filter>) -> Response {
    filtered(&s, &headers, &RECORD_LIST, filter, record_rows).await
}

async fn filtered(s: &AppState, headers: &HeaderMap, list: &'static List, filter: Filter, rows: fn(&Access) -> Result<Vec<Row>, Fault>) -> Response {
    if !exact_origin(headers, &s.expected_hostname) {
        return *failure(StatusCode::FORBIDDEN, "forbidden_origin");
    }
    show(s, headers, list, filter, rows).await
}

async fn show(s: &AppState, headers: &HeaderMap, list: &'static List, filter: Filter, rows: fn(&Access) -> Result<Vec<Row>, Fault>) -> Response {
    let (token, _) = match gate(s, headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(s).await.signed_in(&token);
    let (status, body) = match blocking(s, headers, false, rows).await {
        Ok(rows) => (StatusCode::OK, list_html(list, rows, &filter)),
        Err(r) => match problem(&r, list.heading) {
            Some(shown) => shown,
            None => return signed_out(),
        },
    };
    navigation(page(status, list.heading, list.path, &shell, &body), headers, &session_tag(&token))
}

pub(in crate::router) async fn blocking<T: Send + 'static>(
    s: &AppState,
    headers: &HeaderMap,
    write: bool,
    f: impl FnOnce(&Access) -> Result<T, Fault> + Send + 'static,
) -> Result<T, Fault> {
    let access = Access::open(s, headers, write).await?;
    tokio::task::spawn_blocking(move || f(&access)).await.unwrap_or_else(|_| Err(failure(StatusCode::SERVICE_UNAVAILABLE, "disconnected")))
}

/// The page body for a refused request; `None` when the session ended.
pub(in crate::router) fn problem(response: &Response, heading: &str) -> Option<(StatusCode, String)> {
    let status = response.status();
    let message = match status {
        StatusCode::UNAUTHORIZED => return None,
        StatusCode::FORBIDDEN => "You do not have access to this page.",
        StatusCode::NOT_FOUND => "This was not found, or it is not set up on this server.",
        _ => "This page is unavailable. Reconnect and try again.",
    };
    Some((status, format!("<h1>{heading}</h1><p role=\"alert\">{message}</p>")))
}

/// The person's own drafts, after the same admission and disclosure checks as the JSON list.
pub(in crate::router) fn draft_rows(a: &Access) -> Result<Vec<Row>, Fault> {
    let (id, owner, op) = (&a.sign.installation_id, &a.identity.user_id, SignOperation::DraftList);
    let first = a.check(op, Phase::Admission, id, Some(owner))?;
    let drafts = a.store.list(&[owner]).map_err(store_error)?;
    a.phase(&first, op, Phase::Disclosure, id, Some(owner))?;
    Ok(drafts
        .into_iter()
        .map(|d| {
            let state = match d.submission.as_ref().map(|s| s.status) {
                None => "Draft",
                Some(SubmissionStatus::Accepted | SubmissionStatus::InProgress) => "Sent",
                Some(SubmissionStatus::OutcomeUnknown) => "Not confirmed",
                Some(SubmissionStatus::Rejected) => "Rejected",
                Some(SubmissionStatus::NotSent) => "Not sent",
                Some(SubmissionStatus::Completed) => "Signed; not yet filed",
                Some(SubmissionStatus::Filed) => "Filed",
                Some(SubmissionStatus::Declined) => "Declined",
                Some(SubmissionStatus::Expired) => "Expired",
                Some(SubmissionStatus::Cancelled) => "Cancelled",
            };
            Row {
                href: Some(format!("/app/sign?draft={}", d.id)),
                title: d.title.unwrap_or_else(|| "Untitled request".to_owned()),
                at: Some(d.saved_at),
                cells: format!("<td>{state}</td><td>{}</td>", time_html(d.saved_at.timestamp())),
            }
        })
        .collect())
}

pub(in crate::router) fn record_rows(a: &Access) -> Result<Vec<Row>, Fault> {
    let store = record_store(a)?;
    let (id, owner, op) = (&a.sign.installation_id, &a.identity.user_id, SignOperation::RecordList);
    let first = a.check(op, Phase::Admission, id, Some(owner))?;
    let records = store.list().map_err(record_error)?;
    a.phase(&first, op, Phase::Disclosure, id, Some(owner))?;
    Ok(records
        .into_iter()
        .filter(|m| m.owner_id == *owner)
        .map(|m| {
            let at = DateTime::parse_from_rfc3339(&m.filed_at).ok().map(|at| at.with_timezone(&Utc));
            let title = html_escape(&m.title);
            let filed = at.map_or_else(|| "unavailable".to_owned(), |at| time_html(at.timestamp()));
            Row {
                cells: format!(
                    "<td>{filed}</td><td><a href=\"/app/sign/api/records/{0}/signed\" download aria-label=\"Download {title}\">Download</a></td>\
                     <td><a href=\"{RECORDS}/{0}/delete\" aria-label=\"Delete {title}\">Delete</a></td>",
                    m.id
                ),
                title: m.title,
                href: None,
                at,
            }
        })
        .collect())
}

/// Keeps the rows whose title contains every word of `query`, in any order, newest first.
pub(in crate::router) fn matching(rows: &mut Vec<Row>, query: &str) {
    let wanted = query.to_lowercase();
    rows.retain(|row| {
        let title = row.title.to_lowercase();
        wanted.split_whitespace().all(|word| title.contains(word))
    });
    rows.sort_by_key(|row| std::cmp::Reverse(row.at));
}

/// The table, in a scroll region that the element with ID `label` names.
pub(in crate::router) fn table_html(list: &List, rows: &[Row], label: &str) -> String {
    let head: String = list.columns.iter().map(|column| format!("<th scope=\"col\">{column}</th>")).collect();
    let body: String = rows
        .iter()
        .map(|row| {
            let title = html_escape(&row.title);
            let name = row.href.as_ref().map_or_else(|| title.clone(), |href| format!("<a href=\"{href}\">{title}</a>"));
            format!("<tr><th scope=\"row\">{name}</th>{}</tr>", row.cells)
        })
        .collect();
    format!(
        "<div class=\"table-scroll\" role=\"region\" aria-labelledby=\"{label}\" tabindex=\"0\"><table class=\"list-table\"><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>"
    )
}

fn list_html(list: &List, mut rows: Vec<Row>, filter: &Filter) -> String {
    let total = rows.len();
    if total == 0 {
        return format!("<h1>{}</h1><p>{}</p>", list.heading, list.empty);
    }
    let query = filter.q.trim();
    matching(&mut rows, query);
    let by_title = filter.sort == "title";
    if by_title {
        rows.sort_by_cached_key(|row| (row.title.to_lowercase(), std::cmp::Reverse(row.at)));
    }
    let items = list.items;
    let count = if query.is_empty() { format!("Number of {items}: {total}.") } else { format!("{} of {total} {items} match.", rows.len()) };
    let selected = if by_title { " selected" } else { "" };
    format!(
        "<h1 id=\"list-h\">{heading}</h1>\
         <form method=\"post\" action=\"{path}\" class=\"list-filter\" role=\"search\" aria-label=\"Find {items}\">\
         <p><label for=\"list-q\">Find by title</label> <input type=\"search\" id=\"list-q\" name=\"q\" maxlength=\"255\" autocomplete=\"off\" value=\"{value}\"></p>\
         <p><label for=\"list-sort\">Sort by</label> <select id=\"list-sort\" name=\"sort\"><option value=\"newest\">Newest first</option><option value=\"title\"{selected}>Title</option></select></p>\
         <p><button type=\"submit\">Apply</button></p></form>\
         <p role=\"status\">{count}</p>\
         {table}",
        heading = list.heading,
        path = list.path,
        value = html_escape(query),
        table = table_html(list, &rows, "list-h"),
    )
}

/// Asks before a filed record is deleted.
pub(in crate::router) async fn delete_confirm(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let target = id.clone();
    let title = blocking(&s, &headers, false, move |a| {
        check_id(&target)?;
        let meta = record_store(a)?.read_meta(&target).map_err(record_error)?.ok_or_else(|| failure(StatusCode::NOT_FOUND, "not_found"))?;
        let op = SignOperation::RecordRead;
        let first = a.check(op, Phase::Admission, &target, Some(&meta.owner_id))?;
        a.phase(&first, op, Phase::Disclosure, &target, Some(&meta.owner_id))?;
        Ok(meta.title)
    })
    .await;
    let (status, body) = match title {
        Ok(title) => (
            StatusCode::OK,
            format!(
                "<h1>Delete filed record</h1><p>Delete <strong>{}</strong>? This cannot be undone.</p>\
                 <form method=\"post\" action=\"{RECORDS}/{id}/delete\"><p><button type=\"submit\">Delete record</button> <a href=\"{RECORDS}\">Keep record</a></p></form>",
                html_escape(&title)
            ),
        ),
        Err(r) => match problem(&r, "Delete filed record") {
            Some(shown) => shown,
            None => return signed_out(),
        },
    };
    navigation(page(status, "Delete filed record", RECORDS, &shell, &body), &headers, &session_tag(&token))
}

pub(in crate::router) async fn delete(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = gate(&s, &headers).await {
        return *r;
    }
    // `write` makes the access check require this site's exact origin.
    match blocking(&s, &headers, true, move |a| delete_filed(a, &id)).await {
        Ok(()) => Redirect::to(RECORDS).into_response(),
        Err(r) => {
            let shell = Shell::read(&s).await;
            match problem(&r, "Delete filed record") {
                Some((status, body)) => {
                    page(status, "Delete filed record", RECORDS, &shell, &format!("{body}<p><a href=\"{RECORDS}\">Back to Filed records</a></p>"))
                }
                None => signed_out(),
            }
        }
    }
}
