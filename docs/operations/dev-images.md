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

Auth's private address, the app and the plugin service all use loopback addresses. They must share the network namespace of the `edge` service in `deploy/compose/compose.yaml`.

```yaml
services:
  auth:
    image: ghcr.io/lawyerlabs/linchpin-dev/auth:dev
    network_mode: service:edge
    command: [serve, --config, /instance/config/auth.json, --admission]
  app:
    image: ghcr.io/lawyerlabs/linchpin-dev/app:dev
    network_mode: service:edge
    command: [--config, /instance/config/app.json]
  plugins:
    image: ghcr.io/lawyerlabs/linchpin-dev/plugins:dev
    network_mode: service:edge
    command: [/instance/config/plugins.json]
  canlii:
    image: ghcr.io/lawyerlabs/linchpin-dev/canlii:dev
```

This example shows only the images, commands and network. It is not a complete stack: `deploy/compose/` has no configuration for the plugin service or the CanLII backend. The plugin service also needs an HTTPS address with a public certificate for the backend. See [the CanLII operator steps](../progress/canlii-operator-steps.md).

By default, all four images use user 10001. The plugin service and the CanLII backend must use the same user, because the key file is owner-only.

> **Warning:** The CanLII backend always uses the real CanLII address. A lookup needs separate approval, also with a synthetic key.
