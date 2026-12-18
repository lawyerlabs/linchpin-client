use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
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
