//! The pure half of the share module: the publish steps, the transport trait they run over, and
//! the plain-English stop texts. No `web-sys`, so the unit tests run natively. Every message is
//! fixed text: never a link, key, password or file name.

use linchpin_share_workflow::RandomSource;
use linchpin_share_workflow::strict_json;
use linchpin_share_workflow::wire::{CommitRequest, CommitResponse, CreateShareResponse, ShareState};
use linchpin_share_workflow::workflow::{Stage, UploadPlan, Workflow};
use std::future::Future;

/// The proxy's share collection route, as the browser calls it.
pub const SHARES: &str = "/app/share/api/shares";

/// One reply the proxy returned: the status and the bounded body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// The browser's calls to the proxy. `Err(())` means no usable reply arrived: the request may or
/// may not have reached the server. Every caller treats it the same way.
pub trait Transport {
    fn post_json(&self, path: &str, body: &[u8]) -> impl Future<Output = Result<Reply, ()>>;
    fn put_part(&self, path: &str, bytes: &[u8]) -> impl Future<Output = Result<Reply, ()>>;
    fn delete(&self, path: &str) -> impl Future<Output = Result<Reply, ()>>;
}

/// Why publishing stopped. Only `retryable()` says whether the user may press Retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Allowance,
    SignedOut,
    Refused,
    TooLarge,
    RateLimited,
    Retry,
}

impl Stop {
    pub fn retryable(self) -> bool {
        matches!(self, Stop::Allowance | Stop::RateLimited | Stop::Retry)
    }

    /// The plain-English status for this stop.
    pub fn message(self) -> &'static str {
        match self {
            Stop::Allowance => "Your firm has used this month's free shares. Nothing was published. An administrator can activate a plan in Admin.",
            Stop::SignedOut => "Your session ended. Sign in again, then start over.",
            Stop::Refused => "Share refused this request. Ask an administrator to check your Share access.",
            Stop::TooLarge => "These files are over the size Share accepts.",
            Stop::RateLimited => {
                "Share is busy, or too many uploads are unfinished. Wait a minute, then press Retry. If it stops again, open Sent in a new tab and delete an upload that says Still uploading."
            }
            Stop::Retry => "The upload did not finish. Press Retry; nothing will be sent twice.",
        }
    }
}

/// The recipient link of a published share. It exists only in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub link: String,
}

/// Encrypts and publishes the reviewed share in `workflow`, or repeats a failed publish. On a
/// stop the workflow keeps its plan (`Failed`, or `Reviewed` before any upload), so Retry repeats
/// it exactly. `origin` is the recipient site origin, such as `https://share.example.com`.
///
/// `commit_open` belongs to the workflow and starts `false`. It becomes `true` when a commit is
/// sent, because the share may then be published even if no reply says so.
pub async fn publish<T: Transport>(
    workflow: &mut Workflow,
    transport: &T,
    origin: &str,
    rng: RandomSource<'_>,
    commit_open: &mut bool,
) -> Result<Published, Stop> {
    let retry = matches!(workflow.stage(), Stage::Failed(_));
    match workflow.stage() {
        Stage::Reviewed(_) => workflow.prepare_upload(rng).map(drop).map_err(|_| Stop::Retry)?,
        Stage::Failed(_) => workflow.retry().map(drop).map_err(|_| Stop::Retry)?,
        _ => return Err(Stop::Retry),
    };
    let uploaded = match workflow.stage() {
        Stage::Uploading(plan) => put_share(plan, transport, retry, commit_open).await,
        _ => Err(Stop::Retry),
    };
    match uploaded {
        Ok(()) => {
            let link = workflow.committed(origin).map(|link| link.format()).map_err(|_| Stop::Retry)?;
            Ok(Published { link })
        }
        Err(stop) => {
            let _ = workflow.failed();
            Err(stop)
        }
    }
}

const MAY_BE_PUBLISHED: &str = "This share may already be published, so it was not deleted. Check Sent.";
const NOT_CANCELLED: &str = "The upload may not be cancelled. Open Sent and delete the one that says Still uploading.";

/// Cancels a failed publish before the page drops its plan, so it does not hold a place among
/// the unfinished uploads. Call it only when Retry is given up. A share whose commit was sent is
/// never deleted here. Returns what to tell the sender, if anything.
pub async fn abandon<T: Transport>(workflow: &Workflow, commit_open: bool, transport: &T) -> Option<&'static str> {
    let Stage::Failed(plan) = workflow.stage() else { return None };
    if commit_open {
        return Some(MAY_BE_PUBLISHED);
    }
    match transport.delete(&format!("{SHARES}/{}", plan.id.encode())).await {
        // `404`: the create never stored it.
        Ok(Reply { status: 204 | 404, .. }) => None,
        _ => Some(NOT_CANCELLED),
    }
}

