//! The shared vectors: the licensing service reads the same file.

mod download;

use linchpin_app_package::{Error, HOST_CONTRACT, Key, MAX_ENVELOPE_BYTES, Package, PackageId, State, verify_with};
use serde::Deserialize;

const VECTORS: &str = include_str!("../../../../linchpin/contracts/firm-apps/fixtures/app-package-v1-vectors.json");
// The public test seed makes this key.
const KEYS: &[Key] = &[(
    "synthetic-b600306c",
    [
        25, 127, 107, 35, 225, 108, 133, 50, 198, 171, 200, 56, 250, 205, 94, 167, 137, 190, 12, 118, 178, 146, 3, 52, 3, 155, 250, 139, 61, 54, 141,
        97,
    ],
)];

#[derive(Deserialize)]
struct Vector {
    name: String,
    envelope: String,
    result: String,
}

fn vectors() -> Vec<Vector> {
    serde_json::from_str(VECTORS).unwrap()
}

fn good(name: &str) -> Package {
    let vector = vectors().into_iter().find(|vector| vector.name == name).unwrap();
    verify_with(vector.envelope.as_bytes(), KEYS).unwrap()
}

#[test]
fn each_vector_has_its_result() {
    let results: Vec<_> = vectors()
        .into_iter()
        .map(|vector| {
            let result = match verify_with(vector.envelope.as_bytes(), KEYS) {
                Ok(_) => "good",
                Err(Error::Signature) => "signature",
                Err(Error::UnknownKey) => "key",
                Err(Error::Package) => "package",
                Err(Error::Envelope | Error::TooLarge) => "envelope",
            };
            (vector.name, vector.result, result)
        })
        .collect();
    assert!(results.len() > 20);
    for (name, expected, result) in results {
        assert_eq!(result, expected, "{name}");
    }
}

#[test]
fn only_an_active_package_for_this_host_contract_can_be_installed() {
    let finance = good("finance");
    assert!(finance.can_install());
    assert_eq!((finance.title().as_str(), finance.id, finance.revision), ("linchpin.finance 1.2.0", PackageId::Finance, 7));
    assert_eq!(finance.requires, [(PackageId::Register, 2)]);
    let withdrawn = good("a withdrawn package verifies");
    assert!(withdrawn.state == State::Withdrawn && !withdrawn.can_install());
    let other = good("another host contract verifies");
    assert!(other.host_contract != HOST_CONTRACT && !other.can_install());
}

#[test]
fn a_large_file_is_refused_before_it_is_read() {
    assert_eq!(verify_with(&vec![b' '; MAX_ENVELOPE_BYTES + 1], KEYS).unwrap_err(), Error::TooLarge);
}

#[cfg(not(feature = "synthetic"))]
#[test]
fn a_normal_build_does_not_trust_the_public_test_key() {
    for vector in vectors() {
        assert!(linchpin_app_package::verify(vector.envelope.as_bytes()).is_err(), "{}", vector.name);
    }
}

#[test]
fn each_trusted_key_has_the_id_of_its_public_key() {
    assert!(!linchpin_app_package::KEYS.is_empty());
    for (id, key) in linchpin_app_package::KEYS {
        assert!(id.ends_with(&format!("-{}", &linchpin_app_package::sha256_hex(key)[..8])), "{id}");
    }
}
