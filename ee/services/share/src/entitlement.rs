//! Verification of deployment-bound plan receipts. Activation and usage state
//! belong to the owning service and are outside this verifier.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::Deserialize;

const MAX_RECEIPT_BYTES: usize = 4096;
const MAX_LIFETIME_SECONDS: i64 = 7 * 24 * 60 * 60;
// A loose ceiling bounds a mistaken or leaked-key issuance; early renewals stack so one year is too tight.
const MAX_LP2_LIFETIME_SECONDS: i64 = 5 * 366 * 86400;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Validity {
    Current,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedReceipt {
    pub validity: Validity,
    pub revision: i64,
    pub expires_at: i64,
    pub sign_unlimited: bool,
    pub share_unlimited: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidReceipt;

impl std::fmt::Display for InvalidReceipt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Invalid entitlement receipt")
    }
}

impl std::error::Error for InvalidReceipt {}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
enum Feature {
    #[serde(rename = "sign.unlimited_sends")]
    Sign,
    #[serde(rename = "share.unlimited_creations")]
    Share,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    installation_id: String,
    revision: i64,
    issued_at: i64,
    expires_at: i64,
    features: Vec<Feature>,
}

/// Verify against the service's provisioned deployment ID and trusted keys.
/// An authenticated but expired receipt is distinct from unverifiable input.
/// Feature flags describe the signed grant and apply only while current.
pub fn verify(
    receipt: &str,
    installation_id: &str,
    now: i64,
    trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>,
) -> Result<VerifiedReceipt, InvalidReceipt> {
    if receipt.len() > MAX_RECEIPT_BYTES || !valid_installation_id(installation_id) {
        return Err(InvalidReceipt);
    }
    let (signed, signature) = receipt.rsplit_once('.').ok_or(InvalidReceipt)?;
    let mut segments = signed.split('.');
    let (Some(version @ ("LP1" | "LP2")), Some(key_id), Some(payload), None) = (segments.next(), segments.next(), segments.next(), segments.next())
    else {
        return Err(InvalidReceipt);
    };
    if key_id.is_empty()
        || key_id.len() > 32
        || !key_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
    {
        return Err(InvalidReceipt);
    }
    // LP2 is valid only under a dedicated `lp2-` key ID, and LP1 is invalid under one.
    if (version == "LP2") != key_id.starts_with("lp2-") {
        return Err(InvalidReceipt);
    }
    let key = trusted_key(key_id).ok_or(InvalidReceipt)?;
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| InvalidReceipt)?;
    UnparsedPublicKey::new(&ED25519, key).verify(signed.as_bytes(), &signature).map_err(|_| InvalidReceipt)?;

    let payload = URL_SAFE_NO_PAD.decode(payload).map_err(|_| InvalidReceipt)?;
    let payload = std::str::from_utf8(&payload).map_err(|_| InvalidReceipt)?;
    if !payload.trim_start_matches([' ', '\t', '\r', '\n']).starts_with('{') {
        return Err(InvalidReceipt);
    }
    let payload: Payload = serde_json::from_str(payload).map_err(|_| InvalidReceipt)?;
    if payload.installation_id != installation_id
        || payload.revision <= 0
        || payload.issued_at <= 0
        || payload.issued_at > now
        || payload.expires_at <= payload.issued_at
        || (version == "LP1" && payload.expires_at - payload.issued_at > MAX_LIFETIME_SECONDS)
        || (version == "LP2" && payload.expires_at - payload.issued_at > MAX_LP2_LIFETIME_SECONDS)
    {
        return Err(InvalidReceipt);
    }
    match payload.features.as_slice() {
        [Feature::Sign] | [Feature::Share] | [Feature::Sign, Feature::Share] | [Feature::Share, Feature::Sign] => {}
        _ => return Err(InvalidReceipt),
    }
    if version == "LP2" && payload.features.len() != 2 {
        return Err(InvalidReceipt);
    }
    Ok(VerifiedReceipt {
        validity: if now < payload.expires_at { Validity::Current } else { Validity::Expired },
        revision: payload.revision,
        expires_at: payload.expires_at,
        sign_unlimited: payload.features.contains(&Feature::Sign),
        share_unlimited: payload.features.contains(&Feature::Share),
    })
}

pub(crate) fn valid_installation_id(id: &str) -> bool {
    id.len() == 36
        && id != "00000000-0000-0000-0000-000000000000"
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'),
        })
}
