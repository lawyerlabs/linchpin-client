//! Wire tests: the golden fixtures in `vectors/share-v1-wire.json` are the one definition the
//! service, the client and the viewer all load. All data is synthetic.

use super::{CHUNK, file, no_password, rng};
use linchpin_share_workflow::header::Header;
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::strict_json;
use linchpin_share_workflow::wire::*;
use linchpin_share_workflow::workflow::Workflow;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../vectors/share-v1-wire.json")).unwrap()
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap()
}

fn id_of(v: &Value) -> ShareId {
    ShareId::parse(str_of(v, "id")).unwrap()
}

/// Parses `text` strictly as the named type and validates it. Returns the value serialised again.
fn load(ty: &str, text: &str) -> linchpin_share_workflow::Result<Value> {
    macro_rules! go {
        ($($t:ident),*) => {
            match ty {
                $(stringify!($t) => {
                    let body: $t = strict_json::from_str(text)?;
                    body.validate()?;
                    Ok(reserialise(&body))
                })*
                other => panic!("fixture names an unknown type {other}"),
            }
        };
    }
    go!(
        EnrolRequest,
        EnrolResponse,
        RefreshRequest,
        RefreshResponse,
        CreateShareRequest,
        CreateShareResponse,
        CommitRequest,
        CommitResponse,
        ShareList,
        InfoRequest,
        InfoResponse,
        ClaimRequest,
        ClaimResponse,
        ErrorBody
    )
}

fn reserialise<T: Serialize + DeserializeOwned>(body: &T) -> Value {
    serde_json::to_value(body).unwrap()
}

const TYPES: usize = 14;

#[test]
fn every_valid_fixture_round_trips_and_every_invalid_one_is_rejected() {
    let f = fixtures();
    let valid = f["bodies"]["valid"].as_array().unwrap();
    for case in valid {
        let name = str_of(case, "name");
        let out = load(str_of(case, "type"), &case["body"].to_string()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out, case["body"], "{name} changed on the way through the types");
    }
    for case in f["bodies"]["invalid"].as_array().unwrap() {
        let name = str_of(case, "name");
        assert!(load(str_of(case, "type"), str_of(case, "text")).is_err(), "{name} was accepted: {}", str_of(case, "why"));
    }
    let mut seen: Vec<&str> = valid.iter().map(|c| str_of(c, "type")).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), TYPES, "a wire type has no valid fixture");
}

#[test]
fn times_have_one_spelling() {
    let f = fixtures();
    for case in f["times"]["valid"].as_array().unwrap() {
        let text = str_of(case, "text");
        let t = Timestamp::parse(text).unwrap();
        assert_eq!(t.unix(), case["unix"].as_i64().unwrap());
        assert_eq!(t.to_string(), text);
        assert_eq!(Timestamp::from_unix(t.unix()), Some(t));
    }
    for text in f["times"]["invalid"].as_array().unwrap() {
        assert!(Timestamp::parse(text.as_str().unwrap()).is_err(), "accepted {text}");
    }
    assert!(Timestamp::from_unix(-1).is_none());
    assert!(Timestamp::from_unix(253_402_300_800).is_none(), "year 10000");
}

#[test]
fn authorization_headers_are_strict() {
    let f = fixtures();
    let scheme = |s: &Value| if s == "Bearer" { Scheme::Bearer } else { Scheme::Claim };
    for case in f["authorization"]["valid"].as_array().unwrap() {
        let s = scheme(&case["scheme"]);
        let token = parse_authorization(s, str_of(case, "header")).unwrap();
        assert_eq!(token.encode(), str_of(case, "token"));
        assert_eq!(authorization(s, &token), str_of(case, "header"));
    }
    for case in f["authorization"]["invalid"].as_array().unwrap() {
        let header = str_of(case, "header");
        assert!(parse_authorization(scheme(&case["scheme"]), header).is_err(), "accepted {header:?}");
    }
}

