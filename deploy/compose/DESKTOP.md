# Install the staff app with the guided setup

This runs Auth, the web app and Share in Docker on Linux. On Windows, it runs in WSL. The
stack has two Tailscale devices, so the computer itself does not need Tailscale:

- The staff device. Only the firm's tailnet can open it.
- The Share device. It has a public address for the people who receive files. It
  serves only the recipient pages.

One guided command does the setup and gives the first administrator a sign-in
link.

You need:

- Linux: Docker Engine 28.1 or later. Windows: WSL, with that Docker Engine in it or Docker Desktop.
  Mac: Docker Desktop. Mac is not tested.
- Docker Compose 2.24.4 or newer.
- Git.
- A Tailscale account that can add devices to the firm's tailnet.
- For Share: a Tailscale Owner, Admin or Network admin. This person permits
  [Tailscale Funnel](https://tailscale.com/kb/1223/funnel) for the tailnet.
- The first administrator's name and email.

A mail server is optional. You can add it later. See
[Run without email](README.md#run-without-email) for the limits.

## Install

**Warning:** setup prints a sign-in link. The link is a credential. Run setup in
your own terminal. Do not run it through an agent or a tool that keeps the
output.

**Warning:** On Windows, use a WSL terminal for all commands. Keep the folder in
the WSL home folder, not below `/mnt/c`. Linchpin's data is in this folder, and
a Windows drive does not keep the owners of the files.

1. Get the files:

   ```sh
   git clone https://github.com/lawyerlabs/linchpin-client.git
   cd linchpin-client/deploy/compose
   cp desktop.env .env
   ```

2. Run setup as your own user, without `sudo`, and answer the questions. The
   first run builds Linchpin from source, which can take a long time:

   ```sh
   sh setup.sh
   ```

   Setup has 4 steps. Steps 1 and 2 each show a link to a Tailscale page. The two
   links are different, because each one adds another device. Approve each page once,
   then return to the terminal. If the tailnet does not permit Funnel, setup shows the
   page where you permit it.

   To install without Share, press Ctrl+C when setup waits at step 2. You can
   run setup again later to add Share.

3. Wait until the terminal shows `Linchpin is started`. If setup stops before that,
   run the same command again. It continues.
4. On a device in the firm's tailnet, open the link that setup printed. Select
   **Create passkey and sign in**.
5. Open `/passkeys` and register a second passkey on another device.
6. Open `/app/admin/onboarding`. Use the checklist to add the firm details and
   the people.

**Docker asks for permission.** On Linux, and with Docker Engine in WSL, your user must be in the
Docker group. **Warning:** this gives your user full control of the computer through Docker. Run
`sudo usermod -aG docker "$USER"`, sign out and sign in again. Then run setup again.

The link works once and expires after 15 minutes. To get a new link:

```sh
docker compose run --rm admin-link
```

After the first completed sign-in, no command makes a link.

## Use Share

A signed-in person opens `/app/share`, publishes files and sends the link. To stop
one person's sending, open **People**, select the person and select **Disable
Share sender**.

Recipients open the link in a browser. They do not need Tailscale. A new public
address can take up to 10 minutes to work.

The Free plan has no monthly publication limit for files or notes. Share records
monthly usage and still applies upload and recipient protections.

## Use a paid Share plan

Share applies a paid licence only if it has Linchpin's public licence keys, and an
administrator can enter a licence code only if this deployment is enrolled.

1. Get the `LINCHPIN_LICENCE_KEYS` value and the licensing address from Linchpin.
2. Add them to `.env`. Copy the keys exactly:

   ```sh
   LINCHPIN_LICENCE_KEYS=<key ID>:<key>,<key ID>:<key>
   LINCHPIN_LICENCE_ORIGIN=https://licence.example.invalid
   ```

3. Run `docker compose run --rm init` again. Setup enrols this deployment.
4. Run `docker compose restart app share share-manage`.
5. Sign in as an administrator and open **Plan and usage** (`/app/admin/plan`).
6. Enter the code in **Licence code** and select **Activate licence**.

If you did not add Sign, the page can say "The licence was applied to Share but not
to Sign." Confirm the paid plan in the Share part of the page. After you
[add Sign](#add-sign), Sign reads the same licence from the licensing service. This
setup does not prove that a real purchase works.

Setup adds the keys in `.env` to Share's `data/share-config/plan.json`. A key with
the same key ID replaces the saved key. Other saved keys stay, and an empty value
changes nothing. A wrong value stops setup before anything changes.

**Warning:** Share stops new publications if you remove the key of the applied
licence.

To remove a key, delete it from `.env` and from `keys` in
`data/share-config/plan.json`. Then run `docker compose restart share share-manage`.

## Record

Guided setup turns Record (Capture) on for every staff member. Each person sees
only their own recordings. It transcribes English only. Each person can delete
their recordings on **Recordings**, and choose how long to keep audio on
**Settings**, then **My recordings**. If a transcription fails, select **Try
again**. No other speech model is part of 0.1.1.

Setup downloads the `openai/whisper-tiny` speech model (154 MB) from
`huggingface.co`. Allow HTTPS to `huggingface.co` and `*.hf.co`. If this
computer uses a proxy, set `HTTPS_PROXY` in `.env` first.

If the download fails, setup says why and still finishes. To try again:

```sh
docker compose run --rm init
docker compose restart app
```

To turn Record off, set `"capture": null` in `data/app-config/app.json`, then
run `docker compose restart app`. A later setup keeps this choice. See
[Capture](../../docs/features/capture.md) for limits.

## Add Sign

**Warning:** Sign sends documents to services that LawyerLabs operates. Get the
firm's approval first.

Setup prepares Sign when the stack has the Share device. It has the service
addresses built in. It contacts neither service for a new installation.

An administrator then registers the firm on **Admin > Signing** with an emailed
six-digit code. See
[Activation](../../docs/features/document-signing.md#activation).
**Registration is not open yet.** It opens when the approved terms and privacy
statement are set on the server.

- **Warning:** Sign needs the Share device. If you left Share for later, setup
  does not add Sign. It says so. Add the Share device first.
- Set up email. Sign cannot send invitations without it.
- An installation that already has saved Sign addresses keeps them, and keeps
  working. Setup does not ask such a firm to register.
- Setup on a new installation requires registration, also when `.env` names the
  addresses.

## Use Convert

Convert changes one typed PDF or Word file to text. It is in the menu for each person who can sign in. It does not
read scans or pictures. The file and the text stay on this computer and in the browser, and Linchpin does not keep them.

Keep about 1.2 GB of memory free for it.

To turn it off:

1. In `data/app-config/app.json`, change the value of `convert` to `null`.
2. Start the app again: `docker compose restart app`.

A later setup or update keeps this choice. To turn it on again, remove `convert` from the file, run
`docker compose run --rm init`, then restart the app.

## Use External Plugins and Draft

The plugin service runs in the stack. Draft requires a separate installation. An administrator must activate the applicable licence and grant access.

1. Get these values from Linchpin, and add them to `.env`. The keys are public:

   ```sh
   LINCHPIN_LICENCE_ORIGIN=https://licence.example.invalid
   LINCHPIN_LICENCE_KEYS=<key ID>:<key>
   LINCHPIN_CATALOGUE_KEYS=<key ID>:<key>
   ```

2. Run `docker compose run --rm init` again. Setup enrols this deployment.
3. Run `docker compose restart app plugins`.
4. In **Settings**, open **Manage plugins** and enter the activation code.

On a schema 5 stack, install Draft separately. Keep any existing `data/draft-package/` for rollback.

### Add Draft, Finance, Time or Assistant

Draft, Finance, Time, Assistant and the Register are separate signed downloads. They are not in the release or in this setup.
[Apps](RELEASE.md#apps) shows how to install them with a button in the staff app, or with commands. Setup makes their network, settings and folders,
also if the firm never installs them. The service `app-gate` is the only way between Linchpin and an app.

### Use the CanLII plugin

The CanLII backend is in the stack. It can reach only `api.canlii.org`.

1. Get an API key from CanLII for your firm.
2. In **Settings**, open **Manage plugins**, then **Available**. For the CanLII
   plugin, select **Review and install**.
3. Compare the destination with `https://canlii-proxy:8443/v2/action`.
4. Enter the CanLII key, choose the staff who can use the plugin, and select
   **Approve and install**.

**Warning:** A search sends the words that staff type to CanLII. Do not type client
information.

An earlier setup gets the backend when you [update it](#update-an-earlier-setup). If
Docker reports that a network range overlaps, see
[Check the stack](#check-the-stack).

### Use the LegalX plugin

LegalX requires a paid plan and a firm key. Guided setup enables the hosted
destination. An administrator still has to approve it.

1. [Activate External Plugins](#use-external-plugins-and-draft) and get your firm's
   key from LegalX.
2. In **Settings**, open **Manage plugins**, then **Available**. For LegalX,
   select **Review and install**.
3. Compare the destination with `https://plugins.linchpinpractice.com/legalx/v2/action`.
   If it differs, stop and check the setup.
4. Enter the key, choose who can use LegalX and select **Approve and install**.

**Warning:** A search sends the firm's key and the search words to the hosted
LegalX service. Do not enter client information.

### Move from the local LegalX backend

An [update](#update-an-earlier-setup) keeps the local backend if
`compose.legalx.yaml` is still in the stack. Setup leaves custom backend and
key mount settings alone. These steps are for the original guided overlay only.

1. Update the guided stack with the overlay still enabled and start it in its
   usual folder. Back up the stack and plan a maintenance window. Keep the old
   image for rollback. Do not uninstall LegalX or delete its key.
2. In the stack folder, as its owner, run this command on the Docker host
   with Python 3.11 or later. Use the local Docker context and a terminal
   without Compose or Linchpin overrides. For a signed release, put
   `linchpin-stack` on your command path.

   ```sh
   python3 desktop-setup.py --migrate-legalx
   ```

3. Check the project name, then type `MIGRATE` to continue. Any other answer
   cancels. The command checks the overlay, backend settings, running services
   and network membership. If any check fails, leave the local setup in place
   and ask the operator to review it.
4. The command saves `.env.before-legalx`, removes the overlay and image
   setting from `.env`, stops plugins and the local backend and proxy, and runs
   setup. Answer the usual setup questions. After setup switches to hosted
   LegalX, the command removes the two local LegalX containers, starts the stack
   and removes their three networks. It keeps the encrypted key and staff access.
5. In **Manage plugins**, open LegalX and select **Review this version**.
   Check the hosted destination above, approve it and verify staff access.
   The old approval does not cover the new destination.

If interrupted after the settings change, or to roll back, preserve any later
changes to `.env`, then restore `.env.before-legalx` as `.env`. Run
`docker compose run --rm init`, then `docker compose up -d` (for signed
releases, `linchpin-stack start .`) and `docker compose restart plugins`.
Review the local destination `https://legalx-proxy:8443/v2/action` again.
The migration refuses to overwrite an existing rollback copy. Move it to a
safe place before retrying.

After restoring a backup from a local installation, run setup with the
intended stack files before restarting plugins.

## What setup does

`setup.sh` runs on the computer:

- It checks Docker and Docker Compose.
- It sets `RUN_UID` and `RUN_GID` in `.env` to your user.
- On a new installation, it sets `SHARE_NETWORK` to a range that no Docker network and no
  route of the computer uses. It never changes the range of an installation that has data or
  networks. On a Mac it compares only the Docker networks.
- It runs `docker compose run --rm init`, and then `docker compose up -d`. If the first
  command fails, it does not start Linchpin.

You can also run `docker compose run --rm init` yourself, for example to change a setting. That
command does not change `.env`, and it does not start Linchpin. It does these steps:

1. It connects the two Tailscale devices. It shows the page where you add each
   device to your tailnet. It also tells you if HTTPS or Funnel is off in the
   tailnet.
2. It asks for the first administrator and, optionally, the mail server. It does
   not show the mail password. It stores the password in `data/mail-config`, in
   a file that only your user can read.
3. It creates the certificates, the Auth store, the service credentials, the
   settings of the plugin service and Draft, the Share store and the storage for firm details in the folder `data/`.
4. It prints the link. Docker keeps no log of the setup output.

If setup stops, run the same command again. It continues. If Auth initialization
was interrupted, give the same administrator name and email.

## Add or change email

An administrator can add or change the mail server in the browser. You need a
passkey that you registered before you signed in. After you register a new
passkey, sign out and sign in again.

1. In **Get started**, open the **Email** step. You can also use **Settings**, then
   **Email**. If email is already set up, select **Change email server**.
2. Enter the mail server and its password. Select **Test with a passkey**.
3. Linchpin sends a code to your address through the new server. Enter the code.
   Select **Save email settings**.

The earlier server stays in use until you enter the code. Linchpin then tells
each administrator about the change through the earlier server. You do not
restart Linchpin. The mail server must support STARTTLS or TLS. It cannot be a
program on the same computer.

If no administrator can sign in, use setup on the server:

**Warning:** Setup does not send a test email. Keep a passkey that works until
you have signed in with an emailed code. Without it, wrong mail settings can
stop your sign-in.

**Warning:** Do not change the mail server in the browser while setup runs.

1. Run `docker compose run --rm init` again.
2. Answer `y` to the email question. Setup shows the mail server in use, but not
   its password. Enter all the mail settings again.
3. Sign in with an emailed code to test the settings.

Sign-in emails and Sign use the same mail setting. If an earlier setup has two
different mail servers, setup shows both, and you select one.

If Linchpin refuses the new settings, the earlier settings stay in use. The page
and setup cannot turn email off again. In setup, the mail server must support
STARTTLS.

## Update an earlier setup

**Warning:** After `git pull`, do not start the stack before you run setup. The
staff address does not work until setup has updated the stack's settings.

**Warning:** Make [a backup](#back-up-and-restore) before the update. Setup moves
the mail settings to `data/mail-config`, and an earlier version cannot read them
there.

If the folder `data/auth-config` is absent or empty, the data of your setup is
still in Docker volumes. First [move the data](#move-the-data-of-an-earlier-setup).
For all other setups, use these commands:

```sh
git pull
docker compose build
docker compose run --rm init
docker compose up -d
```

Setup keeps the administrator, the passkeys and the settings. It adds the
storage for firm details, and it shows the Tailscale page for the Share device.

The stack's internal certificates are valid for 825 days. Setup replaces a
certificate that has less than 90 days left. Run setup at least once each year.

## Move the data of an earlier setup

Earlier versions kept the data in Docker volumes. This version keeps it in the
folder `data/`. If `docker volume ls` shows `<project>_auth-state`, move the data
once. `<project>` is the value of `COMPOSE_PROJECT_NAME` in `.env`, normally
`linchpin-staff`.

**Warning:** Do not answer `y` to `Is this a new installation?`. That answer
starts an empty Linchpin.

1. With the earlier version, stop Linchpin and make a backup:

   ```sh
   docker compose stop
   docker compose run --rm backup
   ```

2. Get the new version:

   ```sh
   git pull
   mkdir -p data
   docker compose build
   ```

3. In `.env`, set `RUN_UID` and `RUN_GID` to the results of `id -u` and `id -g`.
   Do not change `COMPOSE_PROJECT_NAME` or `TS_HOSTNAME`.
4. Move the data, then run setup and start Linchpin:

   ```sh
   docker compose -f compose.yaml -f compose.desktop.yaml -f compose.move.yaml run --rm move
   docker compose run --rm init
   docker compose up -d
   ```

The move copies each file and compares it with the earlier one. It includes the
Sign drafts. It refuses to run while the earlier stack runs, or if `data/`
already has data. If it stops, run it again before you start Linchpin.

The Docker volumes do not change. They still have a copy of all data and
credentials. Keep them until you have signed in and looked at your files.

**Warning:** After the move, do not start the earlier version. Both have the same
Tailscale identity, and changes in one are not in the other.

## Check the stack

```sh
docker compose ps
docker compose exec edge tailscale --socket=/run/linchpin-tailscale/tailscaled.sock serve status
docker compose exec share-edge tailscale --socket=/run/linchpin-tailscale/tailscaled.sock serve status
```

The services `net`, `edge`, `auth`, `app`, `plugins`, `app-gate`, `share-edge`,
`share` and `share-manage` must be up. The second command must show `/` and `/app/` on the staff address,
with no Funnel. The third command must show `Funnel on`, and only `/s/`,
`/v1/shares/` and `/assets/`. The stack opens no ports on this computer.

`setup.sh` selects a free network range on a new installation only. If Docker reports that a
network range overlaps:

1. Run `docker compose down`. It does not delete the folder `data/`.
2. Set `SHARE_NETWORK` in `.env` to the first three parts of a free range, for example
   `SHARE_NETWORK=10.213.7`.
3. Run `sh setup.sh`.

**Warning:** The folder `data/` has all Linchpin data and credentials. Do not
delete it, and do not copy it while Linchpin runs. Use [a backup](#back-up-and-restore).

## Back up and restore

**Warning:** A restore has only what was saved at the time of the backup. Sign requests sent after
the backup are not in its history. See [Sign mail after a restore](#sign-mail-after-a-restore).

**Warning:** Ask staff to stop and save all recordings before a backup. Audio that the browser has
not sent yet is not in the backup.

`backup` makes one encrypted file of the stack in `backups/`. It includes the Tailscale
devices, so a restored stack keeps its address and its passkeys. The stack must be stopped:

```sh
docker compose stop
docker compose run --rm backup
docker compose up -d
```

- The first backup shows the recovery key once and asks for it again. The stack keeps only the
  public half, so later backups ask nothing and `run --rm -T backup` works in a script.
- Each backup is read back and compared before it gets its name.
- `docker compose run --rm backup check` proves that the saved key opens the newest backup.
- `docker compose run --rm backup new-key` replaces the key for later backups.
- Filed signed records (signed PDFs, signing certificate pages and audit logs) are included, with the key that
  opens them, `data/app-state/draft.key`. Backups from earlier Linchpin versions do not have them.
  Make a new backup after an update. An earlier version cannot restore the new backup.
- Format 6 also includes Sign drafts, Sign requests that are not filed yet, their send history,
  and the Sign registration record. The record has the administrator email and no code. A restore
  does not send a code or move an account.
- This version makes backups of format 6. They include recordings, transcripts, their key and the
  speech model. Older formats have no recordings, and `restore` says so before you confirm. A
  version before 0.1.1 cannot read format 6.
- `backup check` says whether the file has Capture data and its key, and how many audio parts.
- An old backup still has recordings that you deleted later. A restore brings them back.
- Draft documents and their key are included (ADR 0026).
- Saved plugin keys are included, but they are encrypted. The key that opens them,
  `data/plugins-vault-key/plugin-vault.key`, is not included. After a restore on another computer,
  an administrator saves each plugin key again.
- Assistant configuration and state in `data/apps/assistant/` are included in the encrypted backup
  with their local keys and checkpoints. Stop Assistant as part of stopping the stack. After a
  restore, reinstall the compatible signed Assistant package, configure the provider relay if
  required, and verify staff access. A backup can restore a previously saved connection. Revoke
  the key at the provider if it must stay disconnected after recovery.
- **Warning:** Other apps in `data/apps/` are excluded, including Finance books, Time entries and Register records.
  Before moving servers, save and check each app's snapshots separately and keep them off the server.
  After a restore, run setup, install the release, and [reinstall the apps](RELEASE.md#apps).
  Reinstallation restores the programs only. Recover the app records and verify account access
  and links between records before letting staff resume work.
- The file is an `age` file that holds a tar archive. The `age` tool can also open it.

`docker compose run --rm restore` restores the newest file in `backups/` into an installation
without data. It never replaces data. Use the same Linchpin version and the same `TS_HOSTNAME`.
For a synthetic restore drill on a second Linux host, follow the
[second-host backup drill](../../docs/operations/free-backup-second-host-drill.md).

**Warning:** Stop the original stack first and never start it again. Both have the same Tailscale
identity. Access that was removed after the backup is active again after a restore.

If a restore stops, run it again. Until it finishes, setup and backup refuse to run. Linchpin does
not start on half-restored data. If you ran `docker compose up -d`, run `docker compose stop` first.

### Sign mail after a restore

A restore of a backup with Sign data pauses Sign mail. Mail that was sent after the backup can be
missing from the send history. While mail is paused, Sign cannot send. It can still check requests
and file completed documents. Invitations, completed copies and notices wait. Sign-in mail is not
paused. **Do not change the mail settings.**

**Warning:** If you resume without this check, a person can get the same message again.

1. Note the time that `restore` shows. If it also shows `Reconcile from earlier backup`, use the
   time on that line. The restored backup was made while Sign mail was paused, so its own time is
   too late.
2. Compare the deliveries on your mail server since that time with the send history in Sign.
3. If deliveries are missing from the history, restore a backup that has them. If you cannot
   account for the mail, leave Sign mail paused.
4. When the history is complete, run:

   ```sh
   docker compose stop
   docker compose run --rm backup resume-sign-mail
   ```

   For a signed release, stop with `./linchpin-stack stop .` instead.

5. Type `reconciled`.
6. Start Linchpin: `docker compose up -d`. For a signed release, use `./linchpin-stack start .`.

## Limitations

- Sign needs the licensing and signing services that LawyerLabs operates.
  Registration is not open yet. See [Add Sign](#add-sign).
- Sign can send to one signer, or to several signers at the same time. Signing in
  sequence needs a paid Sign plan. Sign reads it from the licensing service.
- Share uses the Free plan until `LINCHPIN_LICENCE_KEYS` gives it an `lp2-` key and a paid receipt is presented. See [Use a paid Share plan](#use-a-paid-share-plan).
- An image that you build from source has no Draft editor. Staff can change the
  details of a document and download the Word file. To add the editor, see
  [Draft editor](../../docs/operations/dev-images.md#draft-editor). The staff
  pilot image includes it.
- There is no published release. The first setup builds an image from source. When a signed
  release is available, [install it with `linchpin-stack`](RELEASE.md#prepare-the-guided-setup).
- One checkout runs one stack. For a second stack, use a second checkout with
  other names in `.env`.
- Docker Desktop on Windows or Mac, a completed Tailscale enrolment, a real
  public address (Funnel), the hosted Sign services, real mail delivery
  and recovery after a restart are not tested on this path. Test them on a pilot
  before you rely on it.

### Assistant provider relay

Assistant can run on its isolated bridge with the relay disabled. To permit a
provider, the operator places an `assistant-egress.json` file beside the stack's
`.env`, with either or both of these entries.

- `openrouter` is the public IPv4 address currently serving `openrouter.ai`.
- `custom` is an object with `host` and `ipv4` fields. Use one lowercase DNS
  hostname and its IPv4 address. A hostname ending in `.ts.net` may also use a
  pinned Tailscale address in `100.64.0.0/10`. The Docker host needs a working
  Tailscale route to that peer, and the peer must serve HTTPS on port 443 with a
  certificate valid for the configured hostname.

Use only addresses verified for the intended providers. Set the custom provider's
Assistant base URL to the same hostname, with the provider's HTTPS API path.
When the upstream IPv4 address changes, update the file. Apply changes with
`linchpin-stack stop STACK_FOLDER` followed by `linchpin-stack start STACK_FOLDER`.
To disable the relay, remove the file and run the same stop and start commands.
Provider access still requires Assistant's own configuration, a valid licence
and any provider credentials.

TLS passes through the relay unchanged. Assistant checks the upstream
certificate using the original hostname. The relay admits Assistant's isolated
address and forwards only the configured TLS server names to their pinned
addresses on port 443. It cannot inspect HTTP paths or headers inside TLS.
The browser opens OpenRouter for sign-in. The relay does not follow redirects.
The installer does not check provider availability. Saving a connection
does not confirm a successful model call. With permission to use the account's
credits, send a synthetic question in a new Assistant conversation to verify
the selected model. Personal connections remain off until configured.
