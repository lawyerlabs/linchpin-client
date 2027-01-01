//! Original synthetic manifest data generated in these tests; no release keys or feed captures.

use super::{ReleaseState, VerifiedRelease, VerifyError, verify_envelope, verify_with_keys};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer as _, SigningKey};

const KEY_ID: &str = "synthetic-release-test";

fn test_signer() -> SigningKey {
    // Deterministic test-only input, unrelated to any embedded trust root.
    SigningKey::from_bytes(&[42; 32])
}

fn manifest(revision: u64) -> String {
    let images: Vec<_> = ["app", "auth", "share", "init", "backup", "tailscale"]
        .into_iter()
        .map(|role| {
            serde_json::json!({
                "role": role,
                "reference": format!("ghcr.io/lawyerlabs/linchpin/{role}@sha256:{}", "a".repeat(64)),
            })
        })
        .collect();
    format!(
        "{{\n  \"schema\": 2, \"product\": \"linchpin\", \"release_id\": \"test-release\",\n  \"revision\": {revision}, \"release_type\": \"feature\", \"state\": \"published\",\n  \"images\": {}\n}}",
        serde_json::to_string(&images).unwrap(),
    )
}

fn signed(raw: &str, signer: &SigningKey) -> String {
    signed_with_context(raw, signer, b"linchpin-release-v2\0")
}

fn signed_with_context(raw: &str, signer: &SigningKey, context: &[u8]) -> String {
    let mut message = context.to_vec();
    message.extend_from_slice(raw.as_bytes());
    let signature = STANDARD.encode(signer.sign(&message).to_bytes());
    format!("{{\"key_id\":\"{KEY_ID}\",\"manifest\":{raw},\"signature\":\"{signature}\"}}")
}

fn verify(raw: &str) -> Result<VerifiedRelease, VerifyError> {
    verify_with_keys(raw.as_bytes(), &[(KEY_ID, test_signer().verifying_key().to_bytes())])
}

#[cfg(feature = "windows-pilot")]
#[test]
fn pilot_and_release_signatures_and_repositories_are_isolated() {
    let pilot_signer = test_signer();
    let production_signer = SigningKey::from_bytes(&[43; 32]);
    let pilot_keys = &[(KEY_ID, pilot_signer.verifying_key().to_bytes())];
    let production_keys = &[(KEY_ID, production_signer.verifying_key().to_bytes())];
    let mut value: serde_json::Value = serde_json::from_str(&manifest_v2()).unwrap();
    value["release_id"] = "synthetic-windows-pilot-d30e51910".into();
    for image in value["images"].as_array_mut().unwrap() {
        let reference = image["reference"].as_str().unwrap().replace("/linchpin/", "/linchpin-pilot/");
        image["reference"] = reference.into();
    }
    let sign = |value: &serde_json::Value, key: &SigningKey| signed_with_context(&value.to_string(), key, b"linchpin-release-v2\0");
    let pilot = sign(&value, &pilot_signer);
    assert!(super::verify_windows_pilot_with(pilot.as_bytes(), pilot_keys).is_ok());
    assert!(verify_with_keys(pilot.as_bytes(), production_keys).is_err());
    assert!(verify_with_keys(sign(&value, &production_signer).as_bytes(), production_keys).is_err());
    assert!(super::verify_windows_pilot_with(sign(&value, &production_signer).as_bytes(), pilot_keys).is_err());

    let production = value.to_string().replace("/linchpin-pilot/", "/linchpin/");
    let production = signed_with_context(&production, &production_signer, b"linchpin-release-v2\0");
    assert!(verify_with_keys(production.as_bytes(), production_keys).is_ok());
    assert!(super::verify_windows_pilot_with(production.as_bytes(), pilot_keys).is_err());
    assert!(
        super::verify_windows_pilot_with(
            sign(&serde_json::from_str(&value.to_string().replace("/linchpin-pilot/", "/linchpin/")).unwrap(), &pilot_signer).as_bytes(),
            pilot_keys
        )
        .is_err()
    );
    value["release_id"] = "another-release".into();
    assert!(super::verify_windows_pilot_with(sign(&value, &pilot_signer).as_bytes(), pilot_keys).is_err());
    value["release_id"] = "synthetic-windows-pilot-d30e51910".into();
    value["state"] = "withdrawn".into();
    assert!(super::verify_windows_pilot_with(sign(&value, &pilot_signer).as_bytes(), pilot_keys).is_err());

    // A correctly pilot-signed schema-3 manifest never uses the pilot exception, on any channel.
    for channel in ["stable", "beta"] {
        let mut v3 = v3_value();
        v3["release_id"] = "synthetic-windows-pilot-d30e51910".into();
        v3["channel"] = channel.into();
        for image in v3["images"].as_array_mut().unwrap() {
            let reference = image["reference"].as_str().unwrap().replace("/linchpin/", "/linchpin-pilot/");
            image["reference"] = reference.into();
        }
        let envelope = signed_with_context(&v3.to_string(), &pilot_signer, b"linchpin-release-v3\0");
        assert!(super::verify_windows_pilot_with(envelope.as_bytes(), pilot_keys).is_err());
    }
    let mut v4 = v4_value();
    v4["release_id"] = "synthetic-windows-pilot-d30e51910".into();
    for image in v4["images"].as_array_mut().unwrap() {
        let reference = image["reference"].as_str().unwrap().replace("/linchpin/", "/linchpin-pilot/");
        image["reference"] = reference.into();
    }
    let envelope = signed_with_context(&v4.to_string(), &pilot_signer, b"linchpin-release-v4\0");
    assert!(super::verify_windows_pilot_with(envelope.as_bytes(), pilot_keys).is_err());
}

