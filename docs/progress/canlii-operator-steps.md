# CanLII backend: operator steps

Issue: lawyerlabs/linchpin-ops#72. Spec sections 6 to 9.

These steps start the CanLII backend on the server that runs the plugin service. The operator starts this container. The plugin service does not start containers.

> **Warning:** Do not use a real CanLII key until lawyerlabs/linchpin-ops#102 (key encryption) is complete.
>
> **Warning:** A real key and a live CanLII call each need separate approval from the operator. Use a synthetic key until then.

Before a real key is saved, follow [Protect copies of the plugin keys](../operations/plugin-key-copies.md).

## Names in these steps

Replace each example with your own value.

| Item | Example |
|---|---|
| Plugin service user and group ID | `<uid>:<gid>` |
| Folder with the plugin service database | `/var/lib/linchpin-plugins` |
| Folder in memory for the CanLII key copy | `/run/linchpin-canlii-key` |
| Folder for the backend token | `/etc/linchpin/canlii-token` |
| Local port of the container | `18443` |
| HTTPS port on the tailnet | `8444` |
| Backend address | `https://<server>.<tailnet>.ts.net:8444/v2/action` |

## 1. Build the image

1. Go to the repository root.
2. Run `docker build -f crates/canlii-plugin/Dockerfile -t linchpin-canlii:local .`

## 2. Make the two folders

The key folder and the token folder must be separate. The key folder must not be in the database folder, and the database folder must not be in the key folder.

> **Warning:** The container user ID must be the owner of the key file. The image default user 10001 cannot read a key file of another user. The plugin then reports `setup_required`.

1. As root, make both folders for the plugin service user:

   ```sh
   install -d -m 0700 -o <uid> -g <gid> /etc/linchpin/canlii-token
   echo 'd /run/linchpin-canlii-key 0700 <uid> <gid> -' > /etc/tmpfiles.d/linchpin-canlii-key.conf
   systemd-tmpfiles --create /etc/tmpfiles.d/linchpin-canlii-key.conf
   ```

   The key copy is plain text, so its folder must be in memory. `/run` is in memory, and `systemd` makes the folder again at each start of the server. Check it: `findmnt -n -o FSTYPE -T /run/linchpin-canlii-key` must show `tmpfs`.

   > **Warning:** Memory can move to swap. Encrypt the swap or turn it off.

2. Make the token. It must have at least 32 characters:

   ```sh
   (umask 077; openssl rand -hex 32 > /etc/linchpin/canlii-token/token)
   chown <uid>:<gid> /etc/linchpin/canlii-token/token
   ```

3. Do not put a CanLII key in a file. The administrator saves the key in the app, and the plugin service writes the copy.

## 3. Start the container

> **Warning:** Publish the port only on `127.0.0.1`. The container has no TLS.
>
> **Warning:** Do not add trace logging to the backend. The CanLII request address contains the key, and the HTTP library writes the full address at trace level.

1. Start the container:

   ```sh
   docker run -d --name linchpin-canlii --pull=never --restart unless-stopped \
     --read-only --cap-drop ALL --security-opt no-new-privileges \
     --user <uid>:<gid> \
     -p 127.0.0.1:18443:8443 \
     --mount type=bind,src=/run/linchpin-canlii-key,dst=/run/plugin-keys,readonly \
     --mount type=bind,src=/etc/linchpin/canlii-token,dst=/run/plugin-token,readonly \
     -e CANLII_API_KEY_FILE=/run/plugin-keys/canlii \
     -e CANLII_BACKEND_TOKEN_FILE=/run/plugin-token/token \
     linchpin-canlii:local
   ```

2. Mount the folders, not the files. A mounted file does not show a replaced key.
3. Permit outbound HTTPS from the container to `api.canlii.org`. The backend needs no other address.

The image sets `CANLII_LISTEN=0.0.0.0:8443`. This address is inside the container.

## 4. Add HTTPS with Tailscale

The plugin service accepts only HTTPS backend addresses. It trusts only the public certificate authorities in its HTTP library. It does not use the certificate store of the server. A certificate from a private authority is refused. `auth_ca_file` applies only to Auth.

A Tailscale certificate for a `.ts.net` name comes from Let's Encrypt, which is a public authority.

> **Warning:** Never use `tailscale funnel` for this port. Funnel puts the backend on the internet.
>
> **Warning:** The server name and the tailnet name go into public certificate logs.
>
> **Warning:** `tailscale serve reset` removes all Tailscale addresses on the server, also those of Auth and the app. Do not use it here.

