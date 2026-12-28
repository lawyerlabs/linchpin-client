//! The page where an administrator changes the firm mail setting (ADR 0023
//! amendment), on the staff listener only. The sequence is: enter the settings and
//! use a passkey, get a code through the new server, enter the code. Auth then
//! tells each administrator through the earlier server and replaces the setting.
//!
//! The settings and the password stay in memory, for one session, until the code
//! is right. A restart drops them. The passkey state is in the same record as the
//! settings, so a check can approve only the settings that it was started for.

use super::{Browser, ceremony_response, cookie, escape, field, form_with, signed_in_document, single_header};
use crate::{
    error::AuthError,
    ids,
    mail::{self, FirmMail, MailChange, MailConfigError, MailDelivery, MailSetting, MailTransport, SmtpConfig, SmtpTls},
    store::{
        challenge::sha256_hex,
        mail_change::{Administrator, Approval, MailPasskey, outcome},
        membership::ActorProof,
        passkey::{CEREMONY_TTL, StartedCeremony},
    },
};
use axum::{
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};
use webauthn_rs::prelude::PasskeyAuthentication;
use zeroize::Zeroizing;

const CODE_TTL: i64 = 600;
const MAX_WRONG_CODES: u8 = 5;

const OPERATOR: &str = "The server operator controls email on this server. You cannot change it here.";
const REFUSED: &str = "The code is wrong or expired. Enter the latest code, or start again.";
const NOT_SENT: &str = "The server did not accept the test message. Check the server, port, security, user name and password. Linchpin does not connect to its own computer. Email is not changed.";
const NOT_SAVED: &str = "Linchpin could not save the setting. Email is not changed.";

/// Opens the new server for the test message. Tests use a sink here.
type Open = dyn Fn(&MailChange) -> Result<Box<dyn MailTransport>, MailConfigError> + Send + Sync;

pub(super) struct MailPage {
    firm: Arc<FirmMail>,
    open: Box<Open>,
    /// One change for each session, by the hash of its token.
    changes: Mutex<HashMap<String, Pending>>,
}

struct Pending {
    change: Arc<MailChange>,
    step: Step,
    expires_at: i64,
}

enum Step {
    Passkey(Box<PasskeyAuthentication>),
    Code { approval: Approval, code: Zeroizing<String>, wrong: u8 },
}

impl MailPage {
    pub(super) fn new(firm: Arc<FirmMail>, open: Box<Open>) -> Self {
        Self { firm, open, changes: Mutex::default() }
    }

    pub(super) fn editable(&self) -> bool {
        self.firm.editable().is_some()
    }

    /// The live changes. Expired ones, with their passwords, are dropped first.
    fn live(&self, now: i64) -> MutexGuard<'_, HashMap<String, Pending>> {
        let mut changes = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        changes.retain(|_, pending| now < pending.expires_at);
        changes
    }
}

/// The browser session behind a request.
#[derive(Clone)]
struct Caller {
    token: Zeroizing<String>,
    csrf: String,
    session: String,
}

impl Caller {
    fn proof(&self) -> ActorProof<'_> {
        ActorProof::Browser { token: &self.token, csrf: &self.csrf }
    }
}

