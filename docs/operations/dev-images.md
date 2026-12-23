# Dev images

The workflow `.github/workflows/dev-images.yml` builds these images from `dev`. Use them only for testing with synthetic data. They are not signed and they are not release images.

| Image | Program | Arguments that you must give |
|---|---|---|
| `ghcr.io/lawyerlabs/linchpin-dev/app` | Staff app | `--config FILE` |
| `ghcr.io/lawyerlabs/linchpin-dev/auth` | Auth | `serve --config FILE --admission` |
| `ghcr.io/lawyerlabs/linchpin-dev/plugins` | Plugin service | `FILE` |
| `ghcr.io/lawyerlabs/linchpin-dev/canlii` | CanLII backend | None. It uses environment variables. |

Tags:

- `dev` is the latest successful build. It moves.
- `sha-<full commit>` stays on one commit. Use it for a test that you must repeat.

## Use in Compose

[The test stack](../../deploy/compose/DEV.md) runs all four images, with configuration, credentials and a mail catcher.

For your own Compose file: Auth's private address, the app and the plugin service all use loopback addresses, so they must share one network namespace. `deploy/compose/compose.dev.yaml` shows the images, commands and network.

By default, all four images use user 10001. The plugin service and the CanLII backend must use the same user, because the key file is owner-only.

> **Warning:** The CanLII backend always uses the real CanLII address. A lookup needs separate approval, also with a synthetic key. The test stack blocks this address.
