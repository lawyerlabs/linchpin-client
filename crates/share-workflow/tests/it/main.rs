//! Behaviour tests for the share-v1 envelope and the share workflow. All data is synthetic.

use linchpin_share_workflow::header::Header;
use linchpin_share_workflow::keys::{BaseKey, KdfSet, Password, PasswordKdf, ShareId, ShareKeys, link_proof};
use linchpin_share_workflow::link::Link;
use linchpin_share_workflow::manifest::{Manifest, sanitise, sanitise_all};
use linchpin_share_workflow::stream::{CHUNK, Opener, SEALED_CHUNK, Sealer, open_object, plain_len, seal_object, sealed_len};
use linchpin_share_workflow::workflow::{Options, Recipient, SourceFile, Stage, Workflow};
use linchpin_share_workflow::{Error, Result, password, strict_json};

mod primitive_vectors;
mod wire;

/// A deterministic byte source: each seed gives a different, repeatable stream.
fn rng(seed: u8) -> impl FnMut(&mut [u8]) -> Result<()> {
    let mut state = u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move |buf: &mut [u8]| {
        for b in buf.iter_mut() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *b = (state >> 24) as u8;
        }
        Ok(())
    }
}

fn ids(seed: u8) -> (ShareId, BaseKey) {
    let mut r = rng(seed);
    (ShareId::random(&mut r).unwrap(), BaseKey::random(&mut r).unwrap())
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    let mut v = vec![0u8; len];
    rng(seed)(&mut v).unwrap();
    v
}

fn object_key(seed: u8, index: u32) -> (ShareId, linchpin_share_workflow::keys::ObjectKey) {
    let (id, base) = ids(seed);
    (id, ShareKeys::derive(&id, &base, None).unwrap().object_key(index).unwrap())
}

const SIZES: [usize; 7] = [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK, 3 * CHUNK + 17];

#[test]
fn objects_round_trip_at_chunk_boundaries() {
    let (id, key) = object_key(1, 1);
    for len in SIZES {
        let plain = bytes(len, 2);
        let sealed = seal_object(&key, &id, 1, &plain).unwrap();
        assert_eq!(Some(sealed.len() as u64), sealed_len(len as u64), "length formula at {len}");
        assert_eq!(plain_len(sealed.len() as u64), Some(len as u64), "inverse at {len}");
        assert_eq!(open_object(&key, &id, 1, &sealed).unwrap(), plain, "round trip at {len}");
    }
}

#[test]
fn streaming_matches_whole_object_sealing() {
    let (id, key) = object_key(3, 2);
    for len in SIZES {
        let plain = bytes(len, 4);
        let mut sealer = Sealer::new(&key, &id, 2, len as u64).unwrap();
        let mut streamed = Vec::new();
        let mut pieces = plain.chunks(CHUNK).peekable();
        if pieces.peek().is_none() {
            streamed.extend(sealer.seal_next(&[]).unwrap());
        }
        for piece in pieces {
            streamed.extend(sealer.seal_next(piece).unwrap());
        }
        assert!(sealer.is_done());
        assert_eq!(streamed, seal_object(&key, &id, 2, &plain).unwrap());

        let mut opener = Opener::new(&key, &id, 2, streamed.len() as u64).unwrap();
        let mut opened = Vec::new();
        for piece in streamed.chunks(SEALED_CHUNK) {
            opened.extend(opener.open_next(piece).unwrap());
        }
        opener.finish().unwrap();
        assert_eq!(opened, plain);
    }
}

