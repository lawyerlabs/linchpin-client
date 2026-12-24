# Publish the staff pilot

The workflow `.github/workflows/staff-pilot.yml` makes the pilot for Docker on Windows, Mac and Linux:

- One image for Intel/AMD and ARM: `ghcr.io/lawyerlabs/linchpin-pilot/staff`.
- One download, `linchpin-staff-<version>.zip`. It names the exact Linchpin image and the exact official Tailscale image. A firm needs no Git and builds nothing.

The two containers are one Compose stack. Tailscale stays in its own container, so the Linchpin programs cannot read its device key.

> **Warning:** This is a pilot for test data. It has no update tool. Backups are manual: see [DESKTOP.md](../../deploy/compose/DESKTOP.md#back-up-and-restore). It is not the signed firm-stack release, which reserves `ghcr.io/lawyerlabs/linchpin/<role>` and has its own signing key.

## Prepare once

An owner does these steps. The workflow publishes nothing before step 2.

1. Make the GitHub environment `staff-pilot`. Add a required reviewer, and allow only `staff-v*` tags. Do this first: without the environment, GitHub makes one that has no reviewer.
2. Set the repository variable `STAFF_PILOT_RELEASES` to `enabled`.

## Publish a version

1. Promote the change to `main`.
2. Push a tag on `main`, for example `staff-v0.1.0-pilot.1`.
3. The workflow builds both images and installs the download in real containers. Then it waits for approval.
4. Approve the `staff-pilot` deployment. The workflow publishes the image, signs the image and the download, and makes a draft release.
5. For the first version, make the package `linchpin-pilot/staff` public in its GitHub settings. New packages are private, and then firms cannot download the image.
6. Install the draft download on a computer with a real Tailscale account and a passkey. Then publish the release.

A published version never changes. To correct it, publish a new version.

## Licences

The image has these files in `/opt/linchpin/notices`:

- Linchpin's own licences, `NOTICE`, `ATTRIBUTION.md`, and `EE-LICENSE` for the code from `ee/`.
- `RUST-LIBRARIES-auth-server.txt` and `RUST-LIBRARIES-linchpin-app.txt`: each library, its version, source address and licence text.
- `RUST-STANDARD-LIBRARY.html`, and the licence of the Geist font.

Ubuntu keeps the licences of its own packages in `/usr/share/doc`.

Each build makes the two library lists again from `Cargo.lock`. The build stops if a library has a licence that is not in `deploy/compose/licences/about.toml`. Follow `standards/licences.md` before you add one there.

## Check a download

```sh
gh attestation verify linchpin-staff-<version>.zip --repo lawyerlabs/linchpin-client --signer-workflow lawyerlabs/linchpin-client/.github/workflows/staff-pilot.yml
gh attestation verify oci://ghcr.io/lawyerlabs/linchpin-pilot/staff:<version> --repo lawyerlabs/linchpin-client --signer-workflow lawyerlabs/linchpin-client/.github/workflows/staff-pilot.yml
```

The signature proves that this repository's staff pilot workflow made the file. It uses no stored key.
