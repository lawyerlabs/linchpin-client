# Install and update from a signed release

`linchpin-stack` installs a signed firm release in a Compose stack, and updates it. It runs on Linux and inside WSL. If an update fails, it restores the data and starts the previous release.

> **Warning:** This is not yet a firm installation. No release with the plugin service and the Draft service is published. The guided setup does not use this tool yet. See [Limits](#limits).

## What you need

- Docker Engine and Docker Compose on Linux, or inside WSL on Windows. Docker must use the containerd image store. To check it, run `docker info`. The driver type must be `io.containerd.snapshotter.v1`.
- An x86-64 computer.
- A stack folder that setup prepared, with `auth`, `app`, `plugins` and `draft`. For example, the [test stack](DEV.md).
- A signed release file.

Run the tool as the owner of the stack folder.

## Prepare the stack

1. Copy `compose.release.yaml` to the stack folder.
2. In `.env`, add `:compose.release.yaml` to the end of `COMPOSE_FILE`.

3. Give each other service an image with a `sha256` digest. In the test stack, set `LINCHPIN_CANLII_IMAGE` in `.env`. To find the digest, run `docker image inspect --format '{{index .RepoDigests 0}}' <image>`.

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

```sh
linchpin-stack update <stack folder> release.json --approve <release name>
```

1. The tool checks the release, the stack and the images. If a check fails, the services do not stop.
2. It stops the services and copies their data to `.release/rollback` in the stack folder.
3. It starts the new release and checks it.
4. If the new release is not healthy, it restores the data and starts the previous release.
5. It deletes the copy.

The copy includes the Draft documents and their key, because a rollback needs both. Only the owner of the stack folder can read it. The copy also includes the encrypted plugin keys and, if the stack has Share, the shared files. It never includes the vault key or the plain-text CanLII key. The tool reads the plugin service configuration, and refuses a stack that keeps one of them in the copied data. The copy is on the same disk, so it is not a backup.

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

The tool restores the data and starts the installed release. If it fails, correct the cause and run it again. The copy stays until the release is healthy.

If only the tool was stopped, Docker Compose can still run. Then `recover` reports that another command is active. Wait until Docker Compose ends, and run `recover` again.

Do not change the project name or the data folders before you run `recover`. If they changed, `recover` stops before it changes data. Put the previous values back and run it again.

If the power loss was during the first installation, `recover` restores the data from setup and reports that no release is installed. Then run `install` again.

## Limits

- The release comes from a file. The tool does not read the release feed.
- The stack must have `auth`, `app`, `plugins` and `draft`. The [guided setup](DESKTOP.md) has no plugin service or Draft service yet.
- The tool starts each service in the stack files, for example the CanLII backend. It updates only the Linchpin services.
- It does not use the backup, init or Tailscale images of the release. It only downloads and checks them.
- Services can use only folders, `tmpfs` and one Docker volume: the CanLII key in memory, as in the test stack. A `tmpfs` cannot be in a mounted folder. The tool refuses other volumes, `secrets`, `configs` and each Compose service field that it does not know.
- No data folder can be in another one, and no other mount can be inside a data folder. No service can use a file in `.release` or mount a folder that contains `.release`, for example the stack folder. Each file and folder that a service uses must exist.
- `auth`, `app`, `plugins` and `draft` must have the same commands as in the test stack, and keep their data in their data folders. If the stack has a `share` service, it must have the start command of the guided setup and a health check. The data must not contain symbolic links.
- It does not make the encrypted firm backup before an update.
- It does not install WSL or Docker. It does not start WSL after a Windows restart.

## Rehearse

The rehearsal uses synthetic data, the public test key and a registry on `127.0.0.1:5055`. It makes its own stack and deletes it at the end. It needs Docker with `buildx`, Python 3, OpenSSL and three free ports.

```sh
cargo build --locked -p linchpin-firm-setup --bin linchpin-stack --features synthetic-release
(cd deploy/firm/release-signer && go build -o /tmp/release-signer .)
python3 deploy/compose/tests/rehearse_release.py --signer /tmp/release-signer \
  --tool "${CARGO_TARGET_DIR:-target}/debug/linchpin-stack"
```

> **Warning:** Never give a `synthetic-release` build to a firm. Its signing key is public.