#[test]
fn every_tamper_fails_to_open() {
    let (id, key) = object_key(5, 1);
    let plain = bytes(2 * CHUNK + 100, 6);
    let sealed = seal_object(&key, &id, 1, &plain).unwrap();

    let mut flipped = sealed.clone();
    flipped[CHUNK + 7] ^= 1;
    let mut swapped = sealed[SEALED_CHUNK..2 * SEALED_CHUNK].to_vec();
    swapped.extend(&sealed[..SEALED_CHUNK]);
    swapped.extend(&sealed[2 * SEALED_CHUNK..]);
    let dropped_last = sealed[..2 * SEALED_CHUNK].to_vec();
    let mut extra = sealed.clone();
    extra.extend(&sealed[SEALED_CHUNK..2 * SEALED_CHUNK]);
    let truncated = sealed[..sealed.len() - 1].to_vec();

    for (what, bad) in [
        ("bit flip", &flipped),
        ("swapped chunks", &swapped),
        ("dropped last chunk", &dropped_last),
        ("extra chunk", &extra),
        ("truncated", &truncated),
    ] {
        assert!(open_object(&key, &id, 1, bad).is_err(), "{what} was accepted");
    }

    let (other_id, other_key) = object_key(7, 1);
    assert!(open_object(&key, &id, 2, &sealed).is_err(), "wrong object index was accepted");
    assert!(open_object(&key, &other_id, 1, &sealed).is_err(), "wrong share id was accepted");
    assert!(open_object(&other_key, &id, 1, &sealed).is_err(), "wrong key was accepted");
}

#[test]
fn streaming_opener_rejects_early_finish() {
    let (id, key) = object_key(8, 1);
    let sealed = seal_object(&key, &id, 1, &bytes(CHUNK + 5, 9)).unwrap();
    let mut opener = Opener::new(&key, &id, 1, sealed.len() as u64).unwrap();
    opener.open_next(&sealed[..SEALED_CHUNK]).unwrap();
    assert!(opener.finish().is_err());
}

#[test]
fn link_proof_ignores_the_password_but_open_proof_and_keys_do_not() {
    let (id, base) = ids(10);
    let kdf = PasswordKdf::random(KdfSet::V1A, &mut rng(11)).unwrap();
    let a = Password::new("alpha-bravo").unwrap();
    let b = Password::new("alpha-brava").unwrap();
    let plain = ShareKeys::derive(&id, &base, None).unwrap();
    let with_a = ShareKeys::derive(&id, &base, Some((&a, &kdf))).unwrap();
    let with_b = ShareKeys::derive(&id, &base, Some((&b, &kdf))).unwrap();

    let l = link_proof(&id, &base).unwrap();
    assert_ne!(l, plain.open_proof().unwrap(), "L and V must differ");
    assert_ne!(with_a.open_proof().unwrap(), with_b.open_proof().unwrap());
    assert_ne!(plain.open_proof().unwrap(), with_a.open_proof().unwrap());

    let sealed = seal_object(&with_a.object_key(1).unwrap(), &id, 1, b"note").unwrap();
    assert!(open_object(&with_b.object_key(1).unwrap(), &id, 1, &sealed).is_err());
    assert!(open_object(&plain.object_key(1).unwrap(), &id, 1, &sealed).is_err());
    // Each object has its own key: the same plaintext seals differently under keys 1 and 2.
    let k1 = seal_object(&with_a.object_key(1).unwrap(), &id, 1, b"note").unwrap();
    let k2 = seal_object(&with_a.object_key(2).unwrap(), &id, 1, b"note").unwrap();
    assert_ne!(k1, k2);
}

fn sample_header() -> Header {
    let kdf = PasswordKdf::random(KdfSet::V1A, &mut rng(12)).unwrap();
    let sizes = [sealed_len(40).unwrap(), sealed_len(CHUNK as u64 + 1).unwrap()];
    Header::new(Some(&kdf), &sizes)
}

