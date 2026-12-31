# Linchpin Linux x86-64 signed bundle

Run this candidate on a test machine with synthetic firm data. The bundle contains the installer,
Compose files and signed image references. It needs access to the registries to download the
images, to Tailscale to enrol the staff and Share devices, and to Hugging Face to download the
speech model for Record.

## Before you start

**Disk space.** Keep room for these, in addition to the images:

- The speech model: 154 MB in `data/`.
- Recordings: each person can keep up to 5 GB of audio.
- Each backup in `backups/`: all the data, with the 154 MB model and all recordings. Backups are
  not compressed, and old ones are not deleted for you.
- An update: a new backup and a second copy of the data, at the same time.

**Firewall.** Setup downloads the speech model over HTTPS (port 443) from `huggingface.co`, which
sends the large file from a server below `hf.co`. Allow `huggingface.co` and `*.hf.co`, with
names of more than one level such as `us.aws.cdn.hf.co`.

**Proxy.** If this computer reaches the internet through a proxy, add it to `.env` before setup:

```sh
HTTPS_PROXY=http://proxy.example.internal:3128
```

`HTTP_PROXY` and `NO_PROXY` work in the same way. The proxy address must be reachable from a
container, so `127.0.0.1` does not work. Docker needs its own proxy setting to download images.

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
read the signed release name before approving it. For the 0.1.1 candidate:

```sh
./linchpin-stack show release.json
sh setup.sh --signed v0.1.1
```

Follow the two Tailscale enrolment prompts. The Share device needs Funnel rights. Once setup
reports that Linchpin started, open the one-time link on the staff tailnet to register a passkey.
Register a second passkey before using the installation for firm work.

## Record

Record (Capture) saves a meeting's audio in Linchpin and makes a transcript on your server. It
is on after setup, for every staff member. Each person sees only their own recordings. It
transcribes English only.

Setup downloads the speech model. If the download fails, setup says why, and the installation
continues. Record cannot make text until it has the model.

**To get the model again** (after a failed download, or a damaged or deleted file), run these
commands in the installed folder:

```sh
docker compose run --rm init
docker compose restart app
./linchpin-stack check .
```

Setup asks its usual questions again; press Enter to keep the mail settings. It downloads only
the files that are absent or damaged, and continues a partial download. Do not use
`sh setup.sh` for this on an installed release.

Without internet access, put `config.json`, `tokenizer.json` and `model.safetensors` of
`openai/whisper-tiny`, revision `169d4a4341b33bc18d8881c4b69c2e104e1cc0af`, in
`data/app-config/models/whisper-tiny/` as your own user. Then run the same commands.

**To turn Record off**, set `"capture": null` in `data/app-config/app.json`, then run
`docker compose restart app`. Setup keeps this choice, and any other `capture` setting that you
made.

## Sign

Setup prepares Sign when the stack has the Share device. It contacts no Sign
service for a new installation.

**This build has no registration screen.** A new installation cannot activate
Sign yet. Sign also needs outgoing email, which you set up on **Admin > Email**.

Sign keeps each signed PDF, signing certificate page and audit log on your server.
The backup includes these filed records. **It does not include Sign drafts, or
requests that are not filed yet.** Keep your own backups. Linchpin cannot
recover a record that you lose after the signing service erases its copy.

## Operate

`./linchpin-stack check .` checks the running images and service health. Backup archives are
written under `backups/`. The installation state and any interrupted update are tracked in
`.release/`. Keep both alongside `data/`. To resume interrupted setup, rerun the signed command.
If the tool reports an interrupted install or update, run `./linchpin-stack recover .` before
letting staff use the stack.

## Back up

**Warning:** Ask staff to stop and save all recordings before a backup, an update or a stop.
Audio that the browser has not sent yet is only in the browser, so no backup has it.

Backups are manual. Stop Linchpin, make the backup, check it, and start again:

```sh
./linchpin-stack stop .
docker compose run --rm backup
docker compose run --rm backup check
./linchpin-stack start .
```

The first backup shows the recovery key once. Keep the key apart from the server and the backup
files. Copy the backup files to another place.

A backup of 0.1.1 includes recordings, transcripts, their key and the speech model. **A backup
that 0.1.0 made has no recordings.**

Know these limits:

- All that you record or change after the last backup is lost with the server.
- An old backup still has audio and recordings that were deleted or expired later. A restore of
  it brings them back.
- Only audio with a finished transcript expires. When it is older than its owner's retention
  setting, it is deleted, also at the first start after a restore. The transcript stays. Audio
  that is not transcribed, also after a failure, is kept until it has a transcript or its owner
  deletes the recording.
- A person who has the server, or a backup and its recovery key, can decrypt the recordings. Staff
  cannot see each other's recordings in Linchpin, but that does not protect against this person.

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

**On the first update from 0.1.0, make a new backup as soon as the update is complete.** The
backup that the update makes comes from 0.1.0, so it has no recordings.

### Turn on Record after an update from 0.1.0

An update changes the images only. It does not run setup, and it keeps the files of the installed
folder. First complete the update. Then, in the installed folder, take the two setup files from
the new candidate and run setup:

```sh
cp -p desktop-setup.py desktop-setup.py.before-0.1.1
cp -p compose.desktop.yaml compose.desktop.yaml.before-0.1.1
cp /path/to/candidate/desktop-setup.py /path/to/candidate/compose.desktop.yaml .
docker compose run --rm init
docker compose restart app
./linchpin-stack check .
```

Do not do this with the 0.1.0 images: 0.1.0 does not start if the model is absent. Setup turns
Record on for all staff, unless `app.json` already has a `capture` setting. Then make a new
backup.

## Restore on a new computer

**Warning:** The restored Linchpin takes the name and address of the old one. If the old computer
still runs, stop Linchpin on it, and never start it again.

You need the backup file, its recovery key, and the signed download of the **release that made
the backup**, with its `SHA256SUMS`, `SHA256SUMS.sig` and your trusted `bundle-public.pem`.

1. Verify and extract the download as above, into a new private folder, and go into it.
2. In `.env`, use the same `COMPOSE_PROJECT_NAME` and `TS_HOSTNAME` as on the old computer. Set
   `RUN_UID` and `RUN_GID` to the results of `id -u` and `id -g`.
3. Put the backup file in the folder `backups/`. Do not put the recovery key there.
4. Get the signed images, then restore. Replace `RELEASE_NAME` with the name that `show` reports:

   ```sh
   ./linchpin-stack show release.json
   ./linchpin-stack prepare . release.json --approve RELEASE_NAME
   docker compose run --rm restore
   ```

   **Warning:** Always run `prepare` before the restore. Without it, the restore fails.

5. When the restore says that it is complete, do not run the `docker compose up -d` that it shows.
   Install and check the release:

   ```sh
   ./linchpin-stack install . release.json --approve RELEASE_NAME
   ./linchpin-stack check .
   ```

6. Sign in. Access that you removed after the backup is active again, so remove it again. Then
   make a new backup.

A restore of a 0.1.0 backup has no recordings. Update to 0.1.1, then follow
[Turn on Record after an update from 0.1.0](#turn-on-record-after-an-update-from-010).

Keep the pre-update archive for its original release. If the Auth schema changes, an older
release needs its matching database from a compatible backup or rollback copy.

The signed release pins every Linchpin role. The signed bundle also authenticates the Compose
files that pin the Docker Hub Tailscale and NGINX dependencies by digest. The Linchpin Tailscale
role is checked by the stack tool. The Compose pins select the Tailscale containers that run.