#[cfg(feature = "production")]
#[test]
fn production_verifier_rejects_the_pilot_envelope() {
    let envelope = include_bytes!("../../tests/fixtures/synthetic-windows-pilot-release.json");
    assert!(matches!(verify_envelope(envelope), Err(VerifyError::UnknownKey)));
    assert!(super::KEYS.iter().all(|(id, _)| *id != "windows-pilot-5a362ce126c2"));
}

#[cfg(feature = "windows-pilot")]
#[test]
fn legacy_pilot_image_role_is_refused() {
    let envelope = include_bytes!("../../tests/fixtures/synthetic-windows-pilot-release.json");
    // The legacy pilot envelope remains a fixture for explicit rejection: its
    // schema-2 image role is no longer the signed `app` role.
    assert!(matches!(super::verify_windows_pilot(envelope), Err(VerifyError::Manifest)));
    assert!(verify_envelope(envelope).is_err());
    assert!(super::KEYS.iter().all(|(_, key)| super::PILOT_KEYS.iter().all(|(_, pilot)| key != pilot)));
    let mut tampered = envelope.to_vec();
    let index = tampered.windows(9).position(|part| part == b"published").unwrap();
    tampered[index] = b'P';
    assert!(super::verify_windows_pilot(&tampered).is_err());
}

pub(crate) fn synthetic_envelope(revision: u64, release_id: &str, state: &str) -> Vec<u8> {
    let raw = manifest(revision).replace("test-release", release_id).replace("published", state);
    signed(&raw, &test_signer()).into_bytes()
}

pub(crate) fn verify_synthetic(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    verify_with_keys(raw, &[(KEY_ID, test_signer().verifying_key().to_bytes())])
}

pub(crate) fn synthetic_v2(state: &str) -> Vec<u8> {
    synthetic_v2_release(5, "test-release", state)
}

pub(crate) fn synthetic_v2_release(revision: u64, release_id: &str, state: &str) -> Vec<u8> {
    let mut raw: serde_json::Value = serde_json::from_str(&manifest_v2()).unwrap();
    raw["revision"] = revision.into();
    raw["release_id"] = release_id.into();
    raw["state"] = state.into();
    signed_with_context(&raw.to_string(), &test_signer(), b"linchpin-release-v2\0").into_bytes()
}

fn manifest_v2() -> String {
    let images: Vec<_> = ["app", "auth", "share", "init", "backup", "tailscale"]
        .into_iter()
        .map(|role| {
            serde_json::json!({
                "role": role,
                "reference": format!("ghcr.io/lawyerlabs/linchpin/{role}@sha256:{}", "a".repeat(64)),
            })
        })
        .collect();
    let mut value: serde_json::Value = serde_json::from_str(&manifest(5)).unwrap();
    value["schema"] = 2.into();
    value["images"] = images.into();
    serde_json::to_string_pretty(&value).unwrap()
}