#[test]
fn header_accepts_only_the_allowed_parameters() {
    assert!(sample_header().validate().unwrap().is_some());

    let mut cases: Vec<(&str, Header)> = Vec::new();
    for (what, t, m, p) in [
        ("weaker t", 2, 65536, 4),
        ("stronger t", 9, 65536, 4),
        ("less memory", 3, 8192, 4),
        ("more memory", 3, 4 << 20, 4),
        ("other lanes", 3, 65536, 1),
        ("v1-B before G4", 4, 32768, 4),
    ] {
        let mut h = sample_header();
        let kdf = h.kdf.as_mut().unwrap();
        (kdf.t, kdf.m, kdf.p) = (t, m, p);
        cases.push((what, h));
    }
    let mut h = sample_header();
    h.kdf.as_mut().unwrap().alg = "argon2i".into();
    cases.push(("other algorithm", h));
    let mut h = sample_header();
    h.kdf.as_mut().unwrap().salt = "c2hvcnQ".into();
    cases.push(("short salt", h));
    let mut h = sample_header();
    h.chunk = 4096;
    cases.push(("other chunk size", h));
    let mut h = sample_header();
    h.v = 2;
    cases.push(("other version", h));
    let mut h = sample_header();
    h.objects[1].i = 2;
    cases.push(("gap in indexes", h));
    let mut h = sample_header();
    h.objects[1].size = SEALED_CHUNK as u64 + 5;
    cases.push(("impossible ciphertext length", h));
    let mut h = sample_header();
    h.objects.clear();
    cases.push(("no objects", h));

    let large = sealed_len(u64::MAX / 2).unwrap();
    cases.push(("overflowing object total", Header::new(None, &[large, large])));

    for (what, h) in cases {
        assert!(h.validate().is_err(), "{what} was accepted");
    }
}

#[test]
fn header_must_match_the_manifest() {
    let manifest = |sizes: &[u64]| Manifest {
        note: String::new(),
        files: sizes
            .iter()
            .enumerate()
            .map(|(k, &size)| linchpin_share_workflow::manifest::FileEntry {
                name: format!("f{k}.txt"),
                size,
                media_type: "text/plain".into(),
                sha256: "0".repeat(64),
            })
            .collect(),
    };
    let h = sample_header(); // one file of CHUNK + 1 bytes
    h.check_against(&manifest(&[CHUNK as u64 + 1])).unwrap();
    assert!(h.check_against(&manifest(&[CHUNK as u64])).is_err(), "size mismatch was accepted");
    assert!(h.check_against(&manifest(&[])).is_err(), "dropped file was accepted");
    assert!(h.check_against(&manifest(&[CHUNK as u64 + 1, 1])).is_err(), "extra file was accepted");
}

#[test]
fn strict_json_rejects_duplicate_and_unknown_keys() {
    let good = serde_json::to_string(&sample_header()).unwrap();
    assert!(strict_json::from_str::<Header>(&good).is_ok());
    let dup = good.replacen("\"v\":1", "\"v\":1,\"v\":1", 1);
    assert!(matches!(strict_json::from_str::<Header>(&dup), Err(Error::Json(_))), "duplicate key");
    let unknown = good.replacen("\"v\":1", "\"v\":1,\"extra\":true", 1);
    assert!(strict_json::from_str::<Header>(&unknown).is_err(), "unknown key");
    let nested = r#"{"note":"","files":[{"name":"a","name":"b","size":0,"media_type":"x","sha256":"00"}]}"#;
    assert!(strict_json::from_str::<Manifest>(nested).is_err(), "nested duplicate key");
}

