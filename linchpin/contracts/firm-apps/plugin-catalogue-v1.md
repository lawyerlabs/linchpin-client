# Plugin catalogue v1: signed index

This is the contract for the signed External Plugins catalogue (lawyerlabs/linchpin-ops#75, spec section 6.2). The licensing authority publishes it. The Linchpin app reads it. The format does not depend on the firm release format, and it uses a different key and signature domain.

**A signature or a catalogue entry is not an approval.** A firm administrator must review and approve each version, as for a private upload.

## Envelope

One JSON object with exactly these members, maximum 256 KiB:

| Member | Value |
|---|---|
| `key_id` | Identifies the trusted key. It matches `^[a-z0-9][a-z0-9._-]{0,63}$`. |
| `catalogue` | The index, as a JSON object. |
| `signature` | Standard base64 of a 64-byte Ed25519 signature. |

The signature input is `linchpin-plugin-catalogue-v1\0`, then the exact bytes of the `catalogue` value. Do not normalize those bytes.

## Index

One JSON object with exactly these members:

| Member | Value |
|---|---|
| `schema` | `1` |
| `revision` | An integer from 1 to 2^53-1. Each new index has a higher revision. |
| `manifests` | 0 to 64 strings. Each string is the exact text of one plugin manifest, maximum 32 KiB of UTF-8. |

- A manifest is a string, so its bytes and its SHA-256 digest stay exact.
- Each package ID appears one time.
- To withdraw a version, publish a new index without it.

## Reader rules

1. Check the size, then find the key by `key_id`. An unknown key is an error.
2. Verify the signature before you use any index value.
3. Refuse unknown, missing or duplicate members, and an unknown `schema`.
4. Refuse the full index if one manifest is not valid or if a package ID appears twice.
5. Refuse a revision that is lower than one the running process has already accepted.
6. If a check fails or the catalogue is not reachable, show no catalogue entries. Installed plugins and private uploads continue to work.

## Transport

`GET /v1/plugins/catalogue` on the licensing authority returns the envelope unchanged. The request has no credential and no firm data. The answer is `503` when no catalogue is configured.

## Limits of this version

- The index has no expiry. A server that is under the control of an attacker can continue to send an old signed index. It cannot add or change a plugin, and each version still needs an approval.
- The app keeps the highest revision in memory only. A restart clears it.

## Fixture

`fixtures/external-plugins/catalogue-envelope.json` is original synthetic data. Its key is the public test seed (32 copies of byte 42), which no real signer uses. Its manifest is `existing_read` from `approval-vectors.json`.