pub(crate) fn synthetic_v3(state: &str) -> Vec<u8> {
    synthetic_v3_release(5, "test-release", state)
}

pub(crate) fn synthetic_v3_release(revision: u64, release_id: &str, state: &str) -> Vec<u8> {
    let mut value = v3_value();
    value["revision"] = revision.into();
    value["release_id"] = release_id.into();
    value["state"] = state.into();
    v3_envelope(&value.to_string()).into_bytes()
}

fn manifest_v3() -> String {
    serde_json::to_string_pretty(&v3_value()).unwrap()
}

fn v3_value() -> serde_json::Value {
    let images: Vec<_> = ["app", "auth", "share", "init", "backup", "tailscale"]
        .into_iter()
        .map(|role| {
            serde_json::json!({
                "role": role,
                "reference": format!("ghcr.io/lawyerlabs/linchpin/{role}@sha256:{}", "a".repeat(64)),
            })
        })
        .collect();
    let payloads: Vec<_> = ["setup", "docs-msi", "credential-store-provisioner"]
        .into_iter()
        .map(|role| serde_json::json!({"role": role, "sha256": "b".repeat(64)}))
        .collect();
    let mut value: serde_json::Value = serde_json::from_str(&manifest(5)).unwrap();
    value["schema"] = 3.into();
    value["channel"] = "stable".into();
    value["images"] = images.into();
    value["payloads"] = payloads.into();
    value
}

fn v3_envelope(raw: &str) -> String {
    signed_with_context(raw, &test_signer(), b"linchpin-release-v3\0")
}

fn v4_value() -> serde_json::Value {
    let mut value = v3_value();
    value["schema"] = 4.into();
    value.as_object_mut().unwrap().remove("payloads");
    let mut images = value["images"].as_array().unwrap().clone();
    for role in ["plugins", "draft", "canlii"] {
        images.push(serde_json::json!({"role": role, "reference": format!("ghcr.io/lawyerlabs/linchpin/{role}@sha256:{}", "a".repeat(64))}));
    }
    value["images"] = images.into();
    value
}

fn v4_envelope(raw: &str) -> String {
    signed_with_context(raw, &test_signer(), b"linchpin-release-v4\0")
}

/// Each revision has its own image digest.
pub(crate) fn synthetic_v4_release(revision: u64, release_id: &str) -> Vec<u8> {
    let mut value = v4_value();
    value["revision"] = revision.into();
    value["release_id"] = release_id.into();
    let raw = value.to_string().replace(&"a".repeat(64), &format!("{revision:064x}"));
    v4_envelope(&raw).into_bytes()
}

pub(crate) fn synthetic_v4(state: &str) -> Vec<u8> {
    let mut value = v4_value();
    value["state"] = state.into();
    v4_envelope(&value.to_string()).into_bytes()
}

fn v5_value() -> serde_json::Value {
    let mut value = v4_value();
    value["schema"] = 5.into();
    // Schema 5 has no bundled draft image: drop the draft entry, keep the order.
    value["images"].as_array_mut().unwrap().retain(|image| image["role"] != "draft");
    value
}

fn v5_envelope(raw: &str) -> String {
    signed_with_context(raw, &test_signer(), b"linchpin-release-v5\0")
}

pub(crate) fn synthetic_v5(state: &str) -> Vec<u8> {
    let mut value = v5_value();
    value["state"] = state.into();
    v5_envelope(&value.to_string()).into_bytes()
}

pub(crate) fn synthetic_v5_release(revision: u64, release_id: &str) -> Vec<u8> {
    synthetic_v5_with_guard(revision, release_id, false)
}

pub(crate) fn synthetic_v5_with_guard(revision: u64, release_id: &str, guarded: bool) -> Vec<u8> {
    let mut value = v5_value();
    if guarded {
        value["recovery_guard"] = true.into();
    }
    value["revision"] = revision.into();
    value["release_id"] = release_id.into();
    let raw = value.to_string().replace(&"a".repeat(64), &format!("{revision:064x}"));
    v5_envelope(&raw).into_bytes()
}

/// The normal firm-stack configured path, on the deterministic test key: the
/// schema-3 minimum and the expected channel, without an embedded production key.
pub(crate) fn verify_configured_test(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    let raw = std::str::from_utf8(raw).map_err(|_| VerifyError::Envelope)?;
    super::require_configured(verify(raw)?, super::CHANNEL)
}