/// Hostile names from senders: none may escape the download folder, hide its extension or
/// collide with another file.
#[test]
fn hostile_file_names_are_made_safe() {
    let hostile = [
        "../../etc/passwd",
        "/abs/path.txt",
        "C:\\Windows\\win.ini",
        "report.pdf:stream",
        "CON",
        "com1.txt",
        "Lpt9.log",
        "nul.tar.gz",
        ".",
        "..",
        "",
        "   ",
        "trailing dots...",
        "bell\u{7}tab\tname.txt",
        "c1\u{85}control.txt",
        "invoice\u{202e}fdp.exe",
        "zero\u{200b}width\u{2066}iso.txt",
        "word\u{2060}joiner\u{feff}bom.txt",
        "report\u{200b}.pdf",
        "nul\0byte.txt",
        &"x".repeat(500),
        &format!("{}.docx", "y".repeat(400)),
        "Report.PDF",
        "report.pdf",
        "report.pdf",
    ];
    let safe = sanitise_all(hostile.iter().copied());
    assert_eq!(safe.len(), hostile.len());
    let mut lower: Vec<String> = safe.iter().map(|s| s.to_lowercase()).collect();
    lower.sort();
    lower.dedup();
    assert_eq!(lower.len(), safe.len(), "names collide: {safe:?}");
    for name in &safe {
        assert!(!name.is_empty() && name.len() <= 200, "bad length: {name:?}");
        assert!(!name.contains(['/', '\\', ':', '\0']), "separator kept: {name:?}");
        assert!(
            !name.chars().any(|c| c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2060}' | '\u{feff}')),
            "control kept: {name:?}"
        );
        assert!(name != "." && name != ".." && !name.ends_with(['.', ' ']), "dot name: {name:?}");
        let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
        assert!(!matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "LPT9"), "reserved: {name:?}");
    }
    // Joiners that scripts need must survive: Persian "mi\u{200c}khaham" and a family emoji.
    for kept in ["\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}.txt", "\u{1f468}\u{200d}\u{1f469}.png"] {
        assert_eq!(sanitise(kept).as_deref(), Some(kept), "needed joiner removed");
    }
    let long_ext = sanitise(&format!("{}.docx", "y".repeat(400))).unwrap();
    assert!(long_ext.ends_with(".docx"), "extension lost when cutting: {long_ext}");
}

#[test]
fn links_round_trip_and_bad_links_are_rejected() {
    let (id, key) = ids(13);
    let link = Link { origin: "https://share.example.test".into(), id, key };
    let text = link.format();
    assert_eq!(Link::parse(&text).unwrap(), link);
    assert!(Link::parse(&text.replace("https://share.example.test", "http://127.0.0.1:8080")).is_ok());

    let fragment = text.split_once('#').unwrap().1.to_owned();
    for bad in [
        text.replace("https://", "http://"),
        text.replace("#1.", "#2."),
        text.replace("#1.", "#"),
        text.split_once('#').unwrap().0.to_owned(),
        format!("{}x", text),
        text.replacen("/s/", "/s/x", 1),
        format!("https://user@share.example.test/s/{}#{fragment}", id.encode()),
        format!("javascript:alert(1)/s/{}#{fragment}", id.encode()),
    ] {
        assert!(Link::parse(&bad).is_err(), "accepted {bad}");
    }
}

#[test]
fn generated_passwords_are_long_and_typeable() {
    let mut r = rng(14);
    let a = password::generate(&mut r).unwrap();
    let b = password::generate(&mut r).unwrap();
    assert_ne!(a.expose(), b.expose());
    for pw in [&a, &b] {
        let symbols: String = pw.expose().chars().filter(|&c| c != '-').collect();
        assert!(symbols.len() as u32 * 5 >= password::ENTROPY_BITS, "too short: {}", pw.expose());
        assert!(symbols.chars().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()));
        assert!(!symbols.contains(['i', 'l', 'o', 'u']), "ambiguous letter: {}", pw.expose());
    }
}

fn file(name: &str, len: usize, seed: u8) -> SourceFile {
    SourceFile { name: name.into(), media_type: "application/octet-stream".into(), bytes: bytes(len, seed) }
}

fn no_password() -> Options {
    Options { password: None, ..Options::default() }
}

#[test]
fn any_edit_clears_the_review() {
    let mut wf = Workflow::new();
    wf.add_file(file("a.bin", 10, 20)).unwrap();
    wf.review(100 << 20).unwrap();
    assert!(matches!(wf.stage(), Stage::Reviewed(_)));
    wf.set_note("changed").unwrap();
    assert!(matches!(wf.stage(), Stage::Composing));
    assert!(wf.prepare_upload(&mut rng(21)).is_err(), "upload without a fresh review");
}

