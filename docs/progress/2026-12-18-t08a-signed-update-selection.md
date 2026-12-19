# Signed update selection (T08a)

Candidate selection for an update now reuses the existing envelope verifier and
accepted-release state instead of adding a second trust path. Two additions:

- `release::verify_configured` selects the release trust compiled into the build:
  the dedicated synthetic pilot root under `windows-pilot`, otherwise the normal
  firm-stack root (`verify_envelope`). The two modes are already mutually exclusive
  at compile time, so a release trusted by the other mode is refused as an unknown
  signer.
- `release_state::select` verifies a candidate with `verify_configured`, then loads
  the recorded state with the same trust mode and compares. It returns the
  `VerifiedRelease`, whose `manifest_hash` is the immutable digest of the exact
  signed bytes. Selection only reads state; it never writes.

Selection rejects, without mutating state:

| Rejection | Cause |
| --- | --- |
| `Invalid(UnknownKey)` | envelope signed by a key not in the configured trust mode |
| `Invalid(Signature)` | signed bytes tampered or otherwise not the signed manifest |
| `Withdrawn` | the candidate is a signed withdrawal |
| `Corrupt` | recorded state missing fields, corrupt, or verified by another trust mode |
| `Replay` | candidate revision equals or is older than the recorded revision |
| `DigestMismatch` | the candidate reuses a recorded revision with a different manifest digest |

`DigestMismatch` and `Replay` split the existing `RecordError::Conflict` and
`RecordError::Downgrade`/`Unchanged` cases. Recording (`record_accepted`) keeps its
idempotent `Unchanged` behaviour; selection is stricter because it starts an update.

## Missing contract

The signed manifest has no `channel` and no installation/firm binding field
(`linchpin/contracts/firm-apps/firm-stack-v2.md`, ADR 0015 §7): product, release ID,
revision, release type, state and pinned image references only. Selection therefore
binds a candidate only to the configured trust mode, its immutable digest and the
monotonic revision of the local accepted-release state. It does **not** bind to a
channel or installation, and no such field was invented here. Until the contract
carries a channel/installation binding, selection cannot distinguish two channels
sharing one keyring, or a release minted for another installation. This is recorded
as a T09/contract gap, not implemented.

## Proposed T09 signed payload-manifest contract (doc only, not implemented)

Extend the existing envelope; do not add a second trust system. The envelope shape,
keyring, key selection and signature construction stay as they are:

- Envelope: `{ "key_id": <id>, "manifest": <raw bytes>, "signature": <base64> }`.
- Signature input: `"linchpin-release-v3\0" || <raw manifest bytes>`, exactly the
  current `DOMAIN_V2 || manifest` construction with a new domain label. The authority
  signs the raw manifest value verbatim; the verifier never normalizes it.
- Manifest schema 3 reuses schema 2 fields (`product`, `release_id`, `revision`,
  `release_type`, `state`) and adds:
  - `channel`: a bounded identifier (for example `stable`), the field selection
    currently lacks. It is signed, so a build can refuse a release from another channel.
  - `payloads`: an ordered array of `{ "role": <id>, "reference": <repo>@sha256:<64 hex> }`
    for update payloads beyond the fixed container images, validated exactly like
    `images` (unique role, repository-qualified, lowercase-hex digest). `images` keeps
    its meaning.
- Trust mode: unchanged. `verify_configured` gains schema 3 the same way it gains
  schema 2; the pilot root stays a separate compile-time mode, never a second keyring
  inside one build.

Open questions the contract owner must settle before implementation:

- Where `channel` lives (manifest or authenticated feed response) and what each build
  compares it against; a signed channel with no expected value enforces nothing.
- Schema downgrade: whether a schema-3 build must refuse schema-2 envelopes (minimum
  accepted schema per build), since a historical signed schema-2 release otherwise
  stays valid and is replayable on a fresh install with no recorded floor.
- `payloads`: a fixed role allowlist, required/ordered semantics and the repository
  prefix per trust mode, at least as strict as `images`.
- Whether an installation/firm binding is required or is already provided by the
  enrolled-firm feed admission (ADR 0015 §7).

## Verification (Linux, stable toolchain, `scripts/cargo-local.sh`)

- `fmt --all --check` and `git diff --check`: passed.
- `test -p linchpin-firm-setup --locked`: 143 passed.
- `test -p linchpin-firm-setup --features production --locked`: 145 passed.
- `test -p linchpin-firm-setup --features windows-pilot --locked`: 146 passed.
- `clippy -p linchpin-firm-setup --all-targets --locked -- -D warnings`: passed
  (default, `production`, `windows-pilot`).

Only synthetic fixtures and the deterministic test key are used; no production key,
secret, feed capture or trust root was added or changed.

## Gaps and risks

- Selection is not wired into the apply path. `prepare::operation` still verifies and
  records through `verify_envelope` and `check_with`; connecting selection to the
  operator flow is follow-on work and would need the caller to hold the writer lock.
- The configured-trust acceptance path can only be tested with the pilot fixture
  (embedded pilot key); the normal root has no public fixture signed by its private
  key, so the normal-mode acceptance is covered by the test-key seam only.
- The state file is not protected against an administrator replacing or deleting it
  (unchanged from `release_state`), so the monotonic floor is cooperative only.
- No channel/installation binding exists, as above; selection cannot yet distinguish
  channels or installations sharing a keyring.
