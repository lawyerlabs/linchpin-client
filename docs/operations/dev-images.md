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

The app and the plugin service must share a network namespace, because the plugin service listens only on a loopback address.

```yaml
services:
  app:
    image: ghcr.io/lawyerlabs/linchpin-dev/app:dev
    command: [--config, /instance/config/app.json]
  plugins:
    image: ghcr.io/lawyerlabs/linchpin-dev/plugins:dev
    network_mode: service:app
    command: [/instance/config/plugins.json]
  auth:
    image: ghcr.io/lawyerlabs/linchpin-dev/auth:dev
    command: [serve, --config, /instance/config/auth.json, --admission]
  canlii:
    image: ghcr.io/lawyerlabs/linchpin-dev/canlii:dev
```

This example shows only the images and commands. Volumes, HTTPS and configuration are in `deploy/compose/` and [the CanLII operator steps](../progress/canlii-operator-steps.md). All four images use user 10001, so the CanLII backend can read the key copy that the plugin service writes.

> **Warning:** The CanLII backend always uses the real CanLII address. A lookup needs separate approval, also with a synthetic key.