#[test]
fn v3_interoperates_with_the_go_authority_and_deployment_proposal() {
    use crate::deployment;

    let raw = include_str!("../../../../linchpin/contracts/firm-apps/fixtures/release-v3-envelope.json");
    let release = verify(raw).unwrap();
    assert_eq!(release.manifest().release_id, "synthetic-stack-interop-v3");
    assert_eq!(release.manifest().channel.as_deref(), Some("stable"));
    assert_eq!(release.manifest().payloads.len(), 3);
    let artifact = deployment::propose_verified(&release, r"C:\FirmData", r"D:\FirmBackup").unwrap();
    assert!(artifact.services().iter().all(|service| service.role() != "signing"));
    assert!(!artifact.is_ready_to_apply());
    let changed = raw.replacen("\"schema\": 3", "\"schema\":  3", 1);
    assert!(matches!(verify(&changed), Err(VerifyError::Signature)));
}

/// Opt-in: runs only Docker Compose's offline config renderer, never Docker run or pull.
#[cfg(feature = "compose-rehearsal")]
#[test]
fn v2_verified_fixture_renders_inert_compose() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let raw = include_str!("../../../../linchpin/contracts/firm-apps/fixtures/release-v2-envelope.json");
    let changed = raw.replacen("\"schema\": 2", "\"schema\":  2", 1);
    assert!(matches!(verify(&changed), Err(VerifyError::Signature)));
    let wrong_key = SigningKey::from_bytes(&[43; 32]).verifying_key().to_bytes();
    assert!(matches!(verify_with_keys(raw.as_bytes(), &[(KEY_ID, wrong_key)]), Err(VerifyError::Signature)));
    let release = verify(raw).unwrap();
    // The local rehearsal fixture stays a published schema-2 vector, outside the
    // configured production schema; only the rehearsal seam consumes it.
    assert_eq!(release.manifest().schema, 2);
    assert_eq!(release.manifest().state, ReleaseState::Published);
    let images: Vec<_> =
        release.manifest().images.iter().map(|image| serde_json::json!({"role": image.role, "reference": image.reference})).collect();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/firm/rehearsal/render_verified.py");
    let mut child = Command::new("python3").arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(serde_json::to_string(&images).unwrap().as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "renderer failed: {}", String::from_utf8_lossy(&output.stderr));
    let message = String::from_utf8_lossy(&output.stdout);
    assert!(message.contains("NON-READY"));
    eprintln!("{message}");
}

// The caller can consume only these verified references, never an unverified manifest.
#[cfg(feature = "compose-rehearsal")]
fn verified_local_rehearsal_refs(raw: &[u8]) -> Result<Vec<serde_json::Value>, VerifyError> {
    let release = verify_with_keys(raw, &[(KEY_ID, test_signer().verifying_key().to_bytes())])?;
    let manifest = release.manifest();
    let digests: std::collections::HashSet<_> =
        manifest.images.iter().filter_map(|image| image.reference.split_once("@sha256:").map(|(_, digest)| digest)).collect();
    if release.manifest().schema != 2
        || release.manifest().state != ReleaseState::Published
        || manifest.release_id != "synthetic-local-rehearsal"
        || manifest.revision != 1
        || manifest.release_type != super::ReleaseType::Feature
        || digests.len() != 6
    {
        return Err(VerifyError::Manifest);
    }
    Ok(manifest.images.iter().map(|image| serde_json::json!({"role": image.role, "reference": image.reference})).collect())
}

