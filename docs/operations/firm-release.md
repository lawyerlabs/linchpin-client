# Make a firm release

A firm release is nine images, one signed file and the `linchpin-stack` program. The workflow `.github/workflows/release-images.yml` builds them and does not sign. [Install and update from a signed release](../../deploy/compose/RELEASE.md) shows how a firm uses them.

> **Warning:** Each step in this list needs the approval of the owner. A public image or a signed release cannot be taken back.

## Before the first release

After the first run of the workflow, GitHub has a package for each image: `ghcr.io/lawyerlabs/linchpin/<role>`. A new package can be private. Make each of the nine packages public, because a firm downloads them without an account.

If a package comes from another repository, first give `linchpin-client` write access in the package settings.

## Make the release

1. Make a tag `vMAJOR.MINOR.PATCH` on `main`. Each number is from 0 to 999. The number of the release comes from the tag, and a firm can only install a higher number.
2. In GitHub Actions, start **Release images** on this tag. Select the release type.
3. Approve the job in the `release` environment. It publishes the images.
4. Download the artifacts `manifest` and `linchpin-stack`. Check where they come from:

   ```sh
   gh attestation verify manifest.json --repo lawyerlabs/linchpin-client
   gh attestation verify linchpin-stack --repo lawyerlabs/linchpin-client
   ```

5. Sign `manifest.json` on your own computer. Do not change the file first. See [Signing](release-signing-keys.md#signing).

   > **Warning:** Sign the manifest of only one run for each tag. Two runs make different images with the same release number.

6. Read the signed file: `linchpin-stack show envelope.json`. Make sure that the name is the tag.
7. Install it in a new test stack with synthetic data, and update a test stack of the previous release.
8. Give the file to firms, or put it on the release feed. The feed change needs its own approval.

## What the workflow checks

- The tag is on `main`.
- Each program in the images can load.
- The registry has each image with the digest in the manifest.
- `linchpin-stack` is one static x86-64 program. It refuses a release with the public test signature.

It does not start the stack. Step 7 does that.

A pull request that changes the workflow does the same steps with a registry in the job. It publishes nothing.

## Limits

- The images are for x86-64 only.
- The `tailscale` image is a [candidate](../../deploy/firm/edge/README.md). `linchpin-stack` downloads and checks it, but the stack files select the Tailscale image that runs.
- The `app` image has no Draft editor. See [Dev images](dev-images.md#draft-editor).
