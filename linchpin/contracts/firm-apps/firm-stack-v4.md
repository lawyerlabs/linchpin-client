# Firm release v4: plugin, Draft and CanLII services in the signed firm release

This is a design record for the schema-4 release envelope, not a signed release,
an approved contract, or authority to apply one. It extends the schema-3
verifier in `apps/firm-setup/src/release.rs`; it does not add a second trust
system. The envelope shape, keyring, key selection, channel and payload rules
are unchanged from schema 3.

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
- **Schema 3 stays verifiable.** Existing schema-3 releases verify unchanged.
  The configured path accepts schemas 3 and 4; the `windows-pilot` path still
  accepts schema 2 only.

## Limit: Windows start

The Windows setup verifies schema 4 but cannot start the plugin, Draft and CanLII services yet. It refuses a schema 4 release before it
downloads or changes anything. The feed must not move to schema 4 before a distributed setup can start these services.

## Rollout order

1. Setup support for schema 4 ships in a schema-3 release first, so installed
   setups can verify both schema 3 and schema 4 while the authority continues
   serving a schema-3 release.
2. Only after that setup is distributed should the authority's configured
   envelope move to schema-4 releases with the `plugins`, `draft` and `canlii` roles. The feed change
   needs separate operator approval.
3. Rollback to schema 3 removes the plugin, Draft and CanLII services. Their data folders stay. Old setups continue running
   their verified schema-3 stack but reject schema-4 updates.

## Evidence

- `fixtures/release-v4-envelope.json` is a synthetic schema 4 envelope that the public test seed signs. The Rust
  verifier accepts it, and the Go signer in `deploy/firm/release-signer` makes the same bytes.
- The licensing authority in `lawyerlabs/linchpin-ops` must have the same roles before the feed change in step 2.