#[test]
fn review_enforces_the_firm_limit() {
    let mut wf = Workflow::new();
    wf.add_file(file("big.bin", 2048, 22)).unwrap();
    assert!(wf.review(1024).is_err());
    assert!(wf.review(4096).is_ok());
}

#[test]
fn a_retry_repeats_the_same_upload() {
    let mut wf = Workflow::new();
    wf.set_options(no_password()).unwrap();
    wf.add_file(file("a.bin", CHUNK + 3, 23)).unwrap();
    wf.review(100 << 20).unwrap();
    let first = wf.prepare_upload(&mut rng(24)).unwrap().create_request();
    wf.failed().unwrap();
    let again = wf.retry().unwrap().create_request();
    assert_eq!(serde_json::to_string(&first).unwrap(), serde_json::to_string(&again).unwrap());
    assert!(wf.add_file(file("b.bin", 1, 25)).is_err(), "edit during upload");
}

#[test]
fn parts_cover_each_object_in_whole_chunks() {
    let mut wf = Workflow::new();
    wf.set_options(no_password()).unwrap();
    wf.add_file(file("a.bin", 200 * CHUNK + 9, 26)).unwrap();
    wf.review(100 << 20).unwrap();
    let plan = wf.prepare_upload(&mut rng(27)).unwrap();
    let parts: Vec<&[u8]> = plan.parts(1).collect();
    assert!(parts.len() > 1);
    for p in &parts[..parts.len() - 1] {
        assert_eq!(p.len() % SEALED_CHUNK, 0, "a part splits a chunk");
    }
    let total: usize = parts.iter().map(|p| p.len()).sum();
    assert_eq!(Some(total as u64), plan.header.objects.get(1).map(|o| o.size));
}

/// The full path: compose, review, encrypt, then open as the recipient from the link alone.
fn send_and_open(options: Options, password: Option<&Password>) -> std::result::Result<(), Error> {
    let files = [file("Brief.docx", 3 * CHUNK + 1, 30), file("empty.txt", 0, 31)];
    let mut wf = Workflow::new();
    wf.set_options(options).unwrap();
    wf.set_note("Synthetic note for testing.").unwrap();
    for f in &files {
        wf.add_file(f.clone()).unwrap();
    }
    wf.review(100 << 20).unwrap();
    let plan = wf.prepare_upload(&mut rng(32)).unwrap();
    let header: Header = strict_json::from_str(&serde_json::to_string(&plan.header).unwrap()).unwrap();
    let objects: Vec<Vec<u8>> = (0..plan.object_count()).map(|i| plan.parts(i).flatten().copied().collect()).collect();
    let sent_link_proof = plan.link_proof.clone();
    let sent_open_proof = plan.open_proof.clone();
    let link = Link::parse(&wf.committed("https://share.example.test").unwrap().format()).unwrap();

    assert_eq!(Recipient::link_proof(&link).unwrap(), sent_link_proof);
    let recipient = Recipient::new(&link, &header, password)?;
    if recipient.open_proof != sent_open_proof {
        return Err(Error::Decrypt);
    }
    let manifest = recipient.manifest(&header, &objects[0])?;
    assert_eq!(manifest.note, "Synthetic note for testing.");
    for (k, f) in files.iter().enumerate() {
        let index = k as u32 + 1;
        assert_eq!(recipient.file(&manifest, index, &objects[k + 1])?, f.bytes);
    }
    assert!(recipient.file(&manifest, 1, &objects[2]).is_err(), "object moved between files");
    Ok(())
}

#[test]
fn recipient_opens_what_the_sender_reviewed() {
    send_and_open(no_password(), None).unwrap();
}

