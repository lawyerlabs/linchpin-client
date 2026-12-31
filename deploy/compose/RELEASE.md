# Install and update from a signed release

`linchpin-stack` installs a signed firm release in a Compose stack, and updates it. It runs on Linux and inside WSL. If an update fails, it restores the data and starts the previous release.

> **Warning:** This is not yet a firm installation. Schema 5 with optional Draft has not been qualified for production. See [Limits](#limits).

## What you need

- Docker Engine 29 or later and Docker Compose 2.24.4 or later on Linux, or inside WSL on Windows. Docker must use the containerd image store. To check it, run `docker info`. The driver type must be `io.containerd.snapshotter.v1`.
- An x86-64 computer.
- A stack folder of the [guided setup](DESKTOP.md) or of the [test stack](DEV.md).
- A signed release file.

Run the tool as the owner of the stack folder.

## Prepare the guided setup

Do this in a new stack folder, before you run setup. Setup then runs from the signed images.

1. In `.env`, remove `:compose.build.yaml` from the end of `COMPOSE_FILE`.
2. Read the release: `linchpin-stack show release.json`. Make sure that the name is correct.
3. Download and check the images:

   ```sh
   linchpin-stack prepare <stack folder> release.json --approve <release name>
   ```

4. Run setup, and answer its questions:

   ```sh
   docker compose run --rm init
   ```

   To restore a backup on a new computer, run `docker compose run --rm restore` in its place.
   The Linux release bundle already contains the empty app working directories. In a guided
   folder without them, run `install -d -m 0700 data/app-packages data/app-downloads data/app-status`
   as the stack owner before restoring. If the data of an earlier setup is in Docker volumes,
   run the `move` command of [Move the data](DESKTOP.md#move-the-data-of-an-earlier-setup) before setup.
5. [Install](#install) the release.

If the installation fails, the tool removes the `LINCHPIN_RELEASE_` lines from `.env`. To run setup again after that, first run `prepare` again.

After the installation, setup, `admin-link` and `backup` use the images of the installed release. Start and stop the stack with `linchpin-stack`.

## Prepare the test stack

1. Copy `compose.release.yaml` to the stack folder.
2. In `.env`, add `:compose.release.yaml` to the end of `COMPOSE_FILE`.

Each service that is not in the release must have an image with a `sha256` digest. This includes the [legacy local LegalX backend](DESKTOP.md#move-from-the-local-legalx-backend). A release does not update that image. Hosted LegalX needs no extra image.

> **Warning:** The release signature covers only the Linchpin services. You select the other images in the stack files.

The tool adds the `LINCHPIN_RELEASE_` lines to `.env`. Do not edit them. It writes them again before each start. No other line in `.env` can contain `LINCHPIN_RELEASE_`, each quoted value must end on its line, and only the images of the Linchpin services can change with the release. The tool refuses a stack that does not obey this rule.

## Install

1. Read the release: `linchpin-stack show release.json`. Make sure that the name is correct.
2. Install it:

   ```sh
   linchpin-stack install <stack folder> release.json --approve <release name>
   ```

The tool checks the signature, downloads each image and checks its digest. Then it copies the data from setup, starts the services and waits until they are healthy. If the start fails, it restores the data, and the services stay stopped.

## Update

> **Warning:** The services stop during an update. The time depends on the quantity of data.

The installed stack must be healthy and have its signed backup service. Before the first
update, [make and check a backup](DESKTOP.md#back-up-and-restore) to register the recipient and
confirm you have the recovery key. Keep free space in `backups/` for the new encrypted archive
and in the stack filesystem for the rollback copy. Keep the last verified backup and its key
off this machine.

```sh
linchpin-stack update <stack folder> release.json --approve <release name>
```

1. The tool checks the release, the stack and the images. If a check fails, the services do not stop.
2. It stops the services and uses the installed release's backup service to write and verify an
   encrypted archive in `backups/`. If backup fails it attempts to restart the installed release.
3. It copies the data to `.release/rollback`, starts the new release and checks it.
4. If the new release is not healthy, it restores the copy and starts the previous release.
5. It deletes the rollback copy after successful startup or recovery. The encrypted backup stays.

Auth database upgrades require the data that belongs to the older release if you recover
onto that version. Keep the pre-update archive. For recovery on a new host, restore it into
the same release that created it, then check health and staff access before another update.

Schema 4 copies the bundled Draft documents and key. Schema 5 keeps Draft in the encrypted backup and in the separate installer rollback snapshot. Only the owner of the stack folder can read it. The copy also includes the encrypted plugin keys and, if the stack has Share, the shared files. It never includes the vault key or the plain-text CanLII key. The tool reads the plugin service configuration, and refuses a stack that keeps one of them in the copied data. The copy is on the same disk, so it is not a backup.

The tool refuses an older release. After a failed update, you can try the same release again or a newer one.

## Check, stop and start

| Command | Result |
|---|---|
| `linchpin-stack check <stack folder>` | Checks that the signed images run and are healthy |
| `linchpin-stack stop <stack folder>` | Stops the services. The data stays. |
| `linchpin-stack start <stack folder>` | Starts the installed release and checks it |

## Recover

Use this after a power loss during an update, or if the tool tells you to.

> **Warning:** Do not delete `.release`. It can hold the only good copy of the data.
>
> **Warning:** Run `recover` before staff use the stack again. After an interrupted update, Docker can start the services by itself. `recover` then returns the data to the time of the update, and later work is lost.

```sh
linchpin-stack recover <stack folder>
```

The tool restores the data and starts the installed release. It also removes containers that do not run, because an interrupted update can leave two containers of one service. If it fails, correct the cause and run it again. The copy stays until the release is healthy.

If only the tool was stopped, Docker Compose can still run. Then `recover` reports that another command is active. Wait until Docker Compose ends, and run `recover` again.

Do not change the project name or the data folders before you run `recover`. If they changed, `recover` stops before it changes data. Put the previous values back and run it again.

If the power loss was during the first installation, `recover` restores the data from setup and reports that no release is installed. Then run `install` again.

## Apps

Finance and Time share the Register. Assistant uses a Chat licence and installs independently. The signed release does not include these apps. A firm with a licence downloads them separately, and the tool installs them. Each app is its own Compose project, so an installation restarts no Linchpin service.

You need a stack of the [guided setup](DESKTOP.md) with an installed and healthy release, and a licence that includes the app. If an older version of setup made the stack, run setup again first. Run the tool as the owner of the stack folder.

Install an app in the staff app or with commands. The examples use Finance. For Time, choose **Time** in the staff app or use `time` in commands and approve the exact title from `app-show`. Give each staff member access to the app and then to their companies in Time. A Finance grant gives no Time access.

### Upgrade an earlier app network

The private network named `finance` grows from `.40/29` to `.48/28` to give Time its own address. Existing stacks can still run Finance and Assistant on the old network. Before installing Time, schedule downtime and back up the stack and each app separately.

1. Keep the current stack files and settings. With the stack healthy, [update](#update) to a signed release that supports Time. Run `linchpin-stack check <stack folder>`. If the update fails or rolls back, stop here. The old Auth image cannot prepare credentials for Time. On schema 4, use the matching Auth, staff, plugin and Draft images from the same signed release. Mixing versions can make Draft unavailable.
2. Run `linchpin-stack stop <stack folder>` with the new tool while the old stack files are still in place. In that folder run `docker compose down` to release the old network. Keep the data folders and volumes.
3. Save the old stack files and settings. Install the matching `compose.desktop.yaml`, `desktop-setup.py` and `app-gate.conf`. Keep the release image settings in `.env`. Run `docker compose run --rm init` to prepare the app settings and credentials.
4. Run `linchpin-stack start <stack folder>` and `linchpin-stack check <stack folder>`. The tool refreshes the installed app gates for the new addresses. Check that staff can open the existing apps before installing Time.

If setup or startup fails, keep Time uninstalled. Stop the affected stack, retain its data and restore the saved stack files and settings together. Check the restored stack before allowing staff back in. Never point older services at the new settings or bypass the release downgrade check.

### Install an app with the button

The staff app downloads the packages. The installer, a service on the server, checks and installs them. Start the installer one time for each stack:

1. Put `linchpin-stack` in a folder that it can stay in, for example `/usr/local/bin`.
2. Make the systemd unit and read it. The command changes nothing:

   ```sh
   linchpin-stack installer-unit <stack folder>
   ```

   > **Warning:** The service can control Docker, and thus this server. Continue only if the unit has the correct owner and stack folder.

3. Install the unit and start it:

   ```sh
   linchpin-stack installer-unit <stack folder> | sudo tee /etc/systemd/system/linchpin-installer.service
   sudo systemctl daemon-reload
   sudo systemctl enable --now linchpin-installer
   ```

4. In the staff app, an administrator opens **Settings** > **Manage plugins** > **Available**, and selects **Review and install Finance**.
5. Read the version and what the app can reach. Select **Approve and install**. This also approves and enables Finance.
6. Choose who can use Finance.

The installer has no network, in or out. It reads one request file from `data/app-downloads/`, and does the same checks as `app-install`. The staff app cannot write its answer in `data/app-status/`. Two stacks on one server need two units with different names.

If the computer stops during an installation, the installer runs `recover` when it starts. Use `journalctl -u linchpin-installer` if the page says that the installer does not run.

### Install an app with commands

For Draft on schema 5, use `draft` in place of `finance` below. Read the exact approval title from `app-show`. Confirm staff grants separately. For an existing bundled stack follow the [migration guide](LINUX-BUNDLE.md) first.

1. Download the app and the packages that it needs. The download folder must not be in the stack folder:

   ```sh
   linchpin-stack app-download <stack folder> <download folder> finance
   ```

2. Read the package. Make sure that the name and the version are correct:

   ```sh
   linchpin-stack app-show <download folder> finance
   ```

3. Install it. The last line of step 2 shows the exact text for `--approve`:

   ```sh
   linchpin-stack app-install <stack folder> <download folder> --approve "linchpin.finance 1.0.0"
   ```

4. In the staff app, an administrator approves and enables Finance in **Settings** > **Manage plugins**.

The installer adds or updates the Register when needed. Time needs Register revision 2 or later. To update an app, do the same steps.

When reinstalling Time over saved records, keep the last verified backup until you have checked a new snapshot. The first snapshot can run before the installer publishes the signed manifest. The Register refuses that request, and Time retries after an hour. After installation, use the Time maintenance commands to make and check a snapshot if you need one sooner. Keep the Register running and leave the manifest checks enabled.

> **Warning:** The app stops during an update. If you update the Register, both Finance and Time stop during the update.

The tool checks the signature of the package and the digest of the image. It copies the data of the app, and starts the new version. If the new version is not healthy, the tool restores the data and starts the previous version. It refuses a package that is older than the last accepted one, a withdrawn package, and a package for another Linchpin release.

| Command | Result |
|---|---|
| `linchpin-stack app-list <stack folder>` | Shows the installed apps |
| `linchpin-stack app-remove <stack folder> finance` | Removes the containers of the app. The data stays in `data/apps/`. The Register also goes if no other app needs it. |

The commands `check`, `start`, `stop`, `update` and `recover` include the installed apps. A release update is refused if an installed app does not support the new release.

Apps have no direct internet access. Finance and Time reach Auth, the plugin service and the Register through their own gates. Assistant cannot reach these services. The app network has no address for the host computer.

Assistant has an optional [provider relay](DESKTOP.md#assistant-provider-relay). It is off by default. If the operator enables it, Assistant can send questions and excerpts over HTTPS to the configured providers on port 443. The relay restricts TLS hostnames and destination addresses. It cannot inspect the encrypted request. Review the providers and their data policies before enabling the relay. Installation does not verify model availability.

### Maintenance of an app

Give a maintenance command of an app to its own Compose project. Do not use `up` or `down` there: the tool controls the services.

```sh
cd <stack folder>/.release/apps/finance
docker compose --project-name <project name>-finance --file compose.json ps
```

## Limits

- The release comes from a file. The tool does not read the release feed.
- The stack requires `auth`, `app`, `plugins` and `canlii`. Schema 4 also requires `draft`. Schema 5 refuses a bundled Draft service.
- The tool starts each service in the stack files, for example the proxy of the CanLII backend. It updates only the Linchpin services.
- It does not use the Tailscale image of the release. It only downloads and checks it. The stack files pin the Tailscale image that runs.
- Services can use only folders, `tmpfs` and Docker volumes in memory. A `tmpfs` cannot be in a mounted folder. The tool refuses other volumes, `secrets`, `configs` and each Compose service field that it does not know.
- No data folder can be in another one, and no other mount can be inside a data folder. No service can use a file in `.release` or mount a folder that contains `.release`, for example the stack folder. Each file and folder that a service uses must exist.
- Only `init`, `backup` and `restore` can have more rights (`cap_add`), and only the rights to change the owner of files.
- `auth`, `app`, `plugins` and bundled `draft` (schema 4 only) must have the same commands as in the test stack or the guided setup, and keep their data in their data folders. If the stack has a `share` service, it must have the start command of the guided setup and a health check. The data must not contain symbolic links.
- It does not install WSL or Docker. It does not start WSL after a Windows restart.

## Rehearse

The rehearsal uses synthetic data, the public test key and a registry on `127.0.0.1:5055`. It makes its own stack and deletes it at the end. It needs Docker with `buildx`, Python 3, OpenSSL and three free ports.

```sh
cargo build --locked -p linchpin-firm-setup --bin linchpin-stack --features synthetic-release
(cd deploy/firm/release-signer && go build -o /tmp/release-signer .)
python3 deploy/compose/tests/rehearse_release.py --signer /tmp/release-signer \
  --tool "${CARGO_TARGET_DIR:-target}/debug/linchpin-stack"
```

To rehearse the guided setup, first build its images. The two Tailscale devices are synthetic.

```sh
for role in app auth share init backup plugins canlii; do
  docker build -f deploy/firm/Dockerfile --target $role -t local/linchpin-role/$role:guided .
done
python3 deploy/compose/tests/rehearse_guided_release.py --signer /tmp/release-signer \
  --tool "${CARGO_TARGET_DIR:-target}/debug/linchpin-stack"
```

> **Warning:** Never give a `synthetic-release` build to a firm. Its signing key is public.

### Rehearse optional Draft

Use an isolated Docker host and the guided images above. Set DRAFT_REHEARSAL to a directory
containing three synthetic signed download folders named rev1, rev2 and rev3. Use a working
first version, a second image that damages its test key and exits, and a healthy third image.
The test checks for a startup rollback specifically. A rejected archive does not qualify.

```sh
export DRAFT_REHEARSAL
python3 deploy/compose/tests/rehearse_optional_draft.py --signer /tmp/release-signer \
  --tool "${CARGO_TARGET_DIR:-target}/debug/linchpin-stack"
```

Expect a free core installation with no Draft key, a separate installation, a failed upgrade
that restores the original key, a working app upgrade, an independent core update, removal
and reinstallation, then encrypted restore in a clean directory. Run setup again after restore
to recreate excluded mounts. Reinstall the app from the verified package and check the original
key. An administrator must still check staff permissions and document access separately.

For the legacy case, set LEGACY_COMPOSE to the previous checkout's deploy/compose
directory and LEGACY_IMAGES to the previous local image pattern with a literal
`{role}` placeholder. The old init image must contain the bundled manifest and
signature. Use the same DRAFT_REHEARSAL directory as above.

```sh
export LEGACY_COMPOSE LEGACY_IMAGES
python3 deploy/compose/tests/rehearse_draft_migration.py --signer /tmp/release-signer \
  --tool "${CARGO_TARGET_DIR:-target}/debug/linchpin-stack"
```

The bundled host must refuse the separate package. The restored host must discover
the new manifest path and open the retained state with its original key. The two
stacks run sequentially. Never reuse a live stack's device identity in this test.
