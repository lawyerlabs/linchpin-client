# Disposable local edge boundary experiment

This is an offline Docker experiment, not deployment or Tailscale/Funnel qualification. It creates a new internal bridge, two candidate edge containers with separate empty tmpfs state, a real Share process in the staff edge's network namespace and a temporary recipient-namespace probe. It publishes no ports, uses no host namespaces or Docker socket mounts, and does not onboard Tailscale. It uses only synthetic viewer bytes, empty transient Share storage, and no real data or credentials. The synthetic viewer is not functional and is not a viewer test.

Supply an already-built local scratch edge image ID, the path to a freshly built Linux Share server binary, and an already-cached Ubuntu helper image pinned by digest. The helper must contain bash, timeout and sleep and support the Share binary's ABI. No image is built or pulled. Run only on a disposable Docker host with a trusted local Docker daemon; Docker bind mounts refer to the daemon host. The host must be able to run Linux containers and create an internal bridge. Network inspection, HTTP and refused-connection checks fail closed if unavailable; cleanup failures are reported. Forced process termination or host failure can prevent cleanup; inspect resources bearing the printed Docker error's unique `firm-edge-rehearsal-` name before manual removal.

```sh
python3 deploy/firm/rehearsal/edge_boundary.py \
  --edge-image "$EDGE_IMAGE_ID" \
  --helper-image "$PINNED_UBUNTU_DIGEST_REFERENCE" \
  --share-binary "$FRESH_SHARE_SERVER_BINARY"
```

The probe checks representative recipient and denied paths through both the loopback relay and the dedicated bridge listener, verifies the sender socket refuses connections from the recipient namespace, and checks that relay health changes to failure after stopping Share. It is not an exhaustive network or security audit, does not establish external reachability, and does not validate onboarding, TLS, ACLs, production data, persistence, or the complete stack.

Offline unit and syntax checks, no Docker:

```sh
python3 -m unittest discover -s deploy/firm/rehearsal -p 'test_edge_boundary.py'
python3 -m py_compile deploy/firm/rehearsal/edge_boundary.py
```
