//! Per-module entitlement types (ADR 0019) and shared receipt verification.
//! Receipt verification is a trust-boundary check: unknown fields, modules,
//! versions and key prefixes are rejected, never coerced.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Deserializer, de};

const MAX_RECEIPT_BYTES: usize = 4096;
const MAX_LIFETIME_SECONDS: i64 = 7 * 24 * 60 * 60;
// A loose ceiling bounds a mistaken or leaked-key issuance; early renewals stack so one year is too tight.
pub const MAX_GRANT_LIFETIME_SECONDS: i64 = 5 * 366 * 86400;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    Sign,
    Share,
    Redaction,
    BatchConversion,
    McpGateway,
    Chat,
    Extraction,
    ExternalPlugins,
    Draft,
    Finance,
    Time,
}

impl ModuleId {
    /// Unmetered modules never carry a monthly limit or a usage row.
    pub fn is_unmetered(self) -> bool {
        matches!(self, Self::ExternalPlugins | Self::Draft | Self::Finance | Self::Chat | Self::Time)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleState {
    Included,
    Free,
    AllowanceUsed,
    Expired,
    NotIncluded,
    Unavailable,
}

impl ModuleState {
    pub fn enabled(self) -> bool {
        matches!(self, Self::Included | Self::Free | Self::AllowanceUsed)
    }
}

/// Deserialize an `Option` field that must be present or absent; explicit
/// `null` is rejected.
pub fn present_or_absent<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Visitor<T>(std::marker::PhantomData<T>);
    impl<'de, T> de::Visitor<'de> for Visitor<T>
    where
        T: Deserialize<'de>,
    {
        type Value = Option<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an option value that is present or absent, not null")
        }
        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Err(de::Error::custom("explicit null is not allowed"))
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Err(de::Error::custom("explicit null is not allowed"))
        }
        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            T::deserialize(d).map(Some)
        }
    }
    deserializer.deserialize_option(Visitor(std::marker::PhantomData))
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleRow {
    pub module: ModuleId,
    pub state: ModuleState,
    #[serde(default, deserialize_with = "present_or_absent", skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, deserialize_with = "present_or_absent", skip_serializing_if = "Option::is_none")]
    pub used: Option<u64>,
    #[serde(default, deserialize_with = "present_or_absent", skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(default, deserialize_with = "present_or_absent", skip_serializing_if = "Option::is_none")]
    pub remaining: Option<u64>,
    #[serde(default, deserialize_with = "present_or_absent", skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<i64>,
}

impl ModuleRow {
    pub fn validate(&self, observed_at: i64) -> bool {
        if self.module.is_unmetered() && matches!(self.state, ModuleState::Free | ModuleState::AllowanceUsed) {
            return false;
        }
        let usage = (self.used, self.limit, self.remaining, self.resets_at);
        let expiry = self.expires_at;
        match self.state {
            ModuleState::Included => usage == (None, None, None, None) && expiry.is_some_and(|e| e > observed_at),
            ModuleState::Expired => usage == (None, None, None, None) && expiry.is_some_and(|e| e > 0 && e <= observed_at),
            ModuleState::Free if self.module == ModuleId::Share && usage == (None, None, None, None) => expiry.is_none(),
            ModuleState::Free | ModuleState::AllowanceUsed => {
                let (Some(used), Some(limit), Some(remaining), Some(resets_at)) = usage else { return false };
                limit > 0
                    && (used <= limit || self.module == ModuleId::Share)
                    && remaining == limit.saturating_sub(used)
                    && resets_at > observed_at
                    && expiry.is_none()
                    && match self.state {
                        ModuleState::Free => remaining > 0,
                        ModuleState::AllowanceUsed => remaining == 0,
                        _ => false,
                    }
            }
            ModuleState::NotIncluded | ModuleState::Unavailable => expiry.is_none() && usage == (None, None, None, None),
        }
    }
}

