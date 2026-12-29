# First-party firm image build targets

**Draft, unqualified; image builds and runtime have not been verified.** These
are seven first-party image targets (`app`, `auth`, `share`, `plugins`, `draft`, `init`,
`backup`), not a deployable firm stack or release
artifact. They replace neither the host-binary runbook nor the unqualified
single-image draft in Git (`feat/firm-image-draft`). The draft omitted the Sign
module and Auth's mail adapter and used mutable builder inputs.

## Inputs and build

Build only from a clean, reviewed source snapshot, with no credentials, local
configuration, databases, documents, keys, generated outputs or other private
runtime data in the build context. Docker sends the context to its builder;
`.gitignore` does not protect it. Do not use a developer's populated working
tree as the context. Include the tracked root notices.
The build downloads the locked Cargo dependencies, the Rust WASM target,
and `wasm-bindgen-cli` 0.2.129.

These build arguments have **digest references** pinned as defaults in the Dockerfile.
Override them only with approved references:

- `RUST_IMAGE`: Linux Rust builder with Rust/Cargo 1.95 or later, rustup,
  shell, grep, C toolchain and dependencies needed by the workspace.
- `RUNTIME_IMAGE`: compatible Linux runtime with system CA roots and the dynamic
  libraries required by the Rust binaries. Match the builder's architecture,
  libc and ABI; select and assess the image rather than installing mutable
  packages during the build.

References must be `name@sha256:<64 lowercase hex digits>`. The builder checks
this format and fails on a tag or empty input; the digest and the identity,
provenance and suitability of the referenced images still need independent
verification. Image resolution can happen before that check. There is no
mutable fallback. All targets use numeric UID/GID `10001:10001`; arrange
mount ownership and permissions accordingly, without baking secrets into an
image. Example syntax, with placeholders replaced locally by approved digest
references and a clean source context:

```sh
docker build -f deploy/firm/Dockerfile --target app \
  --build-arg RUST_IMAGE="$RUST_IMAGE" --build-arg RUNTIME_IMAGE="$RUNTIME_IMAGE" \
  -t local/app:review .
docker build -f deploy/firm/Dockerfile --target auth \
  --build-arg RUST_IMAGE="$RUST_IMAGE" \
  --build-arg RUNTIME_IMAGE="$RUNTIME_IMAGE" -t local/linchpin-auth:review .
# The Share target builds code from ee/; ee/LICENSE applies to it.
docker build -f deploy/firm/Dockerfile --target share \
  --build-arg RUST_IMAGE="$RUST_IMAGE" --build-arg RUNTIME_IMAGE="$RUNTIME_IMAGE" \
  -t local/linchpin-share:review .
```

Local tags above are build outputs, not immutable release references. Nothing
here publishes or signs them. Verify output digests, SBOM, notices, ABI, target
architecture and actual builds separately before any release.

## Role contracts

Each target fixes its actual binary as entrypoint but supplies **no default
arguments, configuration, health check or claim of readiness**. Missing
required arguments are rejected by the binaries. Mount configuration and
credentials at runtime, read-only where possible; mount persistent state
separately with appropriate permissions. Do not assume that the images alone
provide network isolation, initialization or recovery.

- `app`: pass `--config FILE`; configure `share.module_dir` as
  `/opt/linchpin/staff-share-module`, `sign.module_dir` as
  `/opt/linchpin/staff-sign-module` and `convert.module_dir` as
  `/opt/linchpin/staff-convert-module` when those features are enabled. The
  generated JS and WASM are built using the repository scripts. Its Sign mail
  transport is separate from Auth's mail adapter and still requires a suitable
  configured transport. For Draft, configure `draft.editor_dir` as
  `/opt/linchpin/draft-editor`. That folder is empty unless you build with
  `--build-context draft-editor=FOLDER`; see [dev images](../../docs/operations/dev-images.md#draft-editor).
- `plugins`: pass the path of the JSON configuration file. It is in release
  schema 4 only.
- `draft`: pass the path of the JSON configuration file. It is in release
  schema 4 only. The service listens on loopback only, so it must share the
  network namespace of Auth and `plugins`. Give it at least 2 GB of memory. Mount
  `state_dir` as persistent storage; it holds all documents and their key. The
  service starts its own program again for each Apply, so the container needs a
  process limit above 1.
- `auth`: pass `serve --config FILE` and any required admission options.
  Configure `email_delivery.smtp` for an SMTP relay. Mount its password as a
  runtime file when authentication is required. The image user (UID 10001) must
  own the file, with mode 0600 or 0400. Do not use a link. Auth and the app
  refuse a Docker secret with the default owner root and mode 0444. Auth also supports a
  sendmail-compatible executable supplied by the operator. Auth initialization
  and admission setup are separate from image startup.
- `share`: the server and recipient viewer are built from the
  `ee/services/share/` tree and the image includes its licence. The installer
  uses the existing `share` role in the signed release and pulls the official
  image by digest. Share runs on the firm's machine with local state. Pass `serve` and the required options, including `--viewer-dir
  /opt/linchpin/share-viewer`; the generated viewer files are included. Its
  database and blob directories require persistent writable mounts.

- `init`: Python with `auth-server` and `share-server`. The guided setup runs it
  with its scripts from the stack folder.
- `backup`: the `linchpin-backup` program of the guided setup.

Consult the current binary usage, configuration and contracts before running;
this document does not supply production configuration or validate topology.

## Work still required

Tailscale namespace and serve configuration, initial provisioning and enrolment,
backup and tested recovery are not implemented here. The private recipient
relay and TLS termination, routing and isolation also remain to be designed and
qualified; do not expose a listener on the strength of these images. Firm
release manifest, immutable output digests, supply-chain checks and end-to-end
runtime/Windows qualification remain outstanding.

For a source-only core snapshot, omit `ee/`, use
`scripts/prepare-core-cargo.py` on the reviewed snapshot, and generate its
Cargo lockfile from the reduced workspace. The full workspace retains
the integration tests that exercise the real Share server.
