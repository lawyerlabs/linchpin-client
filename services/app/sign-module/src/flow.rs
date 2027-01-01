//! In-memory gates for review, mutations and uncertain send recovery.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub id: String,
    pub revision: String,
    pub status: String,
}

#[derive(Default, Debug)]
pub struct Flow {
    pub saved: Option<Saved>,
    pub dirty: bool,
    pub busy: bool,
    pub signed_out: bool,
    /// The requested draft did not open, so this page holds no request to edit or save.
    pub unopened: bool,
    /// The service reported that the open request has a filed record.
    filed: bool,
    /// Signer slots whose invitation the firm's mail server refused, from the last status check.
    refused: Vec<u64>,
    reviewed: Option<(String, String, String)>,
}

impl Flow {
    pub fn saved(&mut self, id: String, revision: String, status: String) {
        if self.signed_out {
            return;
        }
        self.saved = Some(Saved { id, revision, status });
        self.filed = false;
        self.refused.clear();
        self.dirty = false;
        self.reviewed = None;
    }

    pub fn edited(&mut self) {
        self.dirty = true;
        self.reviewed = None;
    }

    /// A new draft that no edit or saved revision has changed yet, on a signed-in page.
    pub fn untouched_new_draft(&self) -> bool {
        !self.signed_out && self.saved.is_none() && !self.dirty
    }

    pub fn invalidate_review(&mut self) {
        self.reviewed = None;
    }

    /// Lock only on an explicit signed-out response, not a disconnected service or network loss.
    pub fn observe_http(&mut self, status: u16, value: &serde_json::Value) -> bool {
        if status != 401 || value.get("error").and_then(serde_json::Value::as_str) != Some("signed_out") {
            return false;
        }
        self.signed_out = true;
        self.saved = None;
        self.dirty = false;
        self.reviewed = None;
        true
    }

    /// A reply that arrives after the page locked is refused, even if it is a success.
    pub fn accepts_reply(&mut self, status: u16, value: &serde_json::Value) -> bool {
        !self.signed_out && !self.observe_http(status, value)
    }

    /// Only a filed record has a completed copy to send again.
    pub fn copy_available(&self) -> bool {
        !self.signed_out && self.saved.is_some() && self.filed
    }

    /// Keeps the refused invitations of a status reply. A reply without a lifecycle changes nothing.
    pub fn observed_invitations(&mut self, value: &serde_json::Value) {
        let Some(lifecycle) = value.get("lifecycle") else { return };
        let text = |v: &serde_json::Value, key: &str| v.get(key).and_then(serde_json::Value::as_str).unwrap_or("").to_owned();
        let open = matches!(text(lifecycle, "state").as_str(), "accepted" | "in_progress") && text(lifecycle, "attention") != "recipients_mismatch";
        let signers = lifecycle.get("signers").and_then(serde_json::Value::as_array).into_iter().flatten();
        self.refused = signers
            .filter(|s| open && text(s, "invitation") == "failed" && text(s, "state") == "pending")
            .filter_map(|s| s.get("slot").and_then(serde_json::Value::as_u64))
            .collect();
    }

    pub fn refused_invitations(&self) -> &[u64] {
        if self.signed_out || self.saved.is_none() { &[] } else { &self.refused }
    }

    /// The saved revision has a status from which a send may start.
    pub fn saved_is_sendable(&self) -> bool {
        self.saved.as_ref().is_some_and(|s| matches!(s.status.as_str(), "draft" | "not_sent"))
    }

    pub fn reviewable(&self) -> bool {
        !self.signed_out && !self.busy && !self.dirty && self.saved_is_sendable()
    }

    /// The next step is review: the request is new, changed, or saved and ready to send.
    pub fn review_is_next(&self) -> bool {
        let changeable = self.saved.as_ref().is_none_or(|s| matches!(s.status.as_str(), "draft" | "not_sent" | "rejected" | "allowance_exhausted"));
        !self.unopened && if self.dirty || self.saved.is_none() { changeable } else { self.saved_is_sendable() }
    }

