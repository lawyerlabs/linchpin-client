//! App-wide search. Each app searches its own data after its own access checks; there is no shared
//! index. The search text can hold a client name, so it travels in a form body and is not kept.
use super::ui::{Button, Message};
use super::{
    ADMIN_PLACES, AppState, SHARE_PLACES, Shell, exact_origin, html_escape,
    icons::{Icon, icon},
    identity, navigation, page, session_tag,
    sign::{
        Access, Fault, failure,
        lists::{self, DRAFT_LIST, List, RECORD_LIST, Row},
    },
    signed_out, time_html,
};
use axum::{
    Form,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;

/// The most results shown for one app. The count above them is always complete.
const SHOWN: usize = 50;

#[derive(Deserialize)]
pub(super) struct Query {
    #[serde(default)]
    q: String,
}

pub(super) async fn form(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, ..) = match identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    navigation(page(StatusCode::OK, "Search", "search", &shell, &form_html(&shell, "")), &headers, &session_tag(&token))
}

pub(super) async fn results(State(s): State<AppState>, headers: HeaderMap, Form(query): Form<Query>) -> Response {
    let (token, user_id, is_admin) = match identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return *failure(StatusCode::FORBIDDEN, "forbidden_origin");
    }
    let shell = Shell::read(&s).await.signed_in(&token);
    let q = query.q.trim();
    let mut main = form_html(&shell, q);
    if q.is_empty() {
        main.push_str(&Message::info("Type the words that you want to find.").to_string());
    } else {
        let (drafts, records, transcripts) = tokio::join!(
            sign_group(&s, &headers, shell.drafts, &DRAFT_LIST, lists::draft_rows, q),
            sign_group(&s, &headers, shell.drafts && shell.records, &RECORD_LIST, lists::record_rows, q),
            transcripts(&s, user_id, searches_transcripts(&shell), q),
        );
        let (Ok(drafts), Ok(records)) = (drafts, records) else { return signed_out() };
        let groups = [Some(pages(&shell, is_admin, q)), drafts, records, transcripts];
        let groups: Vec<Group> = groups.into_iter().flatten().collect();
        let found: usize = groups.iter().map(|group| group.found).sum();
        let failed = groups.iter().any(|group| group.failed);
        main.push_str(&match (found, failed) {
            (0, false) => Message::info("Nothing matches.").to_string(),
            (0, true) => Message::info("Nothing matches in the parts that were searched.").to_string(),
            (found, _) => Message::info(&format!("Results: {found}.")).to_string(),
        });
        main.extend(groups.into_iter().map(|group| group.html));
    }
    navigation(page(StatusCode::OK, "Search", "search", &shell, &main), &headers, &session_tag(&token))
}

/// One app's results: empty HTML when it has none.
struct Group {
    found: usize,
    failed: bool,
    html: String,
}

impl Group {
    fn found(id: &str, heading: &str, found: usize, body: &str) -> Self {
        let more = if found > SHOWN { format!("<p>The newest {SHOWN} of {found} are shown. Add a word to find fewer.</p>") } else { String::new() };
        let html = if found == 0 { String::new() } else { format!("<h2 id=\"found-{id}\">{heading}</h2>{more}{body}") };
        Self { found, failed: false, html }
    }

    fn failed(message: &str) -> Self {
        Self { found: 0, failed: true, html: Message::warn(message).to_string() }
    }
}

fn searches_transcripts(shell: &Shell) -> bool {
    shell.capture
}

fn form_html(shell: &Shell, q: &str) -> String {
    let mut searched = vec!["page names"];
    if shell.drafts {
        searched.push("the titles of your Sign drafts");
        if shell.records {
            searched.push("the titles of your filed records");
        }
    }
    if searches_transcripts(shell) {
        searched.push("the words in your transcripts");
    }
    let last = searched.pop().unwrap_or_default();
    let scope = if searched.is_empty() { last.to_owned() } else { format!("{} and {last}", searched.join(", ")) };
    let share = if shell.share { " It cannot search Share: file names and messages are encrypted." } else { "" };
    format!(
        "<h1>Search</h1>\
         {}\
         <p id=\"search-scope\" class=\"muted\">Search looks in {scope}.{share}</p>",
        search_box(q, " aria-describedby=\"search-scope\""),
    )
}