#[test]
fn a_token_never_shows_in_debug_output() {
    let token = Token::parse(str_of(&fixtures()["authorization"]["valid"][0], "token")).unwrap();
    assert!(!format!("{token:?}").contains(&token.encode()));
}

#[test]
fn route_builders_match_their_templates_and_the_fixtures() {
    for case in fixtures()["routes"].as_array().unwrap() {
        let id = id_of(case);
        let (i, p) = (case["object"].as_u64().unwrap_or(0) as u32, case["part"].as_u64().unwrap_or(0) as u32);
        let built = match str_of(case, "fn") {
            "share" => route::share(&id),
            "part" => route::part(&id, i, p),
            "commit" => route::commit(&id),
            "viewer" => route::viewer(&id),
            "info" => route::info(&id),
            "claim" => route::claim(&id),
            "object" => route::object(&id, i),
            "complete" => route::complete(&id),
            other => panic!("unknown route builder {other}"),
        };
        assert_eq!(built, str_of(case, "path"));
        let template = match str_of(case, "template") {
            "SHARE" => route::SHARE,
            "PART" => route::PART,
            "COMMIT" => route::COMMIT,
            "VIEWER" => route::VIEWER,
            "INFO" => route::INFO,
            "CLAIM" => route::CLAIM,
            "OBJECT" => route::OBJECT,
            "COMPLETE" => route::COMPLETE,
            other => panic!("unknown route template {other}"),
        };
        let filled = template.replace("{id}", &id.encode()).replace("{i}", &i.to_string()).replace("{p}", &p.to_string());
        assert_eq!(filled, built, "template and builder disagree");
        let base = if built.starts_with("/api/") { route::API } else { route::PUBLIC };
        assert!(built.starts_with(base) || built.starts_with("/s/"));
    }
}

