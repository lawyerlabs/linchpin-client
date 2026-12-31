//! Catalogue-only mockups for Sign registration and copy approval.
use super::super::icons::{Icon, Tone, state_html};
use super::super::ui::{Button, Message, field};

const EMAIL: &str = "admin@example.test";
const NOTICE: &str = "Linchpin seals each completed PDF so you can detect later changes. The seal uses Linchpin's own self-signed certificate. Adobe Reader may show a warning about the seal. Signers use a link sent to their email address. Linchpin does not check their identity. Do not use Sign for wills, powers of attorney or other documents that the law excludes. You decide whether an electronic signature suits each document.";
const EMAIL_NOTICE: &str = "Linchpin seals the signed PDF so you can detect later changes. The seal uses Linchpin's own self-signed certificate. Adobe Reader may show a warning about the seal. Signers use a link sent to their email address. Linchpin does not check their identity.";
const COPY_HEAD: &str = "Subject: Signing complete: Retainer agreement\n\nRetainer agreement has been signed by all signers.\n\nLast signature: December 31, 2026 at 15:04 UTC\nFirm: Example Law\nOwner: Sample Lawyer\n";
const NEW_EMAIL: &str = "new-admin@example.test";
const RENEWS: &str = "December 31, 2026 at 7:00 p.m.";

fn actions(items: &[String]) -> String {
    format!("<div class=\"product-actions\">{}</div>", items.concat())
}

fn go(to: &str, button: Button) -> String {
    format!("<form method=\"get\" action=\"{to}\">{}</form>", button.submit())
}

fn invitation() -> String {
    let invite =
        super::super::invitation_editor(&Ok(crate::firm_settings::FirmSettings::default()), None, None, Button::soft("Save invitation text"));
    format!(
        "<section class=\"card\"><details class=\"reveal\"><summary>Invitation email</summary>{}</details></section>",
        invite.replace("<pre ", "<pre class=\"document-text\" ")
    )
}

