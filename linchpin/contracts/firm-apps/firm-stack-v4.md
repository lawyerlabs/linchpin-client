# Firm release v4: plugin, Draft and CanLII services in the signed firm release

This is a design record for the schema-4 release envelope, not a signed release,
an approved contract, or authority to apply one. It extends the schema-3
verifier in `apps/firm-setup/src/release.rs`; it does not add a second trust
system. The envelope shape, keyring, key selection and channel rules are
unchanged from schema 3.

## Delta from v3

- **Domain separation.** The signature input is `"linchpin-release-v4\0" || <raw
  manifest bytes>`. The manifest `schema` selects the domain, so a v3 signature
  never verifies as v4 and vice versa, even with the same key.
- **Three more image roles.** `images` is exactly the six schema-3 roles in order,
  followed by `plugins`, `draft` and `canlii`. The `plugins` role runs only the firm plugin
  service. The `draft` role runs only the Draft service (ADR 0026 decision 13).
  The `canlii` role runs only the backend of the CanLII plugin.
  No service gets container-engine access. No schema 4 release was
  distributed before `draft` and `canlii` were added.
- **No payloads.** Schema 4 has no `payloads` list, and a schema 4 release with a
  payload is refused. The schema 3 payloads are the Windows setup files, and
  Linchpin has no Windows program (ADR 0015). Schema 3 keeps its payload rules.
- **Schema 3 stays verifiable.** Existing schema-3 releases verify unchanged.
  The configured path accepts schemas 3 and 4; the `windows-pilot` path still
  accepts schema 2 only.

## Rollout order

The Compose guided setup (`linchpin-stack`) installs and updates only schema 4
releases. The retired Windows setup refuses a schema 4 release before it downloads
or changes anything.

1. The licensing authority must accept the schema 4 rules in this record first.
2. Then the operator signs a schema 4 release and moves the feed to it. The feed
   change needs separate operator approval.

## Evidence

- `fixtures/release-v4-envelope.json` is a synthetic schema 4 envelope that the public test seed signs. The Rust
  verifier accepts it, and the Go signer in `deploy/firm/release-signer` makes the same bytes.
- The licensing authority in `lawyerlabs/linchpin-ops` must have the same roles
  and refuse payloads before the feed change.