/// Creates the share, uploads every part and commits it, as `share-client` does.
async fn put_share<T: Transport>(plan: &UploadPlan, transport: &T, retry: bool, commit_open: &mut bool) -> Result<(), Stop> {
    let id = plan.id.encode();
    let create = serde_json::to_vec(&plan.create_request()).map_err(|_| Stop::Retry)?;
    let created: CreateShareResponse = decode(transport.post_json(SHARES, &create).await, &[200, 201])?;
    created.validate().map_err(|_| Stop::Retry)?;
    if created.share_id != id {
        return Err(Stop::Retry);
    }
    match created.state {
        ShareState::Uploading => {
            for object in 0..plan.object_count() {
                for (part, bytes) in plan.parts(object).enumerate() {
                    let path = format!("{SHARES}/{id}/objects/{object}/parts/{part}");
                    match transport.put_part(&path, bytes).await {
                        Ok(Reply { status: 204, .. }) => {}
                        // On an explicit retry a write-once part may already be stored after a
                        // lost response. It must not be replaced, so the conflict is accepted.
                        Ok(Reply { status: 409, body }) if retry && code_of(&body).as_deref() == Some("conflict") => {}
                        other => return Err(stop_for(other)),
                    }
                }
            }
        }
        // A lost commit response leaves the client Failed while the service is Ready. Reconfirm
        // the idempotent commit instead of sending parts after commit.
        ShareState::Ready if retry => {}
        _ => return Err(Stop::Retry),
    }
    let commit = serde_json::to_vec(&CommitRequest { idempotency_key: plan.idempotency_key_text() }).map_err(|_| Stop::Retry)?;
    *commit_open = true;
    let reply = transport.post_json(&format!("{SHARES}/{id}/commit"), &commit).await;
    let committed: CommitResponse = decode(reply, &[200]).inspect_err(|stop| {
        // Only the allowance refusal proves that nothing was published.
        if *stop == Stop::Allowance {
            *commit_open = false;
        }
    })?;
    committed.validate().map_err(|_| Stop::Retry)?;
    if committed.share_id != id || committed.state != ShareState::Ready {
        return Err(Stop::Retry);
    }
    Ok(())
}

/// Decodes a reply with one of the expected statuses. Any other reply is a stop.
fn decode<T: serde::de::DeserializeOwned>(reply: Result<Reply, ()>, expected: &[u16]) -> Result<T, Stop> {
    let reply = match reply {
        Ok(reply) if expected.contains(&reply.status) => reply,
        other => return Err(stop_for(other)),
    };
    strict_json::from_slice(&reply.body).map_err(|_| Stop::Retry)
}

/// The error code of a body `{"error":"<code>"}`, the shape of both Share's and the proxy's errors.
fn code_of(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = strict_json::from_slice(body).ok()?;
    value.get("error")?.as_str().map(str::to_owned)
}

/// The stop for a reply that was not the expected one. No reply, or no known code, is a retryable
/// failure.
fn stop_for(reply: Result<Reply, ()>) -> Stop {
    let Ok(reply) = reply else { return Stop::Retry };
    match code_of(&reply.body).as_deref() {
        Some("allowance_exceeded") => Stop::Allowance,
        Some("signed_out") => Stop::SignedOut,
        Some("forbidden" | "forbidden_origin" | "not_available") if reply.status == 403 || reply.status == 404 => Stop::Refused,
        Some("too_large") if reply.status == 413 => Stop::TooLarge,
        Some("rate_limited") if reply.status == 429 => Stop::RateLimited,
        _ => Stop::Retry,
    }
}

