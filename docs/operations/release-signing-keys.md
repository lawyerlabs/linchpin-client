# Release signing keys

Setup (`apps/firm-setup/src/release.rs`, `KEYS`) installs or updates only from a release
envelope signed by one of two Ed25519 keys. Whoever holds either key can push code to every
firm, so custody matters.

| Key | Id | Held in | Use |
|---|---|---|---|
| Release | `release-20261218-b164cfbb` | GitHub `release` environment secret `LINCHPIN_RELEASE_SIGNING_KEY` (base64 seed); copy in the owner's Bitwarden | Signs every release |
| Recovery | `recovery-20261218-82a1f218` | Owner's Bitwarden only | Rotation only; never in CI |

The `release` environment requires approval from `lawyerxlabs` and runs for `v*` tags only.
Pull-request jobs never see the secret. GitHub secrets cannot be read back.

Custody limit: the release key is a copyable secret, not a KMS key. A workflow change
approved on a tag could leak it, and there is no per-signature audit log. AWS or Google KMS
is the upgrade path; it changes only where signing happens, not the verifier.

## Signing

`deploy/firm/release-signer` (Go standard library only) reads the seed from
`LINCHPIN_RELEASE_SIGNING_KEY`, refuses a `-key-id` that does not match the seed's public key,
and writes the envelope:

    (read -rs LINCHPIN_RELEASE_SIGNING_KEY; export LINCHPIN_RELEASE_SIGNING_KEY; \
      release-signer -key-id release-20261218-b164cfbb manifest.json > envelope.json)

`read -rs` takes the pasted seed without echo, so it never enters shell history or the process
list. The manifest must be one JSON object with no leading or trailing whitespace; it is signed
as written.

No CI job signs a release. [Make a firm release](firm-release.md) shows how to build the manifest and
when to sign it.

## Rotate the release key (planned)

1. Generate a new Ed25519 keypair; id is `release-<yyyymmdd>-<first 4 bytes of sha256(public key), hex>`.
2. Add the public key to `KEYS`; keep the old one. Ship a Setup build with both, signed by the
   current release key. Wait until firms have updated.
3. Store the new seed in the `release` secret and Bitwarden; sign later releases with it.
4. In a later build, remove the old key.

## Leak or loss of the release key

1. Delete the `LINCHPIN_RELEASE_SIGNING_KEY` secret. Stop approving `release` runs.
2. Create a new release keypair. Build a Setup that trusts the new key and the recovery key,
   without the leaked key.
3. Sign that release with the **recovery key** (signer, from a trusted machine, supplying the
   seed with `read -rs` as above). Installed Setups accept it because the
   recovery key is trusted, then trust the new key from then on.
4. Store the new seed; audit releases signed since the suspected leak.

## Leak or loss of the recovery key

Rotate it like a release key, signing with the release key. If both are lost or leaked,
firms must reinstall Setup by hand: there is no remote recovery.

## App plugin key (`app-plugin-20261223-f1f677a0`)

An app plugin turns on product code that is already in a signed release. ADR 0026 decision 2
requires a separate key for its manifest. Draft is the only app plugin.

| Item | Rule |
|---|---|
| Key | Ed25519, used only for app plugin manifests. Its signature domain is `linchpin-app-plugin-v1`, so its signature is not valid for a release, and a release signature is not valid here. |
| Id | `app-plugin-<yyyymmdd>-<first 4 bytes of sha256(public key), hex>` |
| Private key | Owner's Bitwarden only. Never in GitHub, CI, a firm stack or this repository. |
| Public key | Compiled into `ee/services/plugins`. No setting can change it. |
| Signed files | The manifest and its signature are in `ee/services/plugins/draft-package/` and ship in the plugin service image at `/opt/linchpin/draft-package/`. |

The owner signs by hand, because the manifest changes only when the firm must approve
something new. A normal release does not change it and needs no new signature. A changed
manifest needs a new signature and a new approval by each firm. Until a firm approves it,
staff of that firm cannot use Draft.

**First key.** The private key is only in the owner's Bitwarden since 2026-12-23. An agent
made it on the development server at the owner's request, and the server copy was deleted.

**Sign.** Run this from the repository root. Paste the seed from Bitwarden, then press Enter.
The seed does not show, and it does not enter the shell history:

    (cd deploy/firm/release-signer && go build -o /dev/shm/release-signer .) && \
    (read -rs LINCHPIN_RELEASE_SIGNING_KEY; export LINCHPIN_RELEASE_SIGNING_KEY; \
      /dev/shm/release-signer -app-plugin -key-id app-plugin-20261223-f1f677a0 \
      ee/services/plugins/draft-package/manifest.json > ee/services/plugins/draft-package/manifest.sig)

`the_shipped_manifest_verifies_with_the_operator_key` checks the result. The signer adds no
newline, and the service refuses a signature file that has one.

**Rotate.** Make a new key, sign the same manifest bytes, and replace the public key and the
signature in one release. The manifest digest does not change, so firms do not approve again.

**Leak.** Rotate at once. The leaked key alone cannot reach a firm: the service refuses every
upload of an app plugin, and the manifest comes only from a release that the release key
signed.

**Loss.** Rotate. No recovery key is needed, because the release key delivers the new public
key.

## Pilot key

`windows-pilot-5a362ce126c2` is synthetic and compiled only under `windows-pilot`. The
production build gate rejects it.

## App package key

An app package is the separate download of an app, for example Finance. It has its own key and signature domain,
`linchpin-app-package-v1`. A signature of a release or of an app manifest is not valid for a package.
The format is in [app-package-v1](../../linchpin/contracts/firm-apps/app-package-v1.md).

| Item | Rule |
|---|---|
| Id | `app-package-<yyyymmdd>-<first 4 bytes of sha256(public key), hex>` |
| Private key | Owner's Bitwarden only. Never in GitHub, CI, a firm stack or a repository. |
| Public key | `KEYS` in `crates/app-package`, and the key list of the licensing service. No setting of a firm can change it. |

There is no key in `KEYS` yet, so no released program accepts a package. The owner makes the key.

**Sign.** The owner signs by hand. The seed does not show, and it does not enter the shell history:

    (read -rs LINCHPIN_RELEASE_SIGNING_KEY; export LINCHPIN_RELEASE_SIGNING_KEY; \
      release-signer -app-package -key-id <key id> package.json > finance.json)

**Rotate.** Add the new public key to `KEYS` and to the licensing service. Ship a release, and wait until the firms
have it. Then sign with the new key, and remove the old key in a later release.

**Leak.** Remove the public key from the licensing service. It then gives no package with that key. Ship a release
without the key. The new tool can still remove or update an app that the old key signed.
