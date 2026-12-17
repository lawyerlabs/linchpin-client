//! Published conformance vectors for the three primitives behind share-v1 (secure-share spec §13).
//!
//! The numbers below are public reference facts, checked against the public documents; the test
//! code is our own. The share-v1 vectors in `vectors/share-v1.json` are our own, not published.
//!
//! - AES-256-GCM: NIST CAVS 14.0, gcmEncryptExtIV256.rsp (2012-08-31), first Count = 0:
//!   256-bit key, 96-bit IV, empty plaintext/AAD and 128-bit tag. Original source:
//!   https://csrc.nist.gov/CSRC/media/Projects/Cryptographic-Algorithm-Validation-Program/documents/mac/gcmtestvectors.zip
//! - HKDF-SHA256: RFC 5869, Appendix A.1: https://www.rfc-editor.org/rfc/rfc5869#appendix-A.1
//! - Argon2id: RFC 9106, section 5.3 (Argon2id test vector, version 19, 32 KiB, 3 passes,
//!   4 lanes, 32-byte tag, with secret and associated data): https://www.rfc-editor.org/rfc/rfc9106#section-5.3

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use argon2::{Algorithm, Argon2, AssociatedData, ParamsBuilder, Version};
use hkdf::Hkdf;
use sha2::Sha256;

type TestResult = Result<(), String>;

fn unhex(text: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    digits.chunks(2).map(|pair| u8::from_str_radix(&pair.iter().collect::<String>(), 16).map_err(|e| format!("bad hex {text:?}: {e}"))).collect()
}

/// Guards: the AES-256-GCM tag construction. Breaks if: the cipher, tag length or nonce handling changes.
#[test]
fn aes_256_gcm_matches_the_nist_cavs_empty_message_vector() -> TestResult {
    let cipher =
        Aes256Gcm::new_from_slice(&unhex("b52c505a37d78eda5dd34f20c22540ea1b58963cf8e5bf8ffa85f9f2492505b4")?).map_err(|e| format!("{e:?}"))?;
    let nonce = Nonce::<Aes256Gcm>::from([0x51, 0x6c, 0x33, 0x92, 0x9d, 0xf5, 0xa3, 0x28, 0x4f, 0xf4, 0x63, 0xd7]);
    let sealed = cipher.encrypt(&nonce, Payload { msg: &[], aad: &[] }).map_err(|e| format!("{e:?}"))?;
    // Empty plaintext: the output is the 16-byte tag alone.
    assert_eq!(sealed, unhex("bdc1ac884d332457a1d2664f168c76f0")?);
    Ok(())
}

/// Guards: the HKDF-SHA256 extract and expand steps. Breaks if: salt/IKM order or the hash changes.
#[test]
fn hkdf_sha256_matches_rfc_5869_test_case_1() -> TestResult {
    let ikm = unhex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b")?;
    let salt = unhex("000102030405060708090a0b0c")?;
    let info = unhex("f0f1f2f3f4f5f6f7f8f9")?;
    let (prk, hk) = Hkdf::<Sha256>::extract(Some(&salt), &ikm);
    assert_eq!(prk.as_slice(), unhex("077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5")?);
    let mut okm = [0u8; 42];
    hk.expand(&info, &mut okm).map_err(|e| format!("{e:?}"))?;
    assert_eq!(okm.as_slice(), unhex("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865")?);
    Ok(())
}

/// Guards: Argon2id v1.3 output for the reference parameters. Breaks if: the variant, version or
/// parameter mapping (memory KiB, passes, lanes) changes.
#[test]
fn argon2id_matches_rfc_9106_section_5_3_with_secret_and_associated_data() -> TestResult {
    let data = AssociatedData::new(&[0x04; 12]).map_err(|e| format!("{e:?}"))?;
    let params = ParamsBuilder::new().m_cost(32).t_cost(3).p_cost(4).output_len(32).data(data).build().map_err(|e| format!("{e:?}"))?;
    let argon = Argon2::new_with_secret(&[0x03; 8], Algorithm::Argon2id, Version::V0x13, params).map_err(|e| format!("{e:?}"))?;
    let mut tag = [0u8; 32];
    argon.hash_password_into(&[0x01; 32], &[0x02; 16], &mut tag).map_err(|e| format!("{e:?}"))?;
    assert_eq!(tag.as_slice(), unhex("0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659")?);
    Ok(())
}
