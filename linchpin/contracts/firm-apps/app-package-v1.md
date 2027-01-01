# App package v1

This is the contract for a signed package of a Linchpin app. A firm downloads an app separately from the Linchpin
release. The licensing service publishes a package. The staff server checks it before the download, and
`linchpin-stack` checks it again before it installs it.

**A signature is not an approval.** The administrator of a firm approves the exact app manifest in the package.

The format does not depend on the firm release or the plugin catalogue. It has its own key and signature domain.

## Envelope

One JSON object with exactly these members, maximum 64 KiB:

| Member | Value |
|---|---|
| `key_id` | The ID of the trusted key |
| `package` | The package, as a JSON object |
| `signature` | Standard base64 of a 64-byte Ed25519 signature |

The signature input is `linchpin-app-package-v1\0`, then the exact bytes of the `package` value. Do not normalize them.

## Package

One JSON object with exactly these members. None can be absent.

| Member | Value |
|---|---|
| `schema` | `1` |
| `id` | `linchpin.draft`, `linchpin.finance`, `linchpin.time`, `linchpin.register` or `linchpin.assistant`. The list is closed |
| `version` | Three numbers, for example `1.0.0` |
| `revision` | An integer from 1 to 2^53-1. Each new package of the same ID has a higher one |
| `state` | `active` or `withdrawn` |
| `host_contract` | The host contract that the app needs. See below |
| `module` | The licence module: `draft` for Draft, `finance` for Finance, `time` for Time, `chat` for Assistant and `null` for the Register |
| `app` | `null`, or the app manifest that the administrator approves: `manifest` is its exact text, and `signature` is the base64url signature of the app plugin key |
| `requires` | Other packages, each with `id` and its lowest `revision` |
| `connections` | The services that the app calls: `auth`, `plugins`, `register` |
| `service` | The program. See below |

`service` has exactly these members:

| Member | Value |
|---|---|
| `image` | The `sha256:` image ID reported by Docker for the linux/amd64 image |
| `archive` | `sha256` and `bytes` of the file that `docker save` made of the image, maximum 2 GiB |
| `command` | 1 to 16 parts. The first one is the full path of the program |
| `folders` | Names of folders that the installer makes in `/instance/state` |
| `memory_mb` | The memory limit, from 64 to 4096 |

- The lists `requires`, `connections` and `folders` are in order and have no repeats.
- A package must name each connection that its ID has, because the gates pass all of them. Finance and Time require the Register. Time requires revision 2 or later. Draft, Assistant and the Register have no package dependencies.
- A package cannot name a host path, a port, a network, a user, a right or a secret. The installer sets these.

## Host contract 1

The host contract is what Linchpin gives to an app. A change that an installed app cannot work with needs a new number.
`linchpin-stack` refuses a package with another number. It also refuses to update Linchpin to a version with another
number while an app needs the old one.

- The container has no root user, no capabilities, read-only files, a memory disk at `/tmp`, and `TZ`.
- `/instance/config` is read-only. It has the settings of the app, such as `finance.json`, `time.json`, `register.json` and `assistant.json`.
- Register revision 1 receives a Finance-only configuration. Register revision 2 or later reads `/instance/config/installed-dir` to locate the read-only mount `/instance/app-packages`. The installer publishes each app’s manifest there after startup and removes the manifest before stopping the app. The signature stays until the containers are down so an interrupted removal blocks matter closure.
- `/instance/state` is the only folder that the app can change. It stays after a removal.
- The app has one network, with no route to the internet or to the computer itself. Only the services in `connections`, and the staff app, are
  on it. Relays bring each one to a loopback address, so each program continues to use only loopback addresses.

| Address in the container | Service |
|---|---|
| `127.0.0.2:8443` | Auth, with the certificate authority in `/instance/config/ca.pem` |
| `127.0.0.2:8784` | The plugin service: access, licence and the list of staff |
| `127.0.0.2:8785` | Draft |
| `127.0.0.2:8786` | Finance |
| `127.0.0.2:8787` | The Register |
| `127.0.0.2:8788` | Assistant, reached from the staff namespace |
| `127.0.0.2:8790` | Time |

Draft requires the schema 5 relay. It connects only to Auth and Plugins, in that order. The command is `/opt/linchpin/bin/linchpin-draft-service /instance/config/draft.json` with no extra folders. Mount the existing `data/draft-config` read-only and `data/draft-state` writable. Reject a second service alongside bundled Draft.

The Assistant entry point is `/opt/linchpin/bin/linchpin-assistant-service /instance/config/assistant.json`. The
installer provides a dedicated credential to the staff gateway and the Assistant service. The package starts
without a provider selected and publishes only the staff-facing relay. Provider access is configured separately
and does not grant the app a general internet route.

The image must have `/bin/bash`, because the health check opens the port of the service with it.

## Reader rules

1. Check the size. Then find the key by `key_id`.
2. Verify the signature before you use a value of the package.
3. Refuse an unknown, absent or repeated member, and each value outside this contract.
4. Before an installation, refuse a withdrawn package, another host contract, and a revision below the highest one that
   this computer accepted.

## Request to the installer

The staff app and `linchpin-stack serve` of one computer speak through two folders. Each one writes only its own folder.

- `app-downloads/request.json` has `id` (64 new random hexadecimal characters for each request), `app` (`draft`, `assistant`, `finance` or `time`),
  `package` (the SHA-256 of the signed file that the administrator approved) and `needs` (the same for each package that
  the app needs). Another member is refused. The packages are beside it.
- `app-status/status.json` has `seen` (seconds since 1970), `request` (the last `id`), `state` (`waiting`, `installing`,
  `installed` or `failed`), `reason` and `installed` (`app`, `version` and `revision` of each app).

The installer trusts nothing in the first folder except a correct signature. It ignores a file that
is older than 5 minutes, and the `id` that it did last.

## Fixture

`fixtures/app-package-v1-vectors.json` has good and bad envelopes. The public test seed (32 copies of byte 42) signs
them. No real signer uses it. `go run fixtures/app-package-v1-fixture/main.go` makes the file.