#[cfg(feature = "compose-rehearsal")]
#[test]
fn local_rehearsal_verifier_rejects_untrusted_envelopes() {
    let mut manifest: serde_json::Value = serde_json::from_str(&manifest_v2()).unwrap();
    manifest["release_id"] = "synthetic-local-rehearsal".into();
    manifest["revision"] = 1.into();
    for (index, image) in manifest["images"].as_array_mut().unwrap().iter_mut().enumerate() {
        image["reference"] = format!(
            "ghcr.io/lawyerlabs/linchpin/{}@sha256:{}",
            image["role"].as_str().unwrap(),
            char::from(b'a' + index as u8).to_string().repeat(64)
        )
        .into();
    }
    let raw = manifest.to_string();
    let envelope = signed_with_context(&raw, &test_signer(), b"linchpin-release-v2\0");
    assert_eq!(verified_local_rehearsal_refs(envelope.as_bytes()).unwrap().len(), 6);
    assert!(verified_local_rehearsal_refs(envelope.replace("published", "withdrawn").as_bytes()).is_err());
    assert!(verified_local_rehearsal_refs(signed_with_context(&manifest_v2(), &test_signer(), b"linchpin-release-v2\0").as_bytes()).is_err());
    assert!(
        verified_local_rehearsal_refs(signed_with_context(&raw, &SigningKey::from_bytes(&[43; 32]), b"linchpin-release-v2\0").as_bytes()).is_err()
    );
    assert!(verified_local_rehearsal_refs(&vec![b' '; super::MAX_ENVELOPE_BYTES + 1]).is_err());
    assert!(verified_local_rehearsal_refs(b"not json").is_err());
    let withdrawn = raw.replace("published", "withdrawn");
    assert!(verified_local_rehearsal_refs(signed_with_context(&withdrawn, &test_signer(), b"linchpin-release-v2\0").as_bytes()).is_err());
}

/// Explicit opt-in test seam; emits only verified ordered rows when a path is supplied.
#[cfg(feature = "compose-rehearsal")]
#[test]
#[ignore = "deploy/firm/rehearsal/rehearse_signed_local.py starts this"]
fn verify_supplied_local_rehearsal_envelope() {
    use std::io::Read as _;
    let path = std::env::var_os("LINCHPIN_REHEARSAL_ENVELOPE").expect("set LINCHPIN_REHEARSAL_ENVELOPE");
    let mut raw = Vec::new();
    std::fs::File::open(path).unwrap().take((super::MAX_ENVELOPE_BYTES + 1) as u64).read_to_end(&mut raw).unwrap();
    let refs = verified_local_rehearsal_refs(&raw).expect("untrusted rehearsal envelope");
    println!("LINCHPIN_VERIFIED_REHEARSAL_REFS={}", serde_json::to_string(&refs).unwrap());
}

#[test]
fn v3_verifies_exact_bytes_and_exposes_only_published_eligibility() {
    let raw = manifest_v3();
    let envelope = v3_envelope(&raw);
    assert!(verify(&envelope).unwrap().is_published());
    let withdrawn = raw.replace("published", "withdrawn");
    assert!(!verify(&v3_envelope(&withdrawn)).unwrap().is_published());
    assert!(matches!(verify(&envelope.replacen("\"schema\": 3", "\"schema\":  3", 1)), Err(VerifyError::Signature)));
    // Domain separation: the v3 manifest must not verify under the v2 domain,
    // and a v2 manifest must not verify under the v3 domain.
    assert!(verify(&signed(&raw, &test_signer())).is_err());
    assert!(verify(&signed_with_context(&raw, &test_signer(), b"linchpin-release-v2\0")).is_err());
    assert!(verify(&signed_with_context(&manifest_v2(), &test_signer(), b"linchpin-release-v3\0")).is_err());
}

#[test]
fn v3_configured_path_accepts_the_expected_channel_and_refuses_others() {
    assert!(verify_configured_test(&synthetic_v3("published")).is_ok());
    let mut beta = v3_value();
    beta["channel"] = "beta".into();
    assert!(matches!(verify_configured_test(v3_envelope(&beta.to_string()).as_bytes()), Err(VerifyError::Channel)));
    // A schema-2 release is refused on the configured path even when published.
    assert!(matches!(verify_configured_test(&synthetic_v2("published")), Err(VerifyError::Manifest)));
    let schema_one = manifest(5).replacen("\"schema\": 2", "\"schema\": 1", 1);
    assert!(matches!(
        verify_configured_test(signed_with_context(&schema_one, &test_signer(), b"linchpin-release-v2\0").as_bytes()),
        Err(VerifyError::Manifest)
    ));
}