    pub fn review(&mut self, destination: String, complete: bool) -> bool {
        self.reviewed = None;
        let Some(saved) = &self.saved else { return false };
        if !self.reviewable() || !complete || destination.is_empty() {
            return false;
        }
        self.reviewed = Some((saved.id.clone(), saved.revision.clone(), destination));
        true
    }

    pub fn can_send(&self, destination: &str) -> bool {
        let Some(saved) = &self.saved else { return false };
        self.reviewable() && self.reviewed.as_ref().is_some_and(|(id, rev, dest)| id == &saved.id && rev == &saved.revision && dest == destination)
    }

    /// Called before the POST starts; every absent or unrecognized reply remains unknown.
    pub fn send_started(&mut self) {
        self.reviewed = None;
        if let Some(saved) = &mut self.saved {
            saved.status = "outcome_unknown".into();
        }
    }

    pub fn observed(&mut self, status: &str) {
        self.reviewed = None;
        if let Some(saved) = &mut self.saved {
            self.filed |= status == "filed";
            if saved.status == "send_accepted" {
                return;
            }
            saved.status = match status {
                "draft" | "not_sent" | "rejected" | "allowance_exhausted" | "send_accepted" => status,
                "sending_suspended" | "owner_required" | "seal_acknowledgment_required" | "service_busy" => "not_sent",
                "unsupported_pdf_form" | "signed_pdf" => "rejected",
                // The service accepted the request in each of these. The page unlocks nothing.
                "in_progress" | "completed" | "filed" | "declined" | "expired" | "cancelled" => "send_accepted",
                "sequential_unavailable" | "plan_check_unavailable" => "draft",
                _ => "outcome_unknown",
            }
            .to_owned();
        }
    }

    pub fn editable(&self) -> bool {
        !self.signed_out
            && !self.busy
            && !self.unopened
            && self.saved.as_ref().is_none_or(|s| matches!(s.status.as_str(), "draft" | "not_sent" | "rejected" | "allowance_exhausted"))
    }
}

/// Accepted records may intentionally no longer contain the PDF; all others require it.
pub fn requires_document(status: &str) -> bool {
    status != "send_accepted"
}

/// Only the documented status for each operation is evidence that it succeeded.
pub fn send_code(http: u16, value: &serde_json::Value) -> Option<&str> {
    let code = if (200..300).contains(&http) { value.get("status")? } else { value.get("error")? }.as_str()?;
    let valid = if (200..300).contains(&http) {
        code == "send_accepted"
    } else {
        matches!(
            code,
            "rejected"
                | "allowance_exhausted"
                | "outcome_unknown"
                | "sequential_unavailable"
                | "plan_check_unavailable"
                | "sending_suspended"
                | "owner_required"
                | "seal_acknowledgment_required"
                | "unsupported_pdf_form"
                | "signed_pdf"
                | "service_busy"
        )
    };
    valid.then_some(code)
}

pub fn status_code(http: u16, value: &serde_json::Value) -> Option<&str> {
    let code = if http == 200 { value.get("status")? } else { value.get("error")? }.as_str()?;
    let valid = if http == 200 {
        matches!(code, "draft" | "not_sent" | "send_accepted" | "in_progress" | "completed" | "filed" | "declined" | "expired" | "cancelled")
    } else {
        matches!(code, "rejected" | "allowance_exhausted" | "outcome_unknown")
            || (http == 422 && matches!(code, "unsupported_pdf_form" | "signed_pdf"))
    };
    valid.then_some(code)
}

/// The message at the monthly limit. `renewal` is the service's renewal time, already in local time.
pub fn allowance_message(renewal: Option<&str>) -> String {
    let when = renewal.map_or_else(|| "on the first of next month".to_owned(), |at| format!("on {at}"));
    format!("Your firm has used its monthly Sign allowance. It renews {when}. After that, save a fresh revision and review it before sending.")
}

