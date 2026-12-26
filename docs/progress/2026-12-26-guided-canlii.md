# CanLII backend in the guided setup and the signed release

Issue: lawyerlabs/linchpin-ops#196.

- The guided setup runs the CanLII backend. It has only an internal network with its proxy. The proxy `canlii-proxy` is its only way in and out, and permits only `api.canlii.org`.
- The plugin service accepts a `ca_file` for each backend. The guided setup uses it for the certificate of the proxy.
- Setup makes the token, the certificate and the backend setting. It keeps the backends that an operator added. An earlier stack gets the backend when setup runs again.
- The plain-text CanLII key is in a Docker volume in memory. It is not in a backup or a rollback copy.
- Schema 4 of the signed release has a ninth role, `canlii`. `linchpin-stack` updates it and rolls it back. It refuses a stack without the `canlii` service.
- The rehearsals use a synthetic server in place of CanLII.

Not tested: a real CanLII call from the guided setup.