#[test]
fn v3_requires_an_exact_ordered_payload_allowlist() {
    let raw = manifest_v3();
    assert!(verify_configured_test(v3_envelope(&raw).as_bytes()).is_ok());
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let base = value["payloads"].as_array().unwrap().clone();
    let mut invalid = Vec::new();
    // missing
    let mut v = value.clone();
    v["payloads"].as_array_mut().unwrap().pop();
    invalid.push(v);
    // extra
    let mut v = value.clone();
    v["payloads"].as_array_mut().unwrap().push(serde_json::json!({"role": "extra", "sha256": "b".repeat(64)}));
    invalid.push(v);
    // unknown role
    let mut v = value.clone();
    v["payloads"][0] = serde_json::json!({"role": "unknown", "sha256": "b".repeat(64)});
    invalid.push(v);
    // duplicate role
    let mut v = value.clone();
    v["payloads"][1] = base[0].clone();
    invalid.push(v);
    // misordered
    let mut v = value.clone();
    v["payloads"].as_array_mut().unwrap().swap(0, 1);
    invalid.push(v);
    // digest: too short, uppercase, non-hex
    for digest in ["b".repeat(63), "B".repeat(64), format!("{}z", "b".repeat(63))] {
        let mut v = value.clone();
        v["payloads"][0]["sha256"] = digest.into();
        invalid.push(v);
    }
    for v in invalid {
        assert!(verify_configured_test(v3_envelope(&v.to_string()).as_bytes()).is_err(), "{v}");
    }
}

#[test]
fn v2_rejects_wrong_roles_order_and_image_references() {
    let raw = manifest_v2();
    let mut value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    value["images"].as_array_mut().unwrap().swap(0, 1);
    let mut missing: serde_json::Value = serde_json::from_str(&raw).unwrap();
    missing["images"].as_array_mut().unwrap().pop();
    for invalid in [
        value.to_string(),
        missing.to_string(),
        raw.replace("linchpin/init@", "linchpin/auth@"),
        raw.replace("linchpin/backup@sha256:", "linchpin/backup:latest@sha256:"),
        raw.replace("\"tailscale\"", "\"signing\""),
        raw.replace("\"schema\": 2", "\"schema\": 3"),
    ] {
        assert!(verify(&signed_with_context(&invalid, &test_signer(), b"linchpin-release-v2\0")).is_err(), "{invalid}");
    }
}

#[test]
fn exact_signed_bytes_are_required_even_when_json_means_the_same_thing() {
    let envelope = signed(&manifest(5), &test_signer());
    let release = verify(&envelope).unwrap();
    assert_eq!(release.manifest().revision, 5);
    let changed = envelope.replace("\n  \"schema\"", "\n    \"schema\"");
    assert!(matches!(verify(&changed), Err(VerifyError::Signature)));
    assert!(verify_envelope(envelope.as_bytes()).is_err());
}

#[test]
fn rejects_the_retired_schema_one_vector() {
    let raw = include_str!("../../../../linchpin/contracts/firm-apps/fixtures/release-v1-envelope.json");
    assert!(matches!(verify(raw), Err(VerifyError::Manifest)));
}

#[test]
fn a_correct_signature_does_not_excuse_an_ambiguous_or_unsafe_manifest() {
    let original = manifest(5);
    for invalid in [
        original.replace("\"revision\": 5", "\"revision\": 4, \"revision\": 5"),
        original.replace("\"schema\": 2", "\"Schema\": 2"),
        original.replace("\"state\": \"published\"", "\"state\": \"draft\""),
        original.replace("linchpin/app@", "linchpin/auth@"),
        manifest(1 << 53),
    ] {
        assert!(verify(&signed(&invalid, &test_signer())).is_err(), "{invalid}");
    }
}

#[test]
fn a_signed_withdrawal_is_distinct_from_an_invalid_release() {
    let raw = manifest(9).replace("\"published\"", "\"withdrawn\"");
    let release = verify(&signed(&raw, &test_signer())).unwrap();
    assert_eq!(release.manifest().state, ReleaseState::Withdrawn);
}

#[test]
fn trusted_key_ids_carry_their_public_key_fingerprint() {
    use sha2::{Digest as _, Sha256};
    assert_eq!(super::KEYS.len(), 2);
    for (id, key) in super::KEYS {
        let fingerprint: String = Sha256::digest(key)[..4].iter().map(|byte| format!("{byte:02x}")).collect();
        assert!(id.ends_with(&format!("-{fingerprint}")), "{id}");
    }
    assert!(super::KEYS.iter().all(|(id, _)| *id != "release-20261215-ab7028ec"));
}

