# Firm release v4: plugin service in the signed firm release

This is a design record for the schema-4 release envelope, not a signed release,
an approved contract, or authority to apply one. It extends the schema-3
verifier in `apps/firm-setup/src/release.rs`; it does not add a second trust
system. The envelope shape, keyring, key selection, channel and payload rules
are unchanged from schema 3.

## Delta from v3

- **Domain separation.** The signature input is `"linchpin-release-v4\0" || <raw
  manifest bytes>`. The manifest `schema` selects the domain, so a v3 signature
  never verifies as v4 and vice versa, even with the same key.
- **One more image role.** `images` is exactly the six schema-3 roles in order,
  followed by one more role, `plugins`. The `plugins` image role runs only the
  firm plugin service, which gets no container-engine access.
- **Schema 3 stays verifiable.** Existing schema-3 releases verify unchanged.
  The configured path accepts schemas 3 and 4; the `windows-pilot` path still
  accepts schema 2 only.

## Limit: Windows start

The Windows setup verifies schema 4 but cannot start the plugin service yet. It refuses a schema 4 release before it
downloads or changes anything. The feed must not move to schema 4 before a distributed setup can start the service.

## Rollout order

1. Setup support for schema 4 ships in a schema-3 release first, so installed
   setups can verify both schema 3 and schema 4 while the authority continues
   serving a schema-3 release.
2. Only after that setup is distributed should the authority's configured
   envelope move to schema-4 releases with the `plugins` role. The feed change
   needs separate operator approval.
3. Rollback to schema 3 removes the plugin service. Old setups continue running
   their verified schema-3 stack but reject schema-4 updates.

## Evidence

- `fixtures/release-v4-envelope.json` is a synthetic schema 4 envelope that the public test seed signs. The Rust
  verifier accepts it, and the Go signer in `deploy/firm/release-signer` makes the same bytes.
- The licensing authority in `lawyerlabs/linchpin-ops` does not accept schema 4 yet. That change belongs to the feed
  change in step 2.