/// Validate a module row list against `observed_at`: no duplicates, every row
/// internally consistent.
pub fn validate_modules(rows: &[ModuleRow], observed_at: i64) -> bool {
    let mut seen = [false; 11];
    for row in rows {
        let index = match row.module {
            ModuleId::Sign => 0,
            ModuleId::Share => 1,
            ModuleId::Redaction => 2,
            ModuleId::BatchConversion => 3,
            ModuleId::McpGateway => 4,
            ModuleId::Chat => 5,
            ModuleId::Extraction => 6,
            ModuleId::ExternalPlugins => 7,
            ModuleId::Draft => 8,
            ModuleId::Finance => 9,
            ModuleId::Time => 10,
        };
        if seen[index] || !row.validate(observed_at) {
            return false;
        }
        seen[index] = true;
    }
    true
}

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
pub struct ModuleGrant {
    pub module: ModuleId,
    pub validity: Validity,
    pub revision: i64,
    pub expires_at: i64,
    pub monthly_limit: Option<u64>,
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
struct LegacyPayload {
    installation_id: String,
    revision: i64,
    issued_at: i64,
    expires_at: i64,
    features: Vec<Feature>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModulePayload {
    installation_id: String,
    module: ModuleId,
    revision: i64,
    issued_at: i64,
    expires_at: i64,
    #[serde(default, deserialize_with = "present_or_absent")]
    monthly_limit: Option<u64>,
}

struct Envelope<'a> {
    version: &'a str,
    payload: String,
}

fn parse_envelope<'a>(
    receipt: &'a str,
    installation_id: &str,
    trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>,
) -> Result<Envelope<'a>, InvalidReceipt> {
    if receipt.len() > MAX_RECEIPT_BYTES || !valid_installation_id(installation_id) {
        return Err(InvalidReceipt);
    }
    let (signed, signature) = receipt.rsplit_once('.').ok_or(InvalidReceipt)?;
    let mut segments = signed.split('.');
    let (Some(version @ ("LP1" | "LP2" | "LM1")), Some(key_id), Some(payload), None) =
        (segments.next(), segments.next(), segments.next(), segments.next())
    else {
        return Err(InvalidReceipt);
    };
    if key_id.is_empty()
        || key_id.len() > 32
        || !key_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
    {
        return Err(InvalidReceipt);
    }
    // Each version is valid only under its dedicated key-ID prefix.
    let prefix_ok = match version {
        "LP1" => !key_id.starts_with("lp2-") && !key_id.starts_with("lm1-"),
        "LP2" => key_id.starts_with("lp2-") && !key_id.starts_with("lm1-"),
        _ => key_id.starts_with("lm1-"),
    };
    if !prefix_ok {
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
    Ok(Envelope { version, payload: payload.to_owned() })
}

fn check_common(revision: i64, issued_at: i64, expires_at: i64, now: i64, max_lifetime: i64) -> bool {
    revision > 0 && issued_at > 0 && issued_at <= now && expires_at > issued_at && expires_at - issued_at <= max_lifetime
}