#[test]
fn v4_fixture_verifies_and_proposes_plugins_and_draft() {
    use crate::deployment;
    let raw = include_str!("../../../../linchpin/contracts/firm-apps/fixtures/release-v4-envelope.json");
    let release = verify(raw).unwrap();
    assert_eq!(release.manifest().release_id, "synthetic-stack-interop-v4");
    assert_eq!(release.image_roles().len(), 9);
    assert!(release.manifest().payloads.is_empty());
    let artifact = deployment::propose_verified(&release, r"C:\FirmData", r"D:\FirmBackup").unwrap();
    for name in ["plugins", "draft"] {
        let service = artifact.services().iter().find(|s| s.name() == name).unwrap();
        assert_eq!(service.role(), name);
        assert!(artifact.mounts().iter().any(|m| m.service() == name
            && m.host() == format!(r"C:\FirmData\{name}")
            && m.container() == format!("/var/lib/linchpin/{name}")
            && !m.read_only()));
    }
}

#[test]
fn v4_requires_exact_nine_ordered_roles() {
    let base = v4_value();
    let ok = v4_envelope(&base.to_string());
    assert!(verify_configured_test(ok.as_bytes()).is_ok());
    let mut invalid = Vec::new();
    let mut v = base.clone();
    v["images"].as_array_mut().unwrap().pop();
    invalid.push(v); // missing
    let mut v = base.clone();
    v["images"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"role": "extra", "reference": format!("ghcr.io/lawyerlabs/linchpin/extra@sha256:{}", "a".repeat(64))}));
    invalid.push(v); // extra
    let mut v = base.clone();
    v["images"].as_array_mut().unwrap().swap(0, 1);
    invalid.push(v); // reordered
    let mut v = base.clone();
    v["images"][1] = base["images"][0].clone();
    invalid.push(v); // duplicate
    let mut v = base.clone();
    v["images"][6]["role"] = "plugin".into();
    invalid.push(v); // renamed
    let mut v = base.clone();
    v["images"].as_array_mut().unwrap().swap(6, 7);
    invalid.push(v); // draft before plugins
    let mut v = base.clone();
    v["images"].as_array_mut().unwrap().swap(7, 8);
    invalid.push(v); // canlii before draft
    for v in invalid {
        assert!(verify_configured_test(v4_envelope(&v.to_string()).as_bytes()).is_err(), "{v}");
    }
    // plugins in schema 3, and six roles in schema 4.
    let mut v3 = v3_value();
    v3["images"].as_array_mut().unwrap().push(base["images"][6].clone());
    assert!(verify_configured_test(v3_envelope(&v3.to_string()).as_bytes()).is_err());
    let mut v = base.clone();
    v["images"] = v3_value()["images"].clone();
    assert!(verify_configured_test(v4_envelope(&v.to_string()).as_bytes()).is_err());
    // Domain separation across v3/v4.
    assert!(verify(&signed_with_context(&base.to_string(), &test_signer(), b"linchpin-release-v3\0")).is_err());
    assert!(verify(&signed_with_context(&v3_value().to_string(), &test_signer(), b"linchpin-release-v4\0")).is_err());
}

#[test]
fn v4_requires_the_channel_and_refuses_payloads() {
    let mut beta = v4_value();
    beta["channel"] = "beta".into();
    assert!(matches!(verify_configured_test(v4_envelope(&beta.to_string()).as_bytes()), Err(VerifyError::Channel)));
    let mut v = v4_value();
    v.as_object_mut().unwrap().remove("channel");
    assert!(matches!(verify_configured_test(v4_envelope(&v.to_string()).as_bytes()), Err(VerifyError::Manifest)));
    // The complete schema 3 list, and one payload.
    let all = v3_value()["payloads"].clone();
    for payloads in [all.clone(), serde_json::json!([all[0]])] {
        let mut v = v4_value();
        v["payloads"] = payloads;
        assert!(matches!(verify_configured_test(v4_envelope(&v.to_string()).as_bytes()), Err(VerifyError::Manifest)), "{v}");
    }
    assert!(verify_configured_test(&synthetic_v4("published")).is_ok());
    assert!(verify_configured_test(&synthetic_v3("published")).is_ok());
}