#[test]
fn part_rules_match_the_fixtures() {
    let f = fixtures();
    let parts = &f["parts"];
    assert_eq!(parts["part_bytes"].as_u64(), Some(PART_BYTES));
    for case in parts["spans"].as_array().unwrap() {
        let got = part_span(case["size"].as_u64().unwrap(), case["part"].as_u64().unwrap() as u32);
        match case["offset"].as_u64() {
            Some(offset) => assert_eq!(got, Some(PartSpan { offset, len: case["len"].as_u64().unwrap() }), "{case}"),
            None => assert_eq!(got, None, "{case}"),
        }
    }
    let sizes: Vec<u64> = parts["object_sizes"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    let header = Header::new(None, &sizes);
    for case in parts["checks"].as_array().unwrap() {
        let got = check_part(&header, case["object"].as_u64().unwrap() as u32, case["part"].as_u64().unwrap() as u32, case["len"].as_u64().unwrap());
        let want = str_of(case, "result");
        match got {
            Ok(_) => assert_eq!(want, "ok", "{case}"),
            Err(code) => assert_eq!(serde_json::to_value(code).unwrap(), want, "{case}"),
        }
    }
}

/// The parts a sender cuts and the parts the service accepts come from one rule.
#[test]
fn the_parts_a_sender_cuts_pass_the_check_a_service_makes() {
    let mut wf = Workflow::new();
    wf.set_options(no_password()).unwrap();
    wf.add_file(file("a.bin", 200 * CHUNK + 9, 28)).unwrap();
    wf.review(100 << 20).unwrap();
    let plan = wf.prepare_upload(&mut rng(29)).unwrap();
    for object in 0..plan.object_count() {
        let parts: Vec<&[u8]> = plan.parts(object).collect();
        assert_eq!(parts.len() as u64, part_count(plan.header.objects[object].size));
        for (p, bytes) in parts.iter().enumerate() {
            let span = check_part(&plan.header, object as u32, p as u32, bytes.len() as u64).unwrap();
            assert_eq!(span.len, bytes.len() as u64);
        }
    }
    assert!(plan.parts(1).count() > 1, "the test must cover a multi-part object");
}

/// A synthetic summary with a fresh id and one open whose `ip` is `pad` characters, so its
/// serialised size grows on demand.
fn summary(i: u8, pad: usize) -> ShareSummary {
    ShareSummary {
        share_id: ShareId::random(&mut rng(i)).unwrap().encode(),
        created_at: Timestamp::from_unix(1_700_000_000 + i64::from(i)).unwrap(),
        expires_at: Timestamp::from_unix(1_800_000_000).unwrap(),
        read_once: false,
        has_password: false,
        total_size: 1234,
        state: ShareState::Ready,
        opens: vec![Open { at: Timestamp::from_unix(1_700_000_000).unwrap(), ip: "9".repeat(pad), completed: false }],
    }
}

#[test]
fn a_bounded_list_fits_and_counts_what_it_left_out() {
    let all: Vec<ShareSummary> = (0..100).map(|i| summary(i, 500)).collect();
    let total = all.len();
    let unbounded = serde_json::to_string(&ShareList { shares: all.clone(), omitted: 0 }).unwrap();
    assert!(unbounded.len() > MAX_SHARE_LIST_BYTES, "the fixture must not fit, to exercise bounding");

    let list = ShareList::bounded(all.clone(), total).unwrap();
    let body = serde_json::to_string(&list).unwrap();
    assert!(body.len() <= MAX_SHARE_LIST_BYTES, "{} bytes over the bound", body.len());
    assert!(!list.shares.is_empty() && list.shares.len() < total, "a whole-list fit proves nothing");
    assert_eq!(list.shares, all[..list.shares.len()], "the rows must be the newest-first prefix");
    assert_eq!(list.omitted, total - list.shares.len(), "omitted must be truthful");
    assert_eq!(serde_json::from_str::<ShareList>(&body).unwrap(), list, "the JSON must carry it");

    // The bound is tight: one more summary would push the body over.
    let mut one_more = all.clone();
    one_more.truncate(list.shares.len() + 1);
    let over = ShareList { shares: one_more, omitted: total - list.shares.len() - 1 };
    assert!(serde_json::to_string(&over).unwrap().len() > MAX_SHARE_LIST_BYTES, "the bound is not tight");
}

#[test]
fn a_first_summary_too_big_leaves_an_empty_but_truthful_list() {
    let huge = summary(0, 100 * 1024);
    assert!(serde_json::to_string(&huge).unwrap().len() > MAX_SHARE_LIST_BYTES);

    let list = ShareList::bounded(vec![huge], 1).unwrap();
    assert!(list.shares.is_empty(), "nothing fits, so nothing is kept");
    assert_eq!(list.omitted, 1, "the one share is still counted");
    assert!(serde_json::to_string(&list).unwrap().len() <= MAX_SHARE_LIST_BYTES);
    assert!(list.validate().is_ok());
}

#[test]
fn omitted_counts_shares_the_fetch_cap_never_returned() {
    let all: Vec<ShareSummary> = (0..3).map(|i| summary(i, 0)).collect();
    // Three summaries fit; the sender owns a thousand, so the rest are counted, not lost.
    let list = ShareList::bounded(all.clone(), 1000).unwrap();
    assert_eq!(list.shares, all);
    assert_eq!(list.omitted, 997);
    assert!(serde_json::to_string(&list).unwrap().len() <= MAX_SHARE_LIST_BYTES);
}

#[test]
fn a_list_without_an_omitted_field_reads_as_zero() {
    let list: ShareList = strict_json::from_str(r#"{"shares":[]}"#).unwrap();
    assert_eq!(list.omitted, 0);
    assert!(list.validate().is_ok());
}

#[test]
fn every_expiry_choice_has_a_label_and_unknown_values_have_none() {
    use linchpin_share_workflow::wire::{EXPIRY_CHOICES, EXPIRY_LABELS, expiry_label};
    assert_eq!(EXPIRY_CHOICES.len(), EXPIRY_LABELS.len());
    for (choice, label) in EXPIRY_CHOICES.into_iter().zip(EXPIRY_LABELS) {
        assert_eq!(expiry_label(choice), Some(label));
    }
    assert_eq!(expiry_label(0), None);
    assert_eq!(expiry_label(86401), None);
}