/// The search form of the Search page and of Home.
pub(super) fn search_box(q: &str, described: &str) -> String {
    format!(
        "<form method=\"post\" action=\"/app/search\" class=\"list-filter\" role=\"search\" aria-label=\"Search Linchpin\">\
         <label for=\"search-q\" class=\"visually-hidden\">Search your work</label>\
         <span class=\"search-box\">{find}<input type=\"search\" id=\"search-q\" name=\"q\" maxlength=\"255\" autocomplete=\"off\"{described} placeholder=\"Search your work\" value=\"{}\"></span>\
         {search}</form>",
        html_escape(q),
        find = icon(Icon::Find),
        search = Button::soft("Search").submit()
    )
}

/// The pages that this person can open, by name.
fn pages(shell: &Shell, is_admin: bool, q: &str) -> Group {
    let mut places = vec![("Home", "/app/", "Home")];
    if shell.sign {
        places.extend(shell.sign_places().into_iter().map(|(href, label)| ("Sign", href, label)));
    }
    if shell.share {
        places.extend(SHARE_PLACES.map(|(href, label)| ("Share", href, label)));
    }
    if shell.capture {
        places.push(("Recordings", "/app/capture", "Recordings"));
        places.push(("Settings", "/app/settings#recordings", "My recordings"));
    }
    if shell.plugins {
        places.push(("Plugins", "/app/plugins", "Plugins"));
    }
    if is_admin {
        places.extend(ADMIN_PLACES.iter().flat_map(|(_, places)| places.iter()).map(|(href, label)| ("Settings", *href, *label)));
    } else {
        places.push(("Settings", "/app/settings", "Settings"));
    }
    places.push(("Profile", "/app/profile", "Profile"));

    let wanted = q.to_lowercase();
    let links: Vec<String> = places
        .into_iter()
        .map(|(app, href, label)| (href, if app == label { label.to_owned() } else { format!("{app}: {label}") }))
        .filter(|(_, name)| name.to_lowercase().contains(&wanted))
        .map(|(href, name)| format!("<li><a href=\"{href}\">{name}</a></li>"))
        .collect();
    Group::found("pages", "Pages", links.len(), &format!("<ul>{}</ul>", links.concat()))
}

/// Matching titles from one Sign list. `Err` when the session ended.
async fn sign_group(
    s: &AppState,
    headers: &HeaderMap,
    set_up: bool,
    list: &'static List,
    rows: fn(&Access) -> Result<Vec<Row>, Fault>,
    q: &str,
) -> Result<Option<Group>, ()> {
    if !set_up {
        return Ok(None);
    }
    let heading = format!("Sign: {}", list.heading);
    Ok(Some(match lists::blocking(s, headers, false, rows).await {
        Ok(mut rows) => {
            lists::matching(&mut rows, q);
            let found = rows.len();
            rows.truncate(SHOWN);
            let id = list.heading.to_lowercase().replace(' ', "-");
            Group::found(&id, &heading, found, &lists::table_html(list, &rows, &format!("found-{id}")))
        }
        Err(r) => match r.status() {
            StatusCode::UNAUTHORIZED => return Err(()),
            StatusCode::FORBIDDEN => Group::failed(&format!("{heading} was not searched. You do not have access to it.")),
            _ => Group::failed(&format!("{heading} could not be searched. Try again later.")),
        },
    }))
}

async fn transcripts(s: &AppState, user_id: String, set_up: bool, q: &str) -> Option<Group> {
    let store = s.capture.clone().filter(|_| set_up)?;
    let phrase = q.to_owned();
    let found = tokio::task::spawn_blocking(move || store.session(&user_id)?.find(&phrase)).await;
    let Ok(Ok(hits)) = found else { return Some(Group::failed("Recordings: Transcripts could not be searched. Try again later.")) };
    let items: String = hits
        .iter()
        .take(SHOWN)
        .map(|hit| {
            let at = chrono::DateTime::parse_from_rfc3339(&hit.started_at).map_or_else(|_| "unknown time".to_owned(), |at| time_html(at.timestamp()));
            format!(
                "<li><a href=\"/app/capture?session={}\">Recording of {at}</a><br>{}</li>",
                html_escape(&hit.session_id),
                html_escape(&hit.excerpt)
            )
        })
        .collect();
    Some(Group::found("transcripts", "Recordings: Transcripts", hits.len(), &format!("<ul>{items}</ul>")))
}