#[test]
fn windows_refuses_a_release_with_a_service_it_cannot_start() {
    let v3 = verify(&signed_with_context(&v3_value().to_string(), &test_signer(), b"linchpin-release-v3\0")).unwrap();
    let v4 = verify(&v4_envelope(&v4_value().to_string())).unwrap();
    let v5 = verify(&v5_envelope(&v5_value().to_string())).unwrap();
    assert!(v3.windows_can_start());
    assert!(!v4.windows_can_start());
    assert!(!v5.windows_can_start());
}

#[test]
fn v5_requires_exact_eight_ordered_roles_without_draft() {
    let base = v5_value();
    assert_eq!(super::IMAGE_ROLES_V5.len(), 8);
    assert!(!super::IMAGE_ROLES_V5.contains(&"draft"));
    assert!(verify_configured_test(v5_envelope(&base.to_string()).as_bytes()).is_ok());
    let mut invalid = Vec::new();
    let mut v = base.clone();
    v["images"].as_array_mut().unwrap().pop();
    invalid.push(v); // missing canlii
    let mut v = base.clone();
    v["images"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"role": "draft", "reference": format!("ghcr.io/lawyerlabs/linchpin/draft@sha256:{}", "a".repeat(64))}));
    invalid.push(v); // bundled draft reintroduced
    let mut v = base.clone();
    v["images"].as_array_mut().unwrap().swap(0, 1);
    invalid.push(v); // reordered
    let mut v = base.clone();
    v["images"][1] = base["images"][0].clone();
    invalid.push(v); // duplicate
    let mut v = base.clone();
    v["images"].as_array_mut().unwrap().swap(6, 7);
    invalid.push(v); // canlii before plugins
    for v in invalid {
        assert!(verify_configured_test(v5_envelope(&v.to_string()).as_bytes()).is_err(), "{v}");
    }
    // The schema-4 nine-role list under schema 5, and the schema-5 eight under schema 4.
    assert!(verify_configured_test(v5_envelope(&v4_value().to_string()).as_bytes()).is_err());
    assert!(verify_configured_test(v4_envelope(&base.to_string()).as_bytes()).is_err());
    // Domain separation: v4/v5 signatures do not cross, and a v5 body signed as v4 fails.
    assert!(verify(&signed_with_context(&base.to_string(), &test_signer(), b"linchpin-release-v4\0")).is_err());
    assert!(verify(&signed_with_context(&v4_value().to_string(), &test_signer(), b"linchpin-release-v5\0")).is_err());
}

#[test]
fn v5_requires_the_channel_and_refuses_payloads_like_v4() {
    let mut beta = v5_value();
    beta["channel"] = "beta".into();
    assert!(matches!(verify_configured_test(v5_envelope(&beta.to_string()).as_bytes()), Err(VerifyError::Channel)));
    let mut v = v5_value();
    v.as_object_mut().unwrap().remove("channel");
    assert!(matches!(verify_configured_test(v5_envelope(&v.to_string()).as_bytes()), Err(VerifyError::Manifest)));
    let mut v = v5_value();
    v["payloads"] = v3_value()["payloads"].clone();
    assert!(matches!(verify_configured_test(v5_envelope(&v.to_string()).as_bytes()), Err(VerifyError::Manifest)));
    assert!(verify_configured_test(&synthetic_v5("published")).is_ok());
    assert!(!verify_synthetic(&synthetic_v5("withdrawn")).unwrap().is_published());
}

#[test]
fn v5_proposes_plugins_but_no_draft_service() {
    use crate::deployment;
    let release = verify_configured_test(&synthetic_v5_release(5, "test-release-v5")).unwrap();
    assert_eq!(release.image_roles().len(), 8);
    assert!(release.image_roles().iter().all(|role| *role != "draft"));
    let artifact = deployment::propose_verified(&release, r"C:\FirmData", r"D:\FirmBackup").unwrap();
    let plugins = artifact.services().iter().find(|s| s.name() == "plugins").unwrap();
    assert_eq!(plugins.role(), "plugins");
    assert!(artifact.services().iter().all(|s| s.name() != "draft" && s.role() != "draft"));
    assert!(artifact.mounts().iter().any(|m| m.service() == "plugins" && m.host() == r"C:\FirmData\plugins" && !m.read_only()));
    assert!(artifact.mounts().iter().all(|m| m.service() != "draft"));
}