/// Plain-text rendering of the `lifecycle` object from a status reply.
/// Returns `None` when the reply carries no lifecycle object.
pub fn lifecycle_text(value: &serde_json::Value) -> Option<String> {
    let lifecycle = value.get("lifecycle")?;
    let state = lifecycle.get("state")?.as_str()?;
    let mut lines = vec![format!("Signing: {state}")];
    if let Some(order) = lifecycle.get("signing_order").and_then(serde_json::Value::as_str) {
        lines.push(format!("Order: {order}"));
    }
    if let Some(signers) = lifecycle.get("signers")?.as_array() {
        for (i, signer) in signers.iter().enumerate() {
            let name = signer.get("name").and_then(serde_json::Value::as_str).unwrap_or("");
            let email = signer.get("email").and_then(serde_json::Value::as_str).unwrap_or("");
            let state = signer.get("state").and_then(serde_json::Value::as_str).unwrap_or("unknown");
            let invitation = signer.get("invitation").and_then(serde_json::Value::as_str).unwrap_or("not_sent");
            lines.push(format!("{}. {name} <{email}>: {state} (invitation: {invitation})", i + 1));
        }
    }
    let attention = lifecycle.get("attention").and_then(serde_json::Value::as_str);
    if let Some(attention) = attention {
        lines.push(format!("Needs attention: {}", attention_message(attention)));
    }
    if lifecycle["completed_copies"] == "incomplete" && attention != Some("copy_incomplete") {
        lines.push(attention_message("copy_incomplete").into());
    }
    let unsent: Vec<&str> =
        lifecycle.get("unsent_copies").and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str).collect();
    if !unsent.is_empty() {
        lines.push(format!("Signed copy not confirmed for: {}", unsent.join(", ")));
    }
    Some(lines.join("\n"))
}

/// What is wrong and what to do, for each `attention` code of a status reply.
fn attention_message(code: &str) -> &'static str {
    match code {
        "recipients_mismatch" => {
            "The signing service lists different signers from the ones in this request. The app does not send or file anything while this is so. Tell your administrator now, and give them the request title."
        }
        "filing_failed" => {
            "Everyone has signed, but the app could not file the signed documents. The app keeps trying. Do not send the request again. If this message stays for more than one hour, tell your administrator."
        }
        "hosted_erased" => {
            "Everyone has signed, but the signing service has already erased the documents and this server does not have all of them. The app cannot file them. Tell your administrator now, and give them the request title."
        }
        "copy_differs" => {
            "The signed documents are filed here, but they do not match the files at the signing service. Keep the filed copy. Do not send the request again. Tell your administrator, and give them the request title."
        }
        "copy_incomplete" => {
            "Email could not carry all the files for a completed copy. Download them from Filed records and share them securely. Give signers the signed PDF only. Keep the certificate page and audit log within your firm. Do not send the signing request again. Ask your administrator if you need help."
        }
        "copy_not_sent" => {
            "The signing record is filed. Check with each person listed below before sending a copy again. You can download the files from Filed records and share them securely. Give signers the signed PDF only. For the sender, you can also use Send completed copy again. Ask your administrator if you need help."
        }
        "hosted_unavailable" => {
            "The app could not check this request with the signing service for more than 30 minutes. The signer states can be out of date. Check again later. If this message stays, tell your administrator."
        }
        _ => "Tell your administrator, and give them the request title.",
    }
}

