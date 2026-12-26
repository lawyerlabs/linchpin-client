# Run the test stack with the dev images

This stack runs Auth, the app, the plugin service, the CanLII backend and the Draft service from the [dev images](../../docs/operations/dev-images.md). It also runs a local mail catcher. Use it on a Linux computer, only for testing with synthetic data. It is not a release and not a firm installation.

> **Warning:** Do not use real client data, a real CanLII key or a real mail server in this stack.

Not included: Share, Sign, licence delivery and capture. The setup installs a synthetic External Plugins receipt that is valid until 2031-01-01. Thus the page says that licence delivery is not configured. This is correct.

## 1. Make the stack

You need Docker Compose, Python 3 and OpenSSL. Choose a new folder outside Git on a fast disk, a unique project name and three free ports.

`--staff-host` is the HTTPS address that the browser uses. Add the port if it is not 443. It cannot be changed later: make a new stack instead.

```sh
python3 deploy/compose/dev-setup.py ~/stacks/linchpin-dev \
  --project linchpin-dev \
  --staff-host <server>.<tailnet>.ts.net:8460 \
  --auth-port 18460 --app-port 18461 --mail-port 18462
cd ~/stacks/linchpin-dev
docker compose up -d --wait
```

The setup never changes an existing folder. If it stops with an error, delete the new folder and start again.

All ports are on `127.0.0.1`. To test one commit, add `--tag sha-<full commit>`.

## 2. Add the staff address

> **Warning:** Browsers share cookies between all ports of one hostname. If another Linchpin runs on the same hostname, a sign-in here signs you out there. This stack also receives the session cookie of the other one. Use a separate browser profile.
>
> **Warning:** All devices that your tailnet rules permit can open this address. Never use `tailscale funnel` for it.

1. Look at the current addresses: `tailscale serve status`. Choose an HTTPS port that is not in use.
2. Add the two paths:

   ```sh
   sudo tailscale serve --bg --https=8460 --set-path / http://127.0.0.1:18460
   sudo tailscale serve --bg --https=8460 --set-path /app/ http://127.0.0.1:18461/app/
   ```

3. Open `https://<server>.<tailnet>.ts.net:8460/login`. Sign in as `admin@example.invalid`.
4. Read the code in the mail catcher: `http://127.0.0.1:18462`. All mail stays there.

To remove the address: `sudo tailscale serve --https=8460 off`.

## 3. Add the certificate for the CanLII backend

The plugin service accepts only an HTTPS backend with a public certificate. The setup makes a placeholder certificate. With it, the stack starts, but the CanLII plugin cannot be enabled.

A container cannot open a Tailscale address of its own computer. Thus this stack does not use `tailscale serve` for the backend. The `edge` service has the HTTPS address `127.0.0.1:8444`, inside the containers only.

> **Warning:** The key file is the TLS key of this server's tailnet name. Keep it owner-only. Delete it with the stack.

1. In the stack folder, get the certificate. The owner of the folder must own the files:

   ```sh
   sudo tailscale cert --cert-file canlii-tls/cert.pem --key-file canlii-tls/key.pem <server>.<tailnet>.ts.net
   sudo chown "$(id -u):$(id -g)" canlii-tls/cert.pem canlii-tls/key.pem
   ```

2. Load it: `docker compose exec edge nginx -c /etc/linchpin-edge.conf -s reload`

The certificate is valid for 90 days. Do both steps again before it expires.

## 4. Test the CanLII plugin

1. In Settings, External Plugins, upload `crates/canlii-plugin/src/manifest.json`.
2. Review, approve and enable the version. Save a synthetic key. Give access to one staff member.

**Live CanLII calls are blocked.** In `compose.dev.yaml`, `api.canlii.org` points to `127.0.0.1`. A lookup thus shows "No result". Do not remove this line without approval for live calls and for a real key.

## 5. Turn on Draft

At first, Draft is off. The menu does not show it, and the plugin service writes `draft unavailable` in its log. This is correct. Draft needs a signed package and a Draft licence receipt.

> **Warning:** Only the operator can sign a Draft package. The private key is not in this repository. Do not make a replacement key in the images.

1. Put `manifest.json` and `manifest.sig` of the signed package in `draft-package/`.
2. Put the Draft licence receipt in `plugins-state/draft-receipt/module.lm1`. It must name the deployment ID in `plugins-config/plugins.json`.
3. Restart the stack: `docker compose restart`.
4. In Settings, External Plugins, approve and enable Draft. Give access to one staff member.

The dev app image has no editor files yet. Without them, the page says that the editor could not start. Staff can still change the details and download the Word file. [Dev images](../../docs/operations/dev-images.md#draft-editor) tells you how to build an app image with the editor.

`draft-state/` holds all documents, versions, proceedings and their key. If you lose `draft-state/key`, nobody can read the documents.

## Update, stop and delete

- Update: `docker compose pull && docker compose up -d --wait`. The `dev` tag moves with each successful build.
- A stack from before the key encryption: make a new stack. The old `compose.dev.yaml` still keeps the plain-text CanLII key copy on the disk.
- A stack from before Draft: make a new stack. The old one has no Draft configuration or credentials.
- Stop: `docker compose down`. The data stays in the folder.
- Delete: remove the Tailscale address, stop the stack, then delete the folder.
