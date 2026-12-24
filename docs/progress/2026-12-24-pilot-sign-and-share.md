# Sign and Share in the pilot stack

The guided Compose stack now has the parts of Share and Sign that the firm's own
server runs. It follows ADR 0015, decisions 1, 3 and 4.

## Added

- The image has the Share server, the recipient page and the browser modules for
  Share and Sign, each with its licence list.
- A second Tailscale device, `share-edge`, gives recipients a public address
  through Funnel. It forwards only `/s/`, `/v1/shares/` and `/assets/`. An
  internal network connects it to Share's recipient listener only.
- `share-manage` is a loopback HTTPS proxy for the app's plan and sender requests.
  Its certificate comes from the stack's local CA.
- Setup connects both devices, makes the credentials and the Share store, and can
  add Share later. A repeated run changes nothing.
- The stack's services listen on `127.0.0.2`, so `serve.json` alone decides what the
  staff device serves. Setup moves an earlier stack and replaces its certificate.
- When `.env` has the two hosted addresses, setup enrols the deployment and turns
  Sign on. Without them, Sign stays off and the app says so. If the addresses
  change later, setup stops before it sends the enrolment secret.

## Corrected

- The app's Share sender client trusted only a built-in list of public
  certificates. It now uses the system's trusted certificates, as the other
  clients do, so a private management address works.
- Share wrote absent module fields as `null`, which the app refuses. The Free plan
  was never shown. Absent fields are now left out.

## Open

- Sign needs the hosted licensing and signing services, and an entry for each firm
  in the signing service.
- Not tested: a real Funnel address, Docker Desktop on Windows or Mac, and the
  real hosted services.