#[test]
fn password_share_opens_only_with_the_right_password() {
    let pw = password::generate(&mut rng(33)).unwrap();
    let options = Options { password: Some(pw.clone()), ..Options::default() };
    send_and_open(options.clone(), Some(&pw)).unwrap();
    let wrong = Password::new("0000-0000-0000-0000").unwrap();
    assert!(send_and_open(options.clone(), Some(&wrong)).is_err());
    assert!(send_and_open(options, None).is_err());
}

/// Fixed bytes for the known-answer vectors: `start`, `start + 1`, ...
fn counting<const N: usize>(start: u8) -> [u8; N] {
    std::array::from_fn(|i| start.wrapping_add(i as u8))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Computes the share-v1 known-answer vectors from fixed inputs. Long plaintexts are byte
/// `i mod 251` at position `i`; for them only the length and SHA-256 of the ciphertext are given.
fn compute_vectors() -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let id = ShareId::parse(&b64(&counting::<16>(0x00))).unwrap();
    let base = BaseKey::parse(&b64(&counting::<32>(0x20))).unwrap();
    let salt = counting::<16>(0x40);
    let pw = Password::new("abcd-efgh-jkmn-pqrs").unwrap();
    let kdf = PasswordKdf { set: KdfSet::V1A, salt };
    let long: Vec<u8> = (0..CHUNK + 1).map(|i| (i % 251) as u8).collect();

    let mut cases = Vec::new();
    for (name, password) in [("no password", None), ("password, argon2id v1-A", Some((&pw, &kdf)))] {
        let keys = ShareKeys::derive(&id, &base, password).unwrap();
        let mut objects = Vec::new();
        for (index, plain) in [(0u32, b"{}".to_vec()), (1, Vec::new()), (2, b"hello".to_vec()), (3, long.clone())] {
            let sealed = seal_object(&keys.object_key(index).unwrap(), &id, index, &plain).unwrap();
            let mut o = serde_json::json!({
                "index": index,
                "plaintext_len": plain.len(),
                "sealed_len": sealed.len(),
                "sealed_sha256": hex(&Sha256::digest(&sealed)),
            });
            if plain.len() < 64 {
                o["plaintext_hex"] = hex(&plain).into();
                o["sealed_hex"] = hex(&sealed).into();
            }
            objects.push(o);
        }
        cases.push(serde_json::json!({
            "name": name,
            "password": password.map(|(p, _)| p.expose().to_owned()),
            "kdf": password.map(|(_, k)| { let (t, m, p) = k.set.params(); serde_json::json!({"alg": "argon2id", "t": t, "m": m, "p": p, "salt": b64(&k.salt)}) }),
            "link_proof": link_proof(&id, &base).unwrap().encode(),
            "open_proof": keys.open_proof().unwrap().encode(),
            "objects": objects,
        }));
    }
    serde_json::json!({
        "about": "share-v1 known-answer vectors (contract §1). Synthetic inputs. Long plaintexts are byte i mod 251 at position i.",
        "share_id": id.encode(),
        "base_key": base.encode(),
        "link": Link { origin: "https://share.example.test".into(), id, key: base.clone() }.format(),
        "cases": cases,
    })
}

#[test]
fn invalid_link_error_uses_the_product_name_with_a_space() {
    let message = Error::InvalidLink.to_string();
    assert!(message.contains("Linchpin Share"), "{message}");
    assert!(!message.contains("LinchpinShare"), "{message}");
}

/// The wire bytes must not change within envelope version 1: other implementations (the WASM
/// viewer, later clients) check themselves against this file.
#[test]
fn known_answer_vectors_are_stable() {
    let expected: serde_json::Value = serde_json::from_str(include_str!("../vectors/share-v1.json")).unwrap();
    let computed = compute_vectors();
    assert!(expected == computed, "share-v1 output changed. Computed vectors:\n{}", serde_json::to_string_pretty(&computed).unwrap());
}