fn sign(state: (&'static str, Icon, Tone), body: String) -> String {
    format!(
        "<h1>Signing</h1><section class=\"card\"><h2>Free electronic signatures</h2><p>{}</p>{body}</section>{}",
        state_html(state.0, state.1, state.2),
        invitation()
    )
}

fn code_form(email: &str, refused: Option<&str>) -> String {
    let input = if refused.is_some() {
        "<input id=\"sign-code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" maxlength=\"6\" required aria-invalid=\"true\" aria-describedby=\"sign-code-e\" value=\"482931\">"
    } else {
        "<input id=\"sign-code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" maxlength=\"6\" required>"
    };
    let note = refused.map_or(String::new(), |why| Message::bad(why).id("sign-code-e").to_string());
    format!(
        "<p>We emailed a six-digit code to {email}. It works once, for 15 minutes.</p><form>{}{}</form>",
        field("sign-code", "Code from the email", input, &note),
        actions(&[
            Button::main("Confirm").submit().to_string(),
            Button::soft("Send a new code").to_string(),
            Button::quiet("Change email").to_string()
        ])
    )
}

fn facts(used: &str, remaining: &str) -> String {
    format!(
        "<dl><dt>Administrator email</dt><dd>{EMAIL}</dd><dt>Outgoing email</dt><dd>Ready</dd>\
         <dt>Filing destination</dt><dd>Synthetic Destination</dd><dt>Signature requests this month</dt><dd>{used}</dd>\
         <dt>Remaining</dt><dd>{remaining}</dd><dt>Renews (local time)</dt><dd>{RENEWS}</dd></dl>{}",
        actions(&[Button::soft("Change email").to_string(), Button::danger("Turn off free Sign").to_string()])
    )
}

fn quiet_link(to: &str, label: &str) -> String {
    format!("<a class=\"quiet-button link-button\" href=\"{to}\">{label}</a>")
}

fn confirmation(commit: Button, cancel: &str) -> String {
    format!("<form method=\"post\" data-guard>{}</form>", actions(&[commit.submit().to_string(), quiet_link(cancel, "Cancel")]))
}

fn review(first_send: bool, editing: bool) -> String {
    const DRAFT: &str = "./mock-26-saved-draft";
    const NOTICE_VIEW: &str = "./mock-13-first-send-notice";
    let header_actions = if editing {
        go(NOTICE_VIEW, Button::main("Save and review"))
    } else if first_send {
        String::new()
    } else {
        actions(&[quiet_link(DRAFT, "Edit request"), Button::main("Send").disabled(true).to_string()])
    };
    let request = if editing {
        "<dl><dt>Title</dt><dd>Retainer agreement</dd></dl>".to_owned()
    } else {
        "<h2>Review before sending</h2><p>Check these saved details and the PDF below. Nothing is sent until you select Send.</p>".to_owned()
    };
    let notice = if first_send {
        format!(
            "<section class=\"card\" aria-labelledby=\"first-send\"><h3 id=\"first-send\">Before your first send</h3>{}<form method=\"get\" action=\"./mock-25-reviewed-draft\">{}</form></section>",
            Message::warn(NOTICE),
            actions(&[Button::main("I have read this").submit().to_string(), quiet_link(DRAFT, "Back"),]),
        )
    } else {
        String::new()
    };
    format!(
        "<div class=\"product-grid sign-product-grid\" data-workspace-name=\"Sign\">\
         <section class=\"product-panel product-workspace\" data-panel-name=\"Request setup\" data-short-name=\"Setup\" aria-label=\"Workspace\">\
         <h2>Workspace</h2><fieldset data-product-tabs=\"sign-workspace\" aria-label=\"Sign workspace views\">\
         <details open data-product-tab><summary>Request</summary>\
         <dl><dt>Recipient</dt><dd>Alex Example</dd><dt>Signing order</dt><dd>All at once (parallel)</dd></dl></details>\
         <details data-product-tab><summary>Document</summary><dl><dt>PDF</dt><dd>retainer-agreement.pdf</dd>\
         <dt>Pages</dt><dd>1</dd></dl></details></fieldset></section>\
         <section class=\"product-preview\" aria-label=\"Document preview\">\
         <div class=\"task-head\"><header class=\"product-taskbar\"><div><h1>Retainer agreement</h1><p>Saved draft</p></div>{header_actions}</header></div>\
         <div class=\"product-preview-content\"><section class=\"card\">{request}\
         <dl><dt>Recipients</dt><dd>Alex Example (alex@example.test)</dd><dt>Signing order</dt><dd>All at once (parallel)</dd>\
         <dt>PDF</dt><dd>retainer-agreement.pdf</dd></dl></section>{notice}\
         <section id=\"sign-viewer\" aria-labelledby=\"sign-page-label\">\
         <p class=\"sign-pager\"><span id=\"sign-page-label\">Page 1 of 1</span></p>\
         <div class=\"sign-page\"><div class=\"product-preview-content document-text\">Retainer agreement\n\nSynthetic document for review\n\nSignature of Alex Example: __________________</div></div>\
         </section></div></section>\
         <section class=\"product-panel product-tools\" data-short-name=\"Fields\" aria-label=\"Tools\" data-product-tabs=\"sign-tools\">\
         <h2>Tools</h2><details open data-product-tab><summary>Fields</summary>\
         <dl><dt>Signature</dt><dd>Alex Example, page 1</dd></dl></details></section></div>"
    )
}

pub(super) fn screen(name: &str) -> Option<(&'static str, String)> {
    let not_set = ("Not set up", Icon::Clock, Tone::Plain);
    let check = ("Check your email", Icon::Info, Tone::Info);
    let attention = ("Needs attention", Icon::Warn, Tone::Warn);
    let ready = ("Ready", Icon::Check, Tone::Good);
    let admin = |body| Some(("/app/admin/signing", body));
    match name {
        "mock-1-not-registered" => admin(sign(
            not_set,
            format!(
                "<p>10 free signature requests a month. The allowance resets on the first of each month at midnight UTC. Documents that you send for signature go through a LawyerLabs service, \
                 so that people outside your firm can open them.</p><form>{}\
                 <p id=\"sign-policies\"><a href=\"#sign-policies\">[placeholder] terms</a> and <a href=\"#sign-policies\">[placeholder] privacy statement</a></p>\
                 <p><label><input name=\"accept\" type=\"checkbox\" required aria-describedby=\"sign-policies\"> I accept the terms and privacy statement</label></p>{}</form>",
                field("sign-email", "Administrator email", "<input id=\"sign-email\" name=\"email\" type=\"email\" autocomplete=\"email\" required aria-describedby=\"sign-email-help\">", "<p id=\"sign-email-help\" class=\"muted\">We email a code to this address.</p>"),
                actions(&[Button::main("Register for free Sign").submit().to_string(), Button::quiet("Skip for now").to_string()])
            ),
        )),
        "mock-2-check-email" => admin(sign(check, code_form(EMAIL, None))),
        "mock-3-wrong-code" => admin(sign(check, code_form(EMAIL, Some("That code is incorrect. You have 4 tries left.")))),
        "mock-4-set-up-email" => admin(sign(
            attention,
            format!(
                "{}<dl><dt>Administrator email</dt><dd>{EMAIL}</dd><dt>Outgoing email</dt><dd>Off</dd></dl>{}",
                Message::warn("Registered. Set up email to start sending."),
                go("/app/admin/email", Button::main("Set up email"))
            ),
        )),
        "mock-5-active" => admin(sign(ready, facts("3 of 10 used", "7"))),
        "mock-6-limit-reached" => admin(sign(
            attention,
            format!(
                "{}{}",
                Message::warn(&format!("Your firm used its 10 signature requests this month. You can send again on {RENEWS} (local time). Requests already sent still work.")),
                facts("10 of 10 used", "0")
            ),
        )),
        "mock-7-turn-off" => admin(format!(
            "<h1>Signing</h1><section class=\"card\"><h2>Turn off free Sign</h2>\
             <p>New signature requests stop at once. Requests already sent can still be signed, and signed records stay on this server.</p>{}</section>",
            confirmation(Button::danger("Turn off free Sign"), "./mock-5-active")
        )),
        "mock-8-move" => admin(sign(
            attention,
            format!(
                "{}<dl><dt>Administrator email</dt><dd>{EMAIL}</dd></dl>{}",
                Message::warn("Free Sign for this address is in use on another computer."),
                actions(&[Button::main("Move to this computer").to_string()])
            ),
        )),
        "mock-9-get-started" => Some(("/app/admin/onboarding", super::super::onboarding::sign_mockup(false, "Clients sign documents online. Register the firm for 10 free signature requests a month.", "./mock-1-not-registered"))),
        "mock-10-get-started-code" => Some(("/app/admin/onboarding", super::super::onboarding::sign_mockup(true, "Enter the code from the email to finish.", "./mock-2-check-email"))),
        "mock-11-staff-not-ready" => Some(("sign", format!("<h1>Request signatures</h1>{}", Message::info("Sign is not ready. Ask your administrator.")))),
        "mock-12-code-email" => Some(("home", "<h1>Code email (plain text)</h1><div class=\"document-text\">Subject: Your Linchpin Sign code\n\nYour code is 482913.\n\nType it on Admin &gt; Signing in Linchpin. It works once, for 15 minutes.\n\nIf you did not ask for this code, ignore this email.</div>".to_owned())),
        "mock-13-first-send-notice" => Some(("sign", review(true, false))),
        "mock-25-reviewed-draft" => Some(("sign", review(false, false))),
        "mock-26-saved-draft" => Some(("sign", review(false, true))),
        "mock-14-signer-copy-email" => Some(("home", format!(
            "<h1>Signed copy, to a signer (plain text)</h1><div class=\"document-text\">{COPY_HEAD}\n{EMAIL_NOTICE}\n\nAttached: signed-document.pdf</div>"
        ))),
        "mock-15-sender-copy-email" => Some(("home", format!(
            "<h1>Signed copy, to the sender (plain text)</h1><div class=\"document-text\">{COPY_HEAD}\nThe signing certificate page and audit log are attached.\n\n{EMAIL_NOTICE}\n\nAttached: signed-document.pdf, signing-certificate.pdf, audit-log.pdf</div>"
        ))),
        "mock-16-expired-code" => admin(sign(
            attention,
            format!(
                "{}{}",
                Message::warn("That code has expired. Send a new code to continue."),
                actions(&[Button::main("Send a new code").to_string(), Button::quiet("Change email").to_string()])
            ),
        )),
        "mock-17-change-email" => admin(sign(
            ready,
            format!(
                "<p>Your current address stays on the account until you confirm the new address.</p><form>{}{}</form>",
                field("new-email", "New administrator email", "<input id=\"new-email\" type=\"email\" autocomplete=\"email\" required>", ""),
                actions(&[Button::main("Send code").submit().to_string(), Button::quiet("Cancel").to_string()])
            ),
        )),
        "mock-18-change-email-code" => admin(sign(check, code_form(NEW_EMAIL, None))),
        "mock-19-move-confirm" => admin(format!(
            "<h1>Signing</h1><section class=\"card\"><h2>Move free Sign to this computer</h2>\
             <p>The previous installation will lose access to send new requests. Your monthly usage carries over.</p>{}</section>",
            confirmation(Button::main("Move to this computer"), "./mock-8-move")
        )),
        "mock-20-under-review" => admin(sign(
            ("Under review", Icon::Info, Tone::Info),
            Message::info("Your registration is under review. Contact Linchpin support if you need help.").to_string(),
        )),
        "mock-21-unavailable" => admin(sign(
            ("Unavailable", Icon::Warn, Tone::Warn),
            format!("{}{}", Message::bad("Signing setup is unavailable. Try again later. Other tools still work."), actions(&[Button::soft("Try again").to_string()])),
        )),
        "mock-22-suspended" => admin(sign(
            ("Suspended", Icon::Warn, Tone::Warn),
            Message::bad("New signature requests are paused. Contact Linchpin support for help.").to_string(),
        )),
        "mock-23-attempts-used" => admin(sign(
            attention,
            format!(
                "{}{}",
                Message::warn("You have used all attempts for this code. Send a new code to continue."),
                actions(&[Button::main("Send a new code").to_string(), Button::quiet("Change email").to_string()])
            ),
        )),
        "mock-24-staff-limit" => Some(("sign", format!(
            "<h1>Request signatures</h1>{}",
            Message::warn(&format!("Your firm used its 10 signature requests this month. You can send again on {RENEWS} (local time). Requests already sent still work."))
        ))),
        _ => None,
    }
}
