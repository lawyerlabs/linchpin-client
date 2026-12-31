# Linchpin Linux x86-64 signed bundle

Run this candidate on a test machine with synthetic firm data. The bundle contains the installer,
Compose files and signed image references. It needs access to the registries to download the
images, and to Tailscale to enrol the staff and Share devices.

## Verify before extraction

Get the archive, its `SHA256SUMS` and `SHA256SUMS.sig` from the release operator. Obtain
`bundle-public.pem` through a trusted channel independently of the download. A rehearsal key
is valid only for the corresponding local test.

From a folder containing the download and separately trusted key, run these commands with
OpenSSL 3 and GNU coreutils. Continue only if both succeed.

```sh
openssl pkeyutl -verify -pubin -inkey bundle-public.pem -rawin \
  -in SHA256SUMS -sigfile SHA256SUMS.sig &&
sha256sum --strict --check SHA256SUMS
```

## Install

Use Linux on x86-64, Docker Engine 29 or newer with the containerd image store, and Docker Compose
2.24.4 or newer. Run as the ordinary user who owns the extracted folder and can use Docker.
Docker access gives that user control of the daemon. Do this in your own terminal because setup
prints a one-time sign-in credential.

Extract the verified archive into a fresh private directory. Go into the extracted folder and
read the signed release name before approving it. For the 0.1.0 candidate:

```sh
./linchpin-stack show release.json
sh setup.sh --signed v0.1.0
```

Follow the two Tailscale enrolment prompts. The Share device needs Funnel rights. Once setup
reports that Linchpin started, open the one-time link on the staff tailnet to register a passkey.
Register a second passkey before using the installation for firm work.

`./linchpin-stack check .` checks the running images and service health. Backup archives are
written under `backups/`. The installation state and any interrupted update are tracked in
`.release/`. Keep both alongside `data/`. To resume interrupted setup, rerun the signed command.
If the tool reports an interrupted install or update, run `./linchpin-stack recover .` before
letting staff use the stack.

## Migrating a bundled Draft installation

Use verified restore into a separate, clean schema 5 stack. Ordinary image updates refuse this topology change. Never replace the running stack's Compose files in place. Rehearse with synthetic data before release.

1. While the old host is available, inventory enabled and disabled apps, identities, staff permissions and template publishers. Retain the signed Draft package for recovery even for an expired firm. Verify it with the new tool using `linchpin-stack app-show DOWNLOAD_FOLDER draft`. Keep it outside the stack. Check free space for the archive, restored state, image and rollback copy. Keep the original host intact.
2. Fence staff traffic and stop the old stack with its own `linchpin-stack stop .`. Run `docker compose run --rm backup` there and verify the archive with the recovery key. Preserve other app data, signing materials and separately managed secrets using their own procedures. A core archive alone cannot move Finance or Time.
3. In the new verified bundle use the same host identity and a separate Compose project. Prepare the signed release with `./linchpin-stack prepare . release.json --approve RELEASE_NAME`. Copy the encrypted archive into backups. Run `docker compose run --rm restore` and supply the key interactively. Confirm only after the original is stopped. A failed restore must finish before setup. Never run two copies of a Tailscale identity.
4. Run `sh setup.sh --signed RELEASE_NAME` on the restored stack. Setup checks the existing Draft key, identity, credentials and lock before redirecting manifest discovery. A configured `template_assistant` or custom connection requires review before migration. The package can reach only Auth and Plugins. Keep the old installation if the firm needs that connection. Never reset a key to clear a refusal.
5. For a previously installed Draft, use `./linchpin-stack app-install . DOWNLOAD_FOLDER --approve "linchpin.draft VERSION"` with the exact title reviewed in step 1. This installs the service without granting staff access. Keep uninstalled data dormant. Compare prior approvals and grants, including disabled status, against the restored database. Never auto-approve a changed manifest.
6. Run `./linchpin-stack check .`. Confirm document histories, proceedings, templates, audit, Word export and recovery access before opening traffic. A failure before cutover leaves the original archive intact. Stop and fence the replacement before restoring the original release and matching backup. Once writes resume, preserve the newest state and repair forward. Never overwrite it with the pre-migration archive.

## Updating within a compatible stack

Before updating, make and check a backup with the installed release to register the recipient
and verify the recovery key. The update needs space in `backups/` for a verified encrypted
archive and in the stack filesystem for a rollback copy. Keep the recovery key independently
of the server. Extract the verified candidate to a separate staging folder and keep the
installed stack files and settings in place.

From the installed stack folder, use the new candidate's tool and envelope. Approve the name
reported by its `show` command.

```sh
/path/to/candidate/linchpin-stack update . /path/to/candidate/release.json --approve RELEASE_NAME
```

Keep the pre-update archive for its original release. If the Auth schema changes, an older
release needs its matching database from a compatible backup or rollback copy.

The signed release pins every Linchpin role. The signed bundle also authenticates the Compose
files that pin the Docker Hub Tailscale and NGINX dependencies by digest. The Linchpin Tailscale
role is checked by the stack tool. The Compose pins select the Tailscale containers that run.