/// Mail state is meaningful only on an authoritative accepted-signing response.
pub fn mail_state(http: u16, value: &serde_json::Value) -> Option<&str> {
    if http != 200 || value.get("status")?.as_str()? != "send_accepted" {
        return None;
    }
    let state = value.get("mail")?.as_str()?;
    matches!(state, "pending" | "accepted" | "failed" | "uncertain").then_some(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_or_interactive_pdf_refusal_keeps_the_saved_revision_editable() {
        for code in ["signed_pdf", "unsupported_pdf_form"] {
            let reply = serde_json::json!({"error": code});
            assert_eq!(send_code(422, &reply), Some(code));
            assert_eq!(status_code(422, &reply), Some(code));
            let mut flow = Flow::default();
            flow.saved("draft".into(), "revision".into(), "draft".into());
            flow.send_started();
            flow.observed(code);
            assert!(flow.editable());
            assert_eq!(flow.saved.as_ref().map(|saved| saved.revision.as_str()), Some("revision"));
        }
    }

    #[test]
    fn review_is_bound_to_saved_revision_and_destination_and_edits_invalidate() {
        let mut state = Flow::default();
        state.saved("id".into(), "rev1".into(), "draft".into());
        assert!(state.review("firm".into(), true));
        assert!(state.can_send("firm"));
        assert!(!state.can_send("other"));
        state.edited();
        assert!(!state.can_send("firm"));
        assert!(!state.review("firm".into(), true));
        state.saved("id".into(), "rev2".into(), "draft".into());
        assert!(state.review("firm".into(), true));
    }

    #[test]
    fn untouched_new_draft_ends_at_first_edit_or_save() {
        let mut state = Flow::default();
        assert!(state.untouched_new_draft());
        state.edited();
        assert!(!state.untouched_new_draft());
        state.saved("id".into(), "rev".into(), "draft".into());
        assert!(!state.untouched_new_draft());
    }

    #[test]
    fn defaults_401_then_draft_200_is_refused_after_lock() {
        let mut state = Flow::default();
        // Defaults returns 401 signed_out first; the draft GET started earlier resolves 200 after.
        assert!(!state.accepts_reply(401, &serde_json::json!({"error":"signed_out"})));
        assert!(state.signed_out);
        assert!(!state.accepts_reply(200, &serde_json::json!({"id":"x","revision":"r","status":"draft"})));
    }

    #[test]
    fn other_401_then_defaults_200_is_refused_after_lock() {
        let mut state = Flow::default();
        // A draft list 401 signed_out locks first; a defaults 200 that resolves afterwards is refused.
        assert!(!state.accepts_reply(401, &serde_json::json!({"error":"signed_out"})));
        assert!(!state.accepts_reply(200, &serde_json::json!({"message":"firm text"})));
        assert!(!state.untouched_new_draft());
    }

    #[test]
    fn review_control_tracks_only_reviewable_saved_states() {
        let mut state = Flow::default();
        assert!(!state.reviewable());
        for status in ["outcome_unknown", "rejected", "allowance_exhausted", "send_accepted"] {
            state.saved("id".into(), "rev".into(), status.into());
            assert!(!state.reviewable(), "{status}");
        }
        for status in ["draft", "not_sent"] {
            state.saved("id".into(), "rev".into(), status.into());
            assert!(state.reviewable(), "{status}");
            state.edited();
            assert!(!state.reviewable());
        }
    }

    #[test]
    fn only_explicit_signed_out_response_locks_session_permanently() {
        let mut state = Flow::default();
        state.saved("id".into(), "rev".into(), "draft".into());
        assert!(state.review("firm".into(), true));
        assert!(!state.observe_http(503, &serde_json::json!({"error":"disconnected"})));
        assert!(!state.observe_http(401, &serde_json::json!({"error":"disconnected"})));
        assert!(state.can_send("firm"));
        assert!(state.observe_http(401, &serde_json::json!({"error":"signed_out"})));
        assert!(state.signed_out);
        assert!(!state.editable());
        assert!(!state.reviewable());
        assert!(!state.can_send("firm"));
        assert!(state.saved.is_none());
        state.saved("id".into(), "new".into(), "draft".into());
        assert!(!state.reviewable());
    }

    #[test]
    fn lifecycle_text_renders_signers_and_attention() {
        use serde_json::json;
        let value = json!({
            "status": "in_progress",
            "lifecycle": {
                "state": "in_progress",
                "signing_order": "sequential",
                "signers": [
                    {"slot": 0, "name": "One", "email": "one@example.test", "state": "signed", "invitation": "accepted"},
                    {"slot": 1, "name": "Two", "email": "two@example.test", "state": "waiting", "invitation": "not_sent"}
                ],
                "attention": null
            }
        });
        assert_eq!(
            lifecycle_text(&value),
            Some(
                "Signing: in_progress\nOrder: sequential\n1. One <one@example.test>: signed (invitation: accepted)\n2. Two <two@example.test>: waiting (invitation: not_sent)"
                    .to_string()
            )
        );
        assert_eq!(lifecycle_text(&json!({"status": "draft"})), None);
    }

    #[test]
    fn each_fault_code_reads_as_its_own_plain_message() {
        let text = |code: &str| {
            let value = serde_json::json!({"lifecycle": {"state": "completed", "signers": [], "attention": code}});
            lifecycle_text(&value).unwrap_or_default()
        };
        let messages =
            ["recipients_mismatch", "filing_failed", "copy_not_sent", "copy_incomplete", "hosted_unavailable", "hosted_erased", "copy_differs"].map(
                |code| {
                    let message = text(code);
                    assert!(!message.contains(code) && message.contains("administrator"), "{message}");
                    message
                },
            );
        assert!(messages[0] != messages[1] && messages[1] != messages[2] && messages[0] != messages[2]);
    }

    #[test]
    fn only_accepted_records_can_open_without_a_pdf() {
        assert!(!requires_document("send_accepted"));
        for status in ["draft", "not_sent", "rejected", "allowance_exhausted", "outcome_unknown", "unknown"] {
            assert!(requires_document(status), "{status}");
        }
    }

    #[test]
    fn only_authoritative_responses_unlock_send_or_pending_mail() {
        use serde_json::json;
        assert_eq!(send_code(200, &json!({"status":"draft"})), None);
        assert_eq!(status_code(503, &json!({"error":"not_sent"})), None);
        assert_eq!(status_code(200, &json!({"status":"not_sent"})), Some("not_sent"));
        assert_eq!(mail_state(200, &json!({"status":"send_accepted","mail":"pending"})), Some("pending"));
        assert_eq!(mail_state(200, &json!({"status":"draft","mail":"pending"})), None);
        assert_eq!(mail_state(503, &json!({"status":"send_accepted","mail":"pending"})), None);
    }

    #[test]
    fn a_copy_is_available_only_for_the_open_filed_request() {
        let mut state = Flow::default();
        state.saved("id".into(), "rev".into(), "send_accepted".into());
        for status in ["in_progress", "completed", "declined"] {
            state.observed(status);
            assert!(!state.copy_available(), "{status}");
        }
        state.observed("filed");
        assert!(state.copy_available());
        // A later status check without an answer does not remove the filed record.
        state.observed("outcome_unknown");
        assert!(state.copy_available());
        state.saved("other".into(), "rev".into(), "send_accepted".into());
        assert!(!state.copy_available(), "another request");
        state.observed("filed");
        assert!(state.observe_http(401, &serde_json::json!({"error": "signed_out"})));
        assert!(!state.copy_available(), "signed out");
    }

    #[test]
    fn only_refused_invitations_of_an_open_request_can_go_again() {
        let reply = |state: &str| {
            serde_json::json!({"lifecycle": {"state": state, "signers": [
                {"slot": 0, "state": "pending", "invitation": "accepted"},
                {"slot": 1, "state": "pending", "invitation": "failed"},
                {"slot": 2, "state": "pending", "invitation": "uncertain"},
                {"slot": 3, "state": "signed", "invitation": "failed"},
            ]}})
        };
        let mut state = Flow::default();
        state.saved("id".into(), "rev".into(), "send_accepted".into());
        assert!(state.refused_invitations().is_empty());
        state.observed_invitations(&reply("in_progress"));
        assert_eq!(state.refused_invitations(), [1]);
        state.observed_invitations(&serde_json::json!({"error": "disconnected"}));
        assert_eq!(state.refused_invitations(), [1], "no answer changes nothing");
        state.observed_invitations(&reply("cancelled"));
        assert!(state.refused_invitations().is_empty());
        state.observed_invitations(&reply("accepted"));
        state.saved("other".into(), "rev".into(), "send_accepted".into());
        assert!(state.refused_invitations().is_empty(), "another request");
    }

    #[test]
    fn review_is_offered_only_when_a_send_may_follow() {
        let mut state = Flow::default();
        assert!(state.review_is_next(), "a new request");
        for (status, unchanged, changed) in [
            ("draft", true, true),
            ("not_sent", true, true),
            ("rejected", false, true),
            ("allowance_exhausted", false, true),
            ("outcome_unknown", false, false),
            ("send_accepted", false, false),
        ] {
            state.saved("id".into(), "rev".into(), status.into());
            assert_eq!(state.review_is_next(), unchanged, "{status}");
            state.edited();
            assert_eq!(state.review_is_next(), changed, "{status}, changed");
        }
        let failed = Flow { unopened: true, ..Flow::default() };
        assert!(!failed.review_is_next(), "a draft that did not open");
    }

    #[test]
    fn lost_send_response_cannot_be_retried_until_durable_not_sent() {
        let mut state = Flow::default();
        state.saved("id".into(), "rev1".into(), "draft".into());
        assert!(state.review("firm".into(), true));
        state.send_started();
        assert!(!state.can_send("firm"));
        state.observed("unrecognized");
        assert!(!state.review("firm".into(), true));
        state.observed("not_sent");
        assert!(state.review("firm".into(), true));
        state.send_started();
        state.observed("rejected");
        assert!(!state.review("firm".into(), true));
        state.saved("id".into(), "rev2".into(), "draft".into());
        assert!(state.review("firm".into(), true));
        state.send_started();
        state.observed("send_accepted");
        assert!(!state.review("firm".into(), true));
        state.observed("draft");
        assert!(!state.review("firm".into(), true));
    }
    #[test]
    fn a_state_after_acceptance_locks_the_request() {
        for status in ["in_progress", "completed", "filed", "declined", "expired", "cancelled"] {
            let mut flow = Flow::default();
            flow.saved("id".into(), "rev".into(), "outcome_unknown".into());
            assert_eq!(status_code(200, &serde_json::json!({ "status": status })), Some(status));
            flow.observed(status);
            assert!(flow.saved.as_ref().is_some_and(|saved| saved.status == "send_accepted"), "{status}");
            assert!(!flow.editable() && !flow.reviewable(), "{status}");
        }
    }
    #[test]
    fn unfinished_plan_check_leaves_the_request_unsent() {
        let reply = serde_json::json!({"error": "plan_check_unavailable"});
        assert_eq!(send_code(503, &reply), Some("plan_check_unavailable"));
        let mut flow = Flow { saved: Some(Saved { id: "a".into(), revision: "b".into(), status: "draft".into() }), ..Flow::default() };
        flow.send_started();
        flow.observed("plan_check_unavailable");
        assert!(flow.editable());
    }
    #[test]
    fn a_busy_service_leaves_the_request_unsent_and_ready_for_review() {
        let reply = serde_json::json!({"error": "service_busy"});
        assert_eq!(send_code(503, &reply), Some("service_busy"));
        let mut flow = Flow::default();
        flow.saved("id".into(), "rev".into(), "draft".into());
        flow.send_started();
        flow.observed("service_busy");
        assert!(flow.saved.as_ref().is_some_and(|saved| saved.status == "not_sent"));
        assert!(flow.editable() && flow.reviewable());
    }
}
