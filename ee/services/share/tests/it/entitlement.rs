use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::entitlement::{ModuleId, verify_module};
use linchpin_share_server::entitlement::{Validity, VerifiedReceipt, verify};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    schema: u8,
    keys: BTreeMap<String, String>,
    vectors: Vec<Vector>,
}

#[derive(Deserialize)]
struct Vector {
    name: String,
    token: String,
    installation_id: String,
    now: i64,
    status: String,
    receipt: Option<Claims>,
}

#[derive(Deserialize)]
struct Claims {
    revision: i64,
    expires_at: i64,
    features: Vec<String>,
}

#[test]
fn verifies_shared_receipt_vectors() -> Result<(), Box<dyn std::error::Error>> {
    for data in [
        include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-v1.json"),
        include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-v2.json"),
    ] {
        let fixture: Fixture = serde_json::from_str(data)?;
        assert_eq!(fixture.schema, 1);
        assert!(!fixture.vectors.is_empty());
        let keys: BTreeMap<_, [u8; 32]> = fixture
            .keys
            .into_iter()
            .map(|(id, encoded)| {
                let key = URL_SAFE_NO_PAD.decode(encoded)?.try_into().map_err(|_| "expected an Ed25519 public key")?;
                Ok::<_, Box<dyn std::error::Error>>((id, key))
            })
            .collect::<Result<_, _>>()?;

        for vector in fixture.vectors {
            let actual = verify(&vector.token, &vector.installation_id, vector.now, |id| keys.get(id).copied());
            let expected = match (vector.status.as_str(), vector.receipt) {
                ("invalid", None) => None,
                (status @ ("valid" | "expired"), Some(claims)) => Some(VerifiedReceipt {
                    validity: if status == "valid" { Validity::Current } else { Validity::Expired },
                    revision: claims.revision,
                    expires_at: claims.expires_at,
                    sign_unlimited: claims.features.iter().any(|name| name == "sign.unlimited_sends"),
                    share_unlimited: claims.features.iter().any(|name| name == "share.unlimited_creations"),
                }),
                _ => return Err(format!("invalid vector: {}", vector.name).into()),
            };
            assert_eq!(actual.ok(), expected, "{}", vector.name);
            if expected.is_some() {
                assert!(verify(&vector.token, &vector.installation_id, vector.now, |_| None).is_err(), "removed key: {}", vector.name);
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct ModuleFixture {
    keys: BTreeMap<String, String>,
    vectors: Vec<ModuleVector>,
}

#[derive(Deserialize)]
struct ModuleVector {
    name: String,
    token: String,
    installation_id: String,
    now: i64,
    status: String,
    receipt: ModuleClaims,
}

#[derive(Deserialize)]
struct ModuleClaims {
    module: String,
    revision: i64,
    expires_at: i64,
    #[serde(default)]
    monthly_limit: Option<u64>,
}

#[test]
fn verifies_lm1_module_vectors() -> Result<(), Box<dyn std::error::Error>> {
    let data = include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-lm1.json");
    let fixture: ModuleFixture = serde_json::from_str(data)?;
    let keys: BTreeMap<_, [u8; 32]> = fixture
        .keys
        .into_iter()
        .map(|(id, encoded)| {
            let key = URL_SAFE_NO_PAD.decode(encoded)?.try_into().map_err(|_| "expected an Ed25519 public key")?;
            Ok::<_, Box<dyn std::error::Error>>((id, key))
        })
        .collect::<Result<_, _>>()?;
    for vector in fixture.vectors {
        let actual = verify_module(&vector.token, &vector.installation_id, vector.now, |id| keys.get(id).copied());
        match vector.status.as_str() {
            "invalid" => assert!(actual.is_err(), "{}", vector.name),
            status @ ("valid" | "expired") => {
                let grant = actual.unwrap_or_else(|_| panic!("{}: expected success", vector.name));
                assert_eq!(grant.validity, if status == "valid" { Validity::Current } else { Validity::Expired }, "{}", vector.name);
                assert_eq!(grant.revision, vector.receipt.revision, "{}", vector.name);
                assert_eq!(grant.expires_at, vector.receipt.expires_at, "{}", vector.name);
                assert_eq!(grant.monthly_limit, vector.receipt.monthly_limit, "{}", vector.name);
                let module = match vector.receipt.module.as_str() {
                    "sign" => ModuleId::Sign,
                    "share" => ModuleId::Share,
                    "redaction" => ModuleId::Redaction,
                    "batch_conversion" => ModuleId::BatchConversion,
                    "mcp_gateway" => ModuleId::McpGateway,
                    "chat" => ModuleId::Chat,
                    "extraction" => ModuleId::Extraction,
                    other => return Err(format!("unknown module in fixture: {other}").into()),
                };
                assert_eq!(grant.module, module, "{}", vector.name);
                assert!(verify_module(&vector.token, &vector.installation_id, vector.now, |_| None).is_err(), "removed key: {}", vector.name);
            }
            other => return Err(format!("invalid status {other}: {}", vector.name).into()),
        }
    }
    Ok(())
}
