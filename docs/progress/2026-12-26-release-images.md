# Release image workflow

Part of lawyerlabs/linchpin-ops#122.

- `release-images.yml` builds the nine release images, the static `linchpin-stack` program and the unsigned manifest.
- It publishes only when a person starts it on a version tag of `main`, with approval in the `release` environment.
- The owner signs the manifest by hand. See `docs/operations/firm-release.md`.
- No release image is published yet.