pub(super) async fn page(browser: &Browser, headers: &HeaderMap) -> Response {
    let sign_in = || (StatusCode::SEE_OTHER, [(header::LOCATION, "/login?next=/app/admin/email")]).into_response();
    let Some(token) = cookie(headers, super::SESSION) else { return sign_in() };
    let (mail_page, rp_id) = (browser.mail_page.clone(), browser.rp_id.clone());
    let found = browser
        .store(move |s| {
            let Some(session) = s.authorize_session(&token)? else { return Ok(None) };
            let passkey = s.mail_passkey(&token, &session.user_id, &rp_id)?;
            let new_server = mail_page.and_then(|page| match page.live(s.now()).get(&sha256_hex(token.as_bytes())) {
                Some(Pending { step: Step::Code { .. }, change, .. }) => Some(change.host().to_owned()),
                _ => None,
            });
            Ok(Some((session, passkey, new_server)))
        })
        .await;
    let (session, passkey, new_server) = match found {
        Ok(Some(found)) => found,
        Ok(None) => return sign_in(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    if !session.is_admin {
        return (StatusCode::FORBIDDEN, "Only an administrator can change email.").into_response();
    }
    let back = "<p><a href=\"/app/admin/email\">Back to Email</a></p>";
    let content = match browser.mail_page.as_ref().and_then(|page| page.firm.editable()) {
        None => format!("<p>{OPERATOR}</p>"),
        Some(_) if passkey == MailPasskey::NewerThanSession => format!(
            "<p>You registered your passkey after you signed in. To change email, sign in again. The Email page then opens.</p>{}",
            form_with("/sign-out", &session.csrf_token, "", "Sign in again to continue", " data-redirect=\"/login?next=/app/admin/email\"")
        ),
        Some(_) if passkey == MailPasskey::None => {
            "<p>To change email, you need a passkey. <a href=\"/passkeys\">Register a passkey</a>. Then sign out, sign in again and open this page.</p>"
                .to_owned()
        }
        Some(setting) => match new_server.filter(|_| headers.get("x-restart").is_none()) {
            Some(host) => code_form(&session.csrf_token, &host),
            None => settings_form(&session.csrf_token, setting),
        },
    };
    // `auth.js` puts this part in the Email step of the application.
    signed_in_document("Change email", &format!("<div id=\"mail-change\">{content}</div>{back}"), "/mail")
}

fn code_form(csrf: &str, host: &str) -> String {
    let confirm = mail_form(
        "/mail/confirm",
        csrf,
        "<div class=\"field\"><label for=\"code\">Code from the new server</label>\
         <input id=\"code\" name=\"code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" minlength=\"6\" maxlength=\"6\" required></div>",
        "Save email settings",
        "",
    );
    format!(
        "<p>Linchpin sent a code to your address through the new server, {}. Enter it within 10 minutes. Until then, the earlier setting stays in use.</p>\
         {confirm}<p><a class=\"secondary\" href=\"/mail?restart=1\">Start again</a></p>",
        escape(host)
    )
}

/// A form that also works in the application page. There, `main-button` gives the button its
/// look, and `data-guard` asks the person before they leave with values that are not sent.
fn mail_form(action: &str, csrf: &str, fields: &str, label: &str, extra: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{action}\" data-csrf=\"{}\" data-guard{extra}>{fields}\
         <button class=\"main-button\" type=\"submit\">{label}</button></form>",
        escape(csrf)
    )
}

/// The form shows the server, the port and the sender. It never shows that a
/// password is saved, and the password must be entered again.
fn settings_form(csrf: &str, setting: MailSetting) -> String {
    let smtp = match setting.into_delivery() {
        Some(MailDelivery::Smtp(smtp)) => Some(smtp),
        _ => None,
    };
    let (host, port, from) = smtp.as_ref().map_or((String::new(), 587, String::new()), |smtp| (escape(&smtp.host), smtp.port, escape(&smtp.from)));
    let implicit = if smtp.is_some_and(|smtp| smtp.tls == SmtpTls::Implicit) { " selected" } else { "" };
    let fields = format!(
        "<div class=\"field-row\"><div class=\"field\"><label for=\"host\">Server</label><input id=\"host\" name=\"host\" value=\"{host}\" maxlength=\"253\" autocomplete=\"off\" autocapitalize=\"none\" spellcheck=\"false\" required></div>\
         <div class=\"field\"><label for=\"port\">Port</label><input id=\"port\" name=\"port\" type=\"number\" min=\"1\" max=\"65535\" value=\"{port}\" required></div>\
         <div class=\"field\"><label for=\"tls\">Security</label><select id=\"tls\" name=\"tls\"><option value=\"starttls\">STARTTLS (usually port 587)</option>\
         <option value=\"implicit\"{implicit}>TLS (usually port 465)</option></select></div></div>\
         <div class=\"field-row\"><div class=\"field\"><label for=\"username\">User name</label><input id=\"username\" name=\"username\" maxlength=\"256\" autocomplete=\"off\" autocapitalize=\"none\" spellcheck=\"false\"></div>\
         <div class=\"field\"><label for=\"password\">Password or API key</label><input id=\"password\" name=\"password\" type=\"password\" maxlength=\"512\" autocomplete=\"new-password\"></div></div>\
         <div class=\"field\"><label for=\"from\">Sender address</label><input id=\"from\" name=\"from\" type=\"email\" value=\"{from}\" maxlength=\"254\" autocomplete=\"off\" required></div>"
    );
    let form = mail_form("/mail/start", csrf, &fields, "Test with a passkey", " data-passkey=\"mail\" data-redirect=\"/mail\"");
    format!(
        "<p>All email of the firm goes through this server: sign-in codes, notices and Sign email. Enter the password again for each change. \
         If the server needs no sign-in, leave the user name and the password empty.</p>\
         <p>Linchpin tests the new server first. It then tells each administrator about the change.</p>{form}"
    )
}

/// The three steps. Each runs to its end when the browser goes away, so that the
/// audit record always has the result.
pub(super) async fn mutate(browser: &Browser, path: &str, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let Some(page) = browser.mail_page.clone().filter(|_| browser.staff) else { return StatusCode::NOT_FOUND.into_response() };
    let Some(token) = cookie(headers, super::SESSION).map(Zeroizing::new) else { return StatusCode::FORBIDDEN.into_response() };
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let caller = Caller { session: sha256_hex(token.as_bytes()), token, csrf };
    let browser = browser.clone();
    let step = match path {
        "/mail/start" => {
            let entry = Entry::read(bytes);
            tokio::spawn(async move { start(&browser, page, caller, entry).await })
        }
        "/mail/finish" => {
            let credential = field(bytes, "credential").unwrap_or_default();
            tokio::spawn(async move { finish(&browser, page, caller, credential).await })
        }
        "/mail/confirm" => {
            let code = Zeroizing::new(field(bytes, "code").unwrap_or_default());
            tokio::spawn(async move { confirm(&browser, page, caller, code).await })
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match step.await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => refused(&error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

fn refused(error: &AuthError) -> Response {
    match error {
        AuthError::NotAuthorized => StatusCode::FORBIDDEN.into_response(),
        AuthError::PasskeyRequired => (StatusCode::CONFLICT, "Register a passkey, sign in again, then try again.").into_response(),
        AuthError::PasskeyRejected => (StatusCode::BAD_REQUEST, "The passkey check failed. Test the settings again.").into_response(),
        AuthError::ChallengeRejected => (StatusCode::BAD_REQUEST, REFUSED).into_response(),
        AuthError::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "Too many attempts. Try again later.").into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// What the administrator entered. Deliberately not `Debug`.
struct Entry {
    config: Option<SmtpConfig>,
    password: Zeroizing<String>,
}

impl Entry {
    fn read(bytes: &[u8]) -> Self {
        let text = |name| field(bytes, name).map(|value| value.trim().to_owned()).unwrap_or_default();
        let tls = match text("tls").as_str() {
            "implicit" => Some(SmtpTls::Implicit),
            "starttls" => Some(SmtpTls::Starttls),
            _ => None,
        };
        let config = tls.map(|tls| SmtpConfig {
            host: text("host"),
            // Zero is refused with the other checks of the setting.
            port: text("port").parse().unwrap_or_default(),
            tls,
            username: Some(text("username")).filter(|name| !name.is_empty()),
            password_file: None,
            from: text("from"),
        });
        Self { config, password: Zeroizing::new(field(bytes, "password").unwrap_or_default()) }
    }
}

fn mistake(error: MailConfigError) -> &'static str {
    match error {
        MailConfigError::Host => "Enter a server name or an IP address.",
        MailConfigError::Port => "Enter a port from 1 to 65535.",
        MailConfigError::From => "Enter a plain sender address, for example mail@example.com.",
        MailConfigError::Credentials => "Enter the user name and the password together, or leave both empty.",
        MailConfigError::PlainNotLoopback => "Select STARTTLS or TLS.",
        _ => OPERATOR,
    }
}

async fn start(browser: &Browser, page: Arc<MailPage>, caller: Caller, entry: Entry) -> Result<Response, AuthError> {
    let (webauthn, rp_id) = (browser.webauthn.clone(), browser.rp_id.clone());
    let started = browser
        .store(move |s| {
            let (options, state, actor) = s.start_mail_check(&webauthn, &rp_id, caller.proof())?;
            let id = ids::random_id()?;
            let change = entry.config.ok_or(MailConfigError::PlainNotLoopback).and_then(|config| page.firm.change(config, entry.password, &id));
            let change = match change {
                Ok(change) => Arc::new(change),
                Err(error) => {
                    s.record_mail("mail_change", "rejected", &actor)?;
                    return Ok(Err(error));
                }
            };
            let now = s.now();
            let pending = Pending { change, step: Step::Passkey(Box::new(state)), expires_at: now + CEREMONY_TTL };
            page.live(now).insert(caller.session, pending);
            let options = serde_json::to_string(&options).map_err(|_| AuthError::Crypto("cannot encode the passkey options"))?;
            // The session finds its own change again, so the browser gets no identifier to return.
            Ok(Ok(StartedCeremony { ceremony_id: String::new(), csrf_token: None, options }))
        })
        .await?;
    Ok(match started {
        Ok(started) => ceremony_response(started, false),
        Err(error) => (StatusCode::BAD_REQUEST, mistake(error)).into_response(),
    })
}

async fn finish(browser: &Browser, page: Arc<MailPage>, caller: Caller, credential: String) -> Result<Response, AuthError> {
    let (webauthn, rp_id) = (browser.webauthn.clone(), browser.rp_id.clone());
    let (changes, session) = (page.clone(), caller.session.clone());
    let (change, approval, now) = browser
        .store(move |s| {
            let now = s.now();
            // Taken out before the check: a passkey answer works one time.
            let mut live = changes.live(now);
            let Some(Pending { change, step: Step::Passkey(state), .. }) =
                live.remove(&caller.session).filter(|pending| matches!(pending.step, Step::Passkey(_)))
            else {
                return Err(AuthError::PasskeyRejected);
            };
            drop(live);
            Ok((change, s.finish_mail_check(&webauthn, &rp_id, caller.proof(), &state, &credential)?, now))
        })
        .await?;
    let code = Zeroizing::new(ids::random_mail_code()?);
    let to = approval.administrator.email.clone();
    let message = mail::mail_code_message(&to, &code, now).map(Zeroizing::new);
    let (tested, tester) = (change.clone(), page.clone());
    let sent = tokio::task::spawn_blocking(move || {
        let (Ok(message), Ok(server)) = (message, (tester.open)(&tested)) else { return false };
        server.deliver(&to, &message).is_ok()
    })
    .await
    .unwrap_or(false);
    browser
        .store_after(move |s| {
            s.record_mail("mail_test", outcome(sent), &approval.administrator.id)?;
            if !sent {
                return Ok(());
            }
            let now = s.now();
            let mut live = page.live(now);
            // The person started again while this test was on its way.
            if live.contains_key(&session) {
                return Err(AuthError::PasskeyRejected);
            }
            live.insert(session, Pending { change, step: Step::Code { approval, code, wrong: 0 }, expires_at: now + CODE_TTL });
            Ok(())
        })
        .await?;
    Ok(if sent { "Code sent.".into_response() } else { (StatusCode::BAD_REQUEST, NOT_SENT).into_response() })
}

async fn confirm(browser: &Browser, page: Arc<MailPage>, caller: Caller, entered: Zeroizing<String>) -> Result<Response, AuthError> {
    let (changes, owner) = (page.clone(), caller.clone());
    let (change, approval, administrators, now) = browser
        .store(move |s| {
            let now = s.now();
            let mut live = changes.live(now);
            let Some(Pending { step: Step::Code { approval, code, wrong }, .. }) = live.get_mut(&owner.session) else {
                return Err(AuthError::ChallengeRejected);
            };
            if !s.check_mail_code(owner.proof(), approval, code, entered.trim())? {
                *wrong += 1;
                if *wrong >= MAX_WRONG_CODES {
                    live.remove(&owner.session);
                }
                return Err(AuthError::ChallengeRejected);
            }
            let Some(Pending { change, step: Step::Code { approval, .. }, .. }) = live.remove(&owner.session) else {
                return Err(AuthError::ChallengeRejected);
            };
            Ok((change, approval, s.active_administrators()?, now))
        })
        .await?;
    let (firm, host) = (page.firm.clone(), change.host().to_owned());
    let everyone = administrators.clone();
    let notices = tokio::task::spawn_blocking(move || tell(&firm, administrators, &host, now))
        .await
        // The server could not start the sends: each notice counts as failed.
        .unwrap_or_else(|_| everyone.into_iter().map(|administrator| (administrator, false)).collect());
    let missed = notices.iter().filter(|(_, sent)| !sent).count();
    let saved = browser
        // The setting is replaced under the store lock, so two changes cannot mix.
        .store_after(move |s| s.apply_mail_change(caller.proof(), &approval, &notices, || change.save().is_ok()))
        .await?;
    Ok(match (saved, missed) {
        (false, _) => (StatusCode::SERVICE_UNAVAILABLE, NOT_SAVED).into_response(),
        (true, 0) => "Email is changed. Linchpin now uses the new server.".into_response(),
        // The header tells the application page which result to show.
        (true, _) => (
            [("x-linchpin-notice", "failed")],
            "Email is changed. Linchpin now uses the new server. The earlier server did not accept the notice to each administrator. \
             Tell them about the change.",
        )
            .into_response(),
    })
}

/// Sends the notice to all administrators at the same time through the server that
/// is in use now, so one that does not answer costs one timeout. There is no
/// notice when mail is off.
fn tell(firm: &FirmMail, administrators: Vec<Administrator>, host: &str, now: i64) -> Vec<(Administrator, bool)> {
    if matches!(firm.setting(), Ok(MailSetting::Off(_))) {
        return Vec::new();
    }
    std::thread::scope(|scope| {
        let sends: Vec<_> = administrators
            .into_iter()
            .map(|administrator| {
                let to = administrator.email.clone();
                let send = scope.spawn(move || mail::mail_change_message(&to, host, now).and_then(|message| firm.deliver(&to, &message)).is_ok());
                (administrator, send)
            })
            .collect();
        sends.into_iter().map(|(administrator, send)| (administrator, send.join().unwrap_or(false))).collect()
    })
}