pub use linchpin_share_workflow::wire::size_label;

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_share_workflow::workflow::{Options, SourceFile};
    use std::cell::RefCell;

    type Test<T = ()> = std::result::Result<T, String>;

    /// A deterministic random source. The same seed gives the same share ID, so a test can name
    /// the ID a publish will use before it runs.
    fn seeded(seed: u8) -> impl FnMut(&mut [u8]) -> linchpin_share_workflow::Result<()> {
        let mut next = seed;
        move |buf: &mut [u8]| {
            for b in buf.iter_mut() {
                *b = next;
                next = next.wrapping_add(7);
            }
            Ok(())
        }
    }

    /// A reviewed one-file workflow with a note, so the review is never empty.
    fn reviewed(bytes: usize) -> Test<Workflow> {
        let mut w = Workflow::new();
        w.add_file(SourceFile { name: "a.bin".into(), media_type: "application/octet-stream".into(), bytes: vec![7; bytes] })
            .map_err(|e| e.to_string())?;
        w.set_note("note").map_err(|e| e.to_string())?;
        w.set_options(Options { expires_in_secs: 3600, read_once: false, password: None }).map_err(|e| e.to_string())?;
        w.review(linchpin_share_workflow::manifest::MAX_TOTAL).map_err(|e| e.to_string())?;
        Ok(w)
    }

    /// The share ID a workflow built with `seed` will use.
    fn id_for(bytes: usize, seed: u8) -> Test<String> {
        let mut w = reviewed(bytes)?;
        let mut rng = seeded(seed);
        let plan = w.prepare_upload(&mut rng).map_err(|e| e.to_string())?;
        Ok(plan.id.encode())
    }

    /// Scripts replies in order and records every call. Parts default to 204.
    #[derive(Default)]
    struct Fake {
        posts: RefCell<Vec<String>>,
        puts: RefCell<Vec<String>>,
        deletes: RefCell<Vec<String>>,
        delete_replies: RefCell<Vec<Result<Reply, ()>>>,
        post_replies: RefCell<Vec<Result<Reply, ()>>>,
        put_replies: RefCell<Vec<Result<Reply, ()>>>,
    }

    impl Transport for Fake {
        async fn delete(&self, path: &str) -> Result<Reply, ()> {
            self.deletes.borrow_mut().push(path.to_owned());
            let mut replies = self.delete_replies.borrow_mut();
            if replies.is_empty() { Ok(Reply { status: 204, body: Vec::new() }) } else { replies.remove(0) }
        }
        async fn post_json(&self, path: &str, _body: &[u8]) -> Result<Reply, ()> {
            self.posts.borrow_mut().push(path.to_owned());
            self.post_replies.borrow_mut().remove(0)
        }
        async fn put_part(&self, path: &str, _bytes: &[u8]) -> Result<Reply, ()> {
            self.puts.borrow_mut().push(path.to_owned());
            let mut replies = self.put_replies.borrow_mut();
            if replies.is_empty() { Ok(Reply { status: 204, body: Vec::new() }) } else { replies.remove(0) }
        }
    }

    fn reply(status: u16, body: &str) -> Result<Reply, ()> {
        Ok(Reply { status, body: body.as_bytes().to_vec() })
    }

    fn created(id: &str, state: &str) -> Result<Reply, ()> {
        reply(201, &format!(r#"{{"share_id":"{id}","state":"{state}"}}"#))
    }

    fn committed(id: &str) -> Result<Reply, ()> {
        reply(200, &format!(r#"{{"share_id":"{id}","state":"ready","expires_at":"1970-01-01T00:00:00Z"}}"#))
    }

    fn block_on<F: Future>(f: F) -> F::Output {
        pollster::block_on(f)
    }

    #[test]
    fn stops_have_the_contract_retry_rules() {
        assert!(Stop::Allowance.retryable());
        assert!(Stop::Retry.retryable());
        assert!(!Stop::SignedOut.retryable());
        assert!(!Stop::Refused.retryable());
        assert!(!Stop::TooLarge.retryable());
        assert_eq!(Stop::SignedOut.message(), "Your session ended. Sign in again, then start over.");
    }

    #[test]
    fn size_labels_are_1000_based() {
        assert_eq!(size_label(999), "999 B");
        assert_eq!(size_label(12_000), "12 KB");
        assert_eq!(size_label(1_500_000), "1.5 MB");
    }

    #[test]
    fn full_publish_creates_then_uploads_then_commits() -> Test {
        let id = id_for(10, 1)?;
        let mut w = reviewed(10)?;
        let fake = Fake { post_replies: RefCell::new(vec![created(&id, "uploading"), committed(&id)]), ..Fake::default() };
        let mut rng = seeded(1);
        let published = block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut false)).map_err(|s| format!("{s:?}"))?;
        assert!(published.link.starts_with(&format!("https://share.example.com/s/{id}#1.")), "origin, id, then the key fragment");
        assert!(published.link.len() > format!("https://share.example.com/s/{id}#1.").len(), "the key is present");
        assert_eq!(fake.posts.borrow().as_slice(), [SHARES.to_owned(), format!("{SHARES}/{id}/commit")]);
        assert_eq!(fake.puts.borrow().len(), 2, "one manifest part and one file part");
        Ok(())
    }

    #[test]
    fn allowance_at_commit_stops_and_keeps_the_plan() -> Test {
        let id = id_for(10, 1)?;
        let mut w = reviewed(10)?;
        let fake =
            Fake { post_replies: RefCell::new(vec![created(&id, "uploading"), reply(429, r#"{"error":"allowance_exceeded"}"#)]), ..Fake::default() };
        let mut rng = seeded(1);
        let stop = block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut false)).err().ok_or("published")?;
        assert_eq!(stop, Stop::Allowance);
        assert!(stop.retryable());
        assert!(matches!(w.stage(), Stage::Failed(_)), "the plan stays for Retry");
        Ok(())
    }

    #[test]
    fn lost_commit_then_retry_skips_parts_and_keeps_the_share_id() -> Test {
        let id = id_for(10, 1)?;
        let mut w = reviewed(10)?;
        let mut rng = seeded(1);
        let first = Fake { post_replies: RefCell::new(vec![created(&id, "uploading"), Err(())]), ..Fake::default() };
        assert_eq!(block_on(publish(&mut w, &first, "https://share.example.com", &mut rng, &mut false)).err(), Some(Stop::Retry));
        let second = Fake { post_replies: RefCell::new(vec![created(&id, "ready"), committed(&id)]), ..Fake::default() };
        let published = block_on(publish(&mut w, &second, "https://share.example.com", &mut rng, &mut false)).map_err(|s| format!("{s:?}"))?;
        assert!(published.link.contains(&format!("/s/{id}#")));
        assert!(second.puts.borrow().is_empty(), "no part is sent once the service is Ready");
        assert_eq!(second.posts.borrow().len(), 2, "create then commit");
        Ok(())
    }

    #[test]
    fn a_conflict_on_a_part_is_accepted_only_on_retry() -> Test {
        let id = id_for(10, 1)?;
        let conflict = || reply(409, r#"{"error":"conflict"}"#);

        // First attempt: a conflict is a stop, not a success.
        let mut w = reviewed(10)?;
        let mut rng = seeded(1);
        let strict =
            Fake { post_replies: RefCell::new(vec![created(&id, "uploading")]), put_replies: RefCell::new(vec![conflict()]), ..Fake::default() };
        assert_eq!(block_on(publish(&mut w, &strict, "https://share.example.com", &mut rng, &mut false)).err(), Some(Stop::Retry));

        // Interrupted part, then Retry: the same conflict is now accepted and the share commits.
        let mut w = reviewed(10)?;
        let mut rng = seeded(1);
        let interrupted =
            Fake { post_replies: RefCell::new(vec![created(&id, "uploading")]), put_replies: RefCell::new(vec![Err(())]), ..Fake::default() };
        assert!(block_on(publish(&mut w, &interrupted, "https://share.example.com", &mut rng, &mut false)).is_err());
        let retry = Fake {
            post_replies: RefCell::new(vec![created(&id, "uploading"), committed(&id)]),
            put_replies: RefCell::new(vec![conflict()]),
            ..Fake::default()
        };
        block_on(publish(&mut w, &retry, "https://share.example.com", &mut rng, &mut false)).map_err(|s| format!("{s:?}"))?;
        Ok(())
    }

    #[test]
    fn unauthorized_is_signed_out_and_not_retryable() -> Test {
        let mut w = reviewed(10)?;
        let mut rng = seeded(1);
        let fake = Fake { post_replies: RefCell::new(vec![reply(401, r#"{"error":"signed_out"}"#)]), ..Fake::default() };
        let stop = block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut false)).err().ok_or("published")?;
        assert_eq!(stop, Stop::SignedOut);
        assert!(!stop.retryable());
        Ok(())
    }

    #[test]
    fn rate_limited_names_both_causes_and_can_be_retried() -> Test {
        let mut w = reviewed(10)?;
        let mut rng = seeded(1);
        let fake = Fake { post_replies: RefCell::new(vec![reply(429, r#"{"error":"rate_limited"}"#)]), ..Fake::default() };
        let stop = block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut false)).err().ok_or("published")?;
        assert_eq!(stop, Stop::RateLimited);
        assert!(stop.retryable());
        let text = stop.message();
        assert!(text.contains("busy") && text.contains("unfinished") && text.contains("Sent in a new tab"), "{text}");
        Ok(())
    }

    #[test]
    fn dropping_a_failed_publish_cancels_it_and_nothing_else() -> Test {
        let id = id_for(10, 1)?;
        let fake = Fake { post_replies: RefCell::new(vec![created(&id, "uploading")]), put_replies: RefCell::new(vec![Err(())]), ..Fake::default() };
        // A review that was never published has nothing to cancel.
        let mut w = reviewed(10)?;
        assert_eq!(block_on(abandon(&w, false, &fake)), None);
        assert!(fake.deletes.borrow().is_empty());
        let (mut rng, mut commit_open) = (seeded(1), false);
        assert!(block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut commit_open)).is_err());
        assert_eq!(block_on(abandon(&w, commit_open, &fake)), None);
        assert_eq!(fake.deletes.borrow().as_slice(), [format!("{SHARES}/{id}")]);
        Ok(())
    }

    #[test]
    fn a_commit_with_no_reply_is_never_deleted() -> Test {
        let id = id_for(10, 1)?;
        let mut w = reviewed(10)?;
        let (mut rng, mut commit_open) = (seeded(1), false);
        let lost = Fake { post_replies: RefCell::new(vec![created(&id, "uploading"), Err(())]), ..Fake::default() };
        assert!(block_on(publish(&mut w, &lost, "https://share.example.com", &mut rng, &mut commit_open)).is_err());
        // A Retry that stops before its commit does not change that.
        let refused = Fake { post_replies: RefCell::new(vec![reply(429, r#"{"error":"rate_limited"}"#)]), ..Fake::default() };
        assert!(block_on(publish(&mut w, &refused, "https://share.example.com", &mut rng, &mut commit_open)).is_err());
        let text = block_on(abandon(&w, commit_open, &refused)).ok_or("no message")?;
        assert!(refused.deletes.borrow().is_empty());
        assert!(text.contains("may already be published") && text.contains("Sent"), "{text}");
        Ok(())
    }

    #[test]
    fn a_commit_the_allowance_refused_is_cancelled() -> Test {
        let id = id_for(10, 1)?;
        let mut w = reviewed(10)?;
        let (mut rng, mut commit_open) = (seeded(1), false);
        let fake =
            Fake { post_replies: RefCell::new(vec![created(&id, "uploading"), reply(429, r#"{"error":"allowance_exceeded"}"#)]), ..Fake::default() };
        assert!(block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut commit_open)).is_err());
        assert_eq!(block_on(abandon(&w, commit_open, &fake)), None);
        assert_eq!(fake.deletes.borrow().len(), 1);
        Ok(())
    }

    #[test]
    fn a_cancel_that_fails_names_sent() -> Test {
        let id = id_for(10, 1)?;
        for (answer, told) in [
            (Err(()), true),
            (reply(503, r#"{"error":"disconnected"}"#), true),
            // The create was refused, so there is nothing to delete.
            (reply(404, r#"{"error":"not_available"}"#), false),
        ] {
            let mut w = reviewed(10)?;
            let mut rng = seeded(1);
            let fake = Fake {
                post_replies: RefCell::new(vec![created(&id, "uploading")]),
                put_replies: RefCell::new(vec![Err(())]),
                delete_replies: RefCell::new(vec![answer]),
                ..Fake::default()
            };
            assert!(block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut false)).is_err());
            let text = block_on(abandon(&w, false, &fake));
            assert_eq!(text.is_some(), told);
            assert!(text.is_none_or(|t| t.contains("Sent")));
        }
        Ok(())
    }

    #[test]
    fn a_nine_mib_file_sends_one_manifest_part_and_two_file_parts() -> Test {
        // The sealed file exceeds one PART_BYTES part, so it needs two parts. The manifest is one.
        let nine_mib = 9 * 1024 * 1024;
        let id = id_for(nine_mib, 1)?;
        let mut w = reviewed(nine_mib)?;
        let mut rng = seeded(1);
        let fake = Fake { post_replies: RefCell::new(vec![created(&id, "uploading"), committed(&id)]), ..Fake::default() };
        block_on(publish(&mut w, &fake, "https://share.example.com", &mut rng, &mut false)).map_err(|s| format!("{s:?}"))?;
        assert_eq!(fake.puts.borrow().len(), 3);
        Ok(())
    }
}
