# Retired firm release v1 interoperability vector

Setup rejects schema 1; this synthetic envelope is retained only as a regression
fixture for that fail-closed behavior.

`release-v1-envelope.json` was generated with Go's standard `crypto/ed25519` from original synthetic inputs. The seed for this test vector is 32 copies of byte `42`; it is test-only and unrelated to any trusted release key. Its key ID is `synthetic-release-test`. The signature covers `linchpin-release-v1\0` followed by the exact bytes of the `manifest` value, including the line breaks and spaces inside that value. The fixture is covered by this repository's MIT or Apache-2.0 licence. It contains no private key, real release artifact, or live deployment data.
