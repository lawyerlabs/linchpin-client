# Firm stack release schema 5

Use the schema 4 envelope, channel, publication and revision rules. Set schema to 5. Sign the exact manifest bytes after the UTF-8 string `linchpin-release-v5` and one zero byte. Payloads are forbidden. In order, require one digest-pinned image each for app, auth, share, init, backup, tailscale, plugins and canlii.

The optional Draft service is delivered under app-package-v1. Its manifest never substitutes for a stack role. Schema 4 continues to require the Draft role and its original signing domain. Older clients refuse schema 5. Use a fresh stack and verified restore for the transition. An in-place image update cannot change Compose topology.