/// Verify an `LP1`/`LP2` receipt against the provisioned deployment ID and
/// trusted keys. An authenticated but expired receipt is distinct from
/// unverifiable input. Feature flags describe the signed grant and apply only
/// while current.
pub fn verify(
    receipt: &str,
    installation_id: &str,
    now: i64,
    trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>,
) -> Result<VerifiedReceipt, InvalidReceipt> {
    let envelope = parse_envelope(receipt, installation_id, trusted_key)?;
    if envelope.version == "LM1" {
        return Err(InvalidReceipt);
    }
    let payload: LegacyPayload = serde_json::from_str(&envelope.payload).map_err(|_| InvalidReceipt)?;
    let max_lifetime = if envelope.version == "LP1" { MAX_LIFETIME_SECONDS } else { MAX_GRANT_LIFETIME_SECONDS };
    if !check_common(payload.revision, payload.issued_at, payload.expires_at, now, max_lifetime) || payload.installation_id != installation_id {
        return Err(InvalidReceipt);
    }
    match payload.features.as_slice() {
        [Feature::Sign] | [Feature::Share] | [Feature::Sign, Feature::Share] | [Feature::Share, Feature::Sign] => {}
        _ => return Err(InvalidReceipt),
    }
    if envelope.version == "LP2" && payload.features.len() != 2 {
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

/// Verify an `LM1` per-module receipt. `LP1`/`LP2` receipts are rejected here.
pub fn verify_module(
    receipt: &str,
    installation_id: &str,
    now: i64,
    trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>,
) -> Result<ModuleGrant, InvalidReceipt> {
    let envelope = parse_envelope(receipt, installation_id, trusted_key)?;
    if envelope.version != "LM1" {
        return Err(InvalidReceipt);
    }
    let payload: ModulePayload = serde_json::from_str(&envelope.payload).map_err(|_| InvalidReceipt)?;
    if !check_common(payload.revision, payload.issued_at, payload.expires_at, now, MAX_GRANT_LIFETIME_SECONDS)
        || payload.installation_id != installation_id
        || payload.monthly_limit.is_some_and(|limit| limit == 0)
        || (payload.module.is_unmetered() && payload.monthly_limit.is_some())
    {
        return Err(InvalidReceipt);
    }
    Ok(ModuleGrant {
        module: payload.module,
        validity: if now < payload.expires_at { Validity::Current } else { Validity::Expired },
        revision: payload.revision,
        expires_at: payload.expires_at,
        monthly_limit: payload.monthly_limit,
    })
}

pub fn valid_installation_id(id: &str) -> bool {
    id.len() == 36
        && id != "00000000-0000-0000-0000-000000000000"
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(module: ModuleId, state: ModuleState) -> ModuleRow {
        ModuleRow { module, state, expires_at: None, used: None, limit: None, remaining: None, resets_at: None }
    }

    #[test]
    fn the_client_accepts_each_row_that_a_service_writes() {
        for state in [ModuleState::NotIncluded, ModuleState::Free, ModuleState::Expired] {
            let row = row(ModuleId::Share, state);
            let json = serde_json::to_string(&row).unwrap();
            assert_eq!(serde_json::from_str::<ModuleRow>(&json).unwrap(), row);
        }
    }

    #[test]
    fn null_option_field_is_rejected() {
        let json = r#"{"module":"share","state":"not_included","expires_at":null}"#;
        assert!(serde_json::from_str::<ModuleRow>(json).is_err());
    }

    #[test]
    fn row_validation_truth_table() {
        let observed = 1_800_000_000;
        let mut included = row(ModuleId::Sign, ModuleState::Included);
        included.expires_at = Some(observed + 1);
        assert!(included.validate(observed));
        included.expires_at = Some(observed);
        assert!(!included.validate(observed));

        let mut expired = row(ModuleId::Sign, ModuleState::Expired);
        expired.expires_at = Some(observed);
        assert!(expired.validate(observed));
        expired.expires_at = Some(0);
        assert!(!expired.validate(observed));

        let mut free = row(ModuleId::Share, ModuleState::Free);
        free.used = Some(2);
        free.limit = Some(5);
        free.remaining = Some(3);
        free.resets_at = Some(observed + 1);
        assert!(free.validate(observed));
        free.state = ModuleState::AllowanceUsed;
        assert!(!free.validate(observed));
        free.remaining = Some(0);
        free.used = Some(5);
        assert!(free.validate(observed));
        assert!(!validate_modules(&[free.clone(), free], observed), "duplicates rejected");

        let mut plugins = row(ModuleId::ExternalPlugins, ModuleState::Included);
        plugins.expires_at = Some(observed + 1);
        assert!(plugins.validate(observed));
        let mut metered_plugins = row(ModuleId::ExternalPlugins, ModuleState::Free);
        metered_plugins.used = Some(0);
        metered_plugins.limit = Some(5);
        metered_plugins.remaining = Some(5);
        metered_plugins.resets_at = Some(observed + 1);
        assert!(!metered_plugins.validate(observed));
    }

    #[test]
    fn chat_requires_a_current_included_grant_without_metering() {
        let observed = 1_800_000_000;
        let mut chat = row(ModuleId::Chat, ModuleState::Included);
        chat.expires_at = Some(observed + 1);
        assert!(chat.validate(observed));
        chat.expires_at = Some(observed);
        assert!(!chat.validate(observed));

        for state in [ModuleState::Free, ModuleState::AllowanceUsed] {
            let mut allowance = row(ModuleId::Chat, state);
            let used = u64::from(state == ModuleState::AllowanceUsed);
            allowance.used = Some(used);
            allowance.limit = Some(1);
            allowance.remaining = Some(1 - used);
            allowance.resets_at = Some(observed + 1);
            assert!(!allowance.validate(observed));
        }
    }

    fn lm1_unmetered_vectors(json: &str, module: ModuleId, wire_name: &str) {
        #[derive(Deserialize)]
        struct Fixture {
            keys: std::collections::BTreeMap<String, String>,
            vectors: Vec<Vector>,
        }
        #[derive(Deserialize)]
        struct Vector {
            name: String,
            token: String,
            installation_id: String,
            now: i64,
            status: String,
            receipt: Claims,
        }
        #[derive(Deserialize)]
        struct Claims {
            module: String,
            revision: i64,
            expires_at: i64,
        }

        let fixture: Fixture = serde_json::from_str(json).unwrap();
        let keys: std::collections::BTreeMap<_, [u8; 32]> = fixture
            .keys
            .into_iter()
            .map(|(id, encoded)| {
                let key = URL_SAFE_NO_PAD.decode(encoded).unwrap().try_into().unwrap();
                (id, key)
            })
            .collect();
        for vector in fixture.vectors {
            let actual = verify_module(&vector.token, &vector.installation_id, vector.now, |id| keys.get(id).copied());
            match vector.status.as_str() {
                "invalid" => assert!(actual.is_err(), "{}", vector.name),
                status @ ("valid" | "expired") => {
                    let grant = actual.unwrap_or_else(|_| panic!("{}: expected success", vector.name));
                    assert_eq!(vector.receipt.module, wire_name, "{}", vector.name);
                    assert_eq!(grant.module, module, "{}", vector.name);
                    assert_eq!(grant.validity, if status == "valid" { Validity::Current } else { Validity::Expired }, "{}", vector.name);
                    assert_eq!(grant.revision, vector.receipt.revision, "{}", vector.name);
                    assert_eq!(grant.expires_at, vector.receipt.expires_at, "{}", vector.name);
                    assert_eq!(grant.monthly_limit, None, "{}", vector.name);
                    assert!(verify_module(&vector.token, &vector.installation_id, vector.now, |_| None).is_err(), "removed key: {}", vector.name);
                }
                other => panic!("invalid status {other}: {}", vector.name),
            }
        }
        assert_eq!(serde_json::from_str::<ModuleId>(&format!("\"{wire_name}\"")).unwrap(), module);
        assert_eq!(serde_json::to_string(&module).unwrap(), format!("\"{wire_name}\""));
    }

    #[test]
    fn external_plugins_g0_lm1_vectors() {
        lm1_unmetered_vectors(
            include_str!("../../../linchpin/contracts/firm-apps/fixtures/external-plugins/lm1-external-plugins-vectors.json"),
            ModuleId::ExternalPlugins,
            "external_plugins",
        );
    }

    #[test]
    fn finance_lm1_vectors() {
        lm1_unmetered_vectors(include_str!("../../../linchpin/contracts/firm-apps/fixtures/lm1-finance-vectors.json"), ModuleId::Finance, "finance");
    }

    #[test]
    fn time_lm1_vectors() {
        lm1_unmetered_vectors(include_str!("../../../linchpin/contracts/firm-apps/fixtures/lm1-time-vectors.json"), ModuleId::Time, "time");
    }

    #[test]
    fn draft_lm1_vectors() {
        lm1_unmetered_vectors(include_str!("../../../linchpin/contracts/firm-apps/fixtures/lm1-draft-vectors.json"), ModuleId::Draft, "draft");
    }
}