1. Make sure that MagicDNS and HTTPS certificates are on for the tailnet.
2. Look at the current configuration: `tailscale serve status`. Choose an HTTPS port that is not in use.
3. In the Tailscale access rules, let only this server use port 8444. A rule that permits all devices and ports also opens this port. The token still protects the backend, but do not depend on the token alone.
4. Add the backend: `tailscale serve --bg --https=8444 http://127.0.0.1:18443`
5. Look at the configuration again. The earlier addresses must still be there.

## 5. Check the backend

1. Run this command as the plugin service user. It does not put the token in the process list:

   ```sh
   printf 'Authorization: Bearer %s' "$(cat /etc/linchpin/canlii-token/token)" |
     curl -sS -o /dev/null -w '%{http_code}\n' -H @- https://<server>.<tailnet>.ts.net:8444/healthz
   ```

2. The answer must be `204`. This check does not contact CanLII.
3. Request the same address without the token. The answer must be `401`.

## 6. Configure the plugin service

1. Add these fields to the plugin service configuration. All other fields are in [external-plugins-service.md](external-plugins-service.md).

   ```json
   "backends": {
     "firm.canlii": {
       "destination": "https://<server>.<tailnet>.ts.net:8444/v2/action",
       "credential_file": "/etc/linchpin/canlii-token/token"
     }
   },
   "canlii_key_mount": "/run/linchpin-canlii-key"
   ```

2. Make sure that `receipt_keys` has the public LM1 key, and that the service can write to the folder of `receipt_file`.
3. Start the plugin service again.

The plugin service waits 25 seconds for an answer. The backend stops its CanLII requests after 20 seconds.

## 7. Configure the app

1. Add the `plugins` section with `origin`, `credential_file` and `staff_credential_file`. See [external-plugins-staff.md](external-plugins-staff.md).
2. Add the `licence` section with `origin`, `deployment_id` and `credential_file`. The deployment ID must be the same as in the plugin service. See [external-plugins-activation.md](external-plugins-activation.md).
3. Start the app again.

## 8. Activate and approve

An administrator does these steps in the app, in Settings, External Plugins.

1. Enter the activation code. The page must show that the module is active.
2. Upload `crates/canlii-plugin/src/manifest.json` without changes.
3. Open the review. Compare the destination with the address in step 6.
4. Approve the version.
5. Enable the version. The plugin service does the health check at this time.
6. Save the key. Use a synthetic key, unless a real key is approved.
7. Give access to one staff member.

Version 0.4.0 adds the Research tab in Draft. If the firm has an earlier version, do steps 2 to 5 again for the new version.

## 9. First lookup

> **Warning:** A lookup sends a request to CanLII. Do this step only after the approval of a live CanLII call and of a real key.

Save the real key first, as in step 8. With a synthetic key, CanLII gives no usable answer and the page shows "No result".

1. The staff member opens Plugins, then CanLII research. This sends nothing to CanLII.
2. The staff member enters a database ID and a case ID, and runs the case lookup.
3. The result must show the source "CanLII", the operation and the time.

## Change the CanLII key

1. The administrator saves the new key in the app.
2. The next lookup uses the new key. Do not start the container again.
3. Cancel the old key at CanLII.

## Change the backend token

The backend reads the token only when it starts. The plugin service reads it for each call.

1. The administrator disables the plugin.
2. Write a new token to the same file, as in step 2. Keep the owner and the mode.
3. Run `docker restart linchpin-canlii`.
4. Do the check in step 5.
5. The administrator enables the plugin.

## Change the address

The approval includes the destination. A new server name, tailnet name or port changes the destination. Staff calls then stop.

> **Warning:** If the plugin is still enabled, a new approval alone starts staff calls again, without a health check. Disable the plugin first.

1. The administrator disables the plugin.
2. Change the address as in steps 4 and 6. Do the check in step 5.
3. The administrator opens the review, compares the new destination and approves the version again.
4. The administrator enables the version.

## Stop and go back

1. The administrator disables the plugin. Staff calls stop immediately. The key, the approval and the access stay.
2. Run `docker stop linchpin-canlii`.
3. To use an earlier image, keep its tag before you build a new one. Remove the container and start it again with the earlier tag. Do the check in step 5, then enable the plugin.
4. To remove the plugin, uninstall it in the app. This deletes the key, the key copy and the staff access.
5. Remove only this Tailscale address: `tailscale serve --https=8444 off`

## Checked and not proven

- No one did all these steps on a server. For the automated tests, see [external-plugins-full-run.md](external-plugins-full-run.md).
- The image build, the container command, the health check and the token change were run on one computer on 2026-12-23, over local HTTP and with a synthetic token.
- No request went from the plugin service through a Tailscale address.
- No request went to CanLII.
