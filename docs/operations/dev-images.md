# Dev images

The workflow `.github/workflows/dev-images.yml` builds these images from `dev`. Use them only for testing with synthetic data. They are not signed and they are not release images.

| Image | Program | Arguments that you must give |
|---|---|---|
| `ghcr.io/lawyerlabs/linchpin-dev/app` | Staff app | `--config FILE` |
| `ghcr.io/lawyerlabs/linchpin-dev/auth` | Auth | `serve --config FILE --admission` |
| `ghcr.io/lawyerlabs/linchpin-dev/plugins` | Plugin service | `FILE` |
| `ghcr.io/lawyerlabs/linchpin-dev/canlii` | CanLII backend | None. It uses environment variables. |
| `ghcr.io/lawyerlabs/linchpin-dev/draft` | Draft service | `FILE` |
| `ghcr.io/lawyerlabs/linchpin-dev/share` | Share service | See `deploy/compose/compose.desktop.yaml`. |
| `ghcr.io/lawyerlabs/linchpin-dev/init` | Python, for the guided setup scripts | See `deploy/compose/compose.desktop.yaml`. |
| `ghcr.io/lawyerlabs/linchpin-dev/backup` | Backup and restore | See `deploy/compose/compose.desktop.yaml`. |

Tags:

- `dev` is the latest successful build. It moves.
- `sha-<full commit>` stays on one commit. Use it for a test that you must repeat.

## Use in Compose

[The test stack](../../deploy/compose/DEV.md) runs the app, Auth, plugin service, Draft service and CanLII images, with configuration, credentials and a mail catcher.

For your own Compose file: Auth's private address, the app, the plugin service and the Draft service all use loopback addresses, so they must share one network namespace. `deploy/compose/compose.dev.yaml` shows the images, commands and network.

The guided setup also uses `share`, `init` and `backup`. It does not use `canlii`. `linchpin-stack` does not install these images, because they are not signed.

By default, all images use user 10001. The plugin service and the CanLII backend must use the same user, because the key file is owner-only.

> **Warning:** The CanLII backend always uses the real CanLII address. A lookup needs separate approval, also with a synthetic key. The test stack blocks this address.

## Draft editor

The Draft editor is a separate program from the public `linchpinDocs` repository. The workflow does not build or include it yet, so the published `app` image has an empty `/opt/linchpin/draft-editor/` folder.

To build an app image with the editor:

1. In `linchpinDocs`, build the bundle with `linchpin/web/bundle.sh`. The result is a folder with `assets.json`.
2. In this repository, add `--build-context draft-editor=FOLDER` to the `docker build` command for the `app` target.

The app checks the size and SHA-256 of each file when it starts. If a file is missing or changed, the app starts without the editor and writes the reason in its log.
