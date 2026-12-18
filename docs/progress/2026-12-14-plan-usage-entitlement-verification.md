# Plan and usage receipt verification

The first #247 slice implements the LP1 receipt verifiers in the Go signing
service and Rust Share service. Both take the expected installation ID, trusted
public key lookup and Unix observation time from their caller. They distinguish
verified expiry from invalid input. A signed feature is usable only while the
receipt is current.

The envelope is bounded to 4,096 bytes. The key ID is 1–32 characters from
`[a-z0-9_-]`. The two binary segments use canonical unpadded base64url.
The JSON object contains `installation_id` (a non-nil lowercase hyphenated UUID),
`revision`, `issued_at`, `expires_at` (positive signed 64-bit integers), and a
nonempty `features` array. Both services consume the same original synthetic
vectors and reject receipts whose issuer key has been removed.

Local checks covered the Sign Go packages under the race detector and the
Share service integration suite and Clippy. The binaries still use their
existing service boundaries. Activation persistence, service authorization,
admission, accounting and Admin UI are subsequent slices. No provider,
issuer or hosted platform was contacted.
