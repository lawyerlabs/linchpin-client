# Install the staff app with the guided setup

This runs Auth and the web app in Docker on Windows, Mac or Linux. A Tailscale
container in the stack is the staff device, so the computer itself does not need
Tailscale. One guided command does the setup and gives the
first administrator a sign-in link.

You need:

- Windows or Mac: Docker Desktop with Linux containers. Linux: Docker Engine.
- Docker Compose 2.24.4 or newer.
- Git.
- A Tailscale account that can add devices to the firm's tailnet.
- The first administrator's name and email.

A mail server is optional. You can add it later. See
[Run without email](README.md#run-without-email) for the limits.

## Install

**Warning:** setup prints a sign-in link. The link is a credential. Run setup in
your own terminal. Do not run it through an agent or a tool that keeps the
output.

1. Get the files. The commands are the same in PowerShell, macOS and Linux:

   ```sh
   git clone https://github.com/lawyerlabs/linchpin-client.git
   cd linchpin-client/deploy/compose
   cp desktop.env .env
   ```

2. Run setup and answer the questions. The first run builds Linchpin from
   source, which can take a long time:

   ```sh
   docker compose run --rm init
   ```

   Approve the Tailscale page once, then return to the terminal. Wait until
   setup says `Setup is complete`.

3. Start Linchpin:

   ```sh
   docker compose up -d
   ```

4. On a device in the firm's tailnet, open the link that setup printed. Select
   **Create passkey and sign in**.
5. Open `/passkeys` and register a second passkey on another device.
6. Open `/app/admin/onboarding`. Use the checklist to add the firm details and
   the people.

The link works once and expires after 15 minutes. To get a new link:

```sh
docker compose run --rm admin-link
```

After the first completed sign-in, no command makes a link.

## What setup does

1. It connects the Tailscale device. It shows the page where you add the device
   to your tailnet. It also tells you if HTTPS is off in the tailnet.
2. It asks for the first administrator and, optionally, the mail server. It does
   not show the mail password or store it on this computer's disk outside
   Docker.
3. It creates the certificates, the Auth store, the app credential and the
   storage for firm details in Docker volumes.
4. It prints the link. Docker keeps no log of the setup output.

If setup stops, run the same command again. It continues. If Auth initialization
was interrupted, give the same administrator name and email.

## Add email later

Run `docker compose run --rm init` again and answer `y` to the email question.
Then run `docker compose restart auth`.

## Update an earlier setup

A setup made before firm details were available needs these steps once:

```sh
git pull
docker compose build
docker compose run --rm init
docker compose up -d
```

Setup keeps the administrator, the passkeys and the settings. It adds the
storage for firm details.

## Check the stack

```sh
docker compose ps
docker compose exec edge tailscale --socket=/run/linchpin-tailscale/tailscaled.sock serve status
```

The services `edge`, `auth` and `app` must be up. The second command must show
`/` and `/app/` on the device's address, with no Funnel. The stack opens no
ports on this computer.

**Warning:** `docker compose down -v` deletes all Linchpin data. Do not use `-v`.

## Limitations

- The app has the Sign and Share pages, but this setup does not include the
  services behind them. The app says that they are not set up.
  - Share runs on the firm's own server. It needs the Share service, its browser
    module and a public address for recipients.
  - Sign needs its browser module, a licence enrolment and the signing service
    that Linchpin operates.
- This setup does not include the External Plugins service or licence delivery.
- There is no released image. The first setup builds one from source.
- One checkout runs one stack. For a second stack, use a second checkout with
  other names in `.env`.
- Docker Desktop on Windows or Mac, a completed Tailscale enrolment, real mail delivery
  and recovery after a restart are not tested on this path. Test them on a pilot
  before you rely on it.
