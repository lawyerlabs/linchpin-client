# Rename staff-web to linchpin-web

The browser service, its crate, binary, sign and share modules, deploy files, scripts, environment variables, credential file names and CI path filter now use `linchpin-web`. The Auth session audience is `linchpin:web:session`, and release schema 2 names the `linchpin-web` role and image path; its synthetic test vector was regenerated with its generator. Release schema 1 is frozen: its signed vector, roles and tests still say `staff-web`. Progress notes, ADR text and the approved prototype files keep their original names. No deployment existed, so there is no compatibility alias.

Checks: workspace fmt, clippy and tests; firm-setup tests with `compose-rehearsal`; WASM checks for share-workflow, Sign and both web modules; Go vet and tests for licensing, signing and the rehearsal fixtures; Python rehearsal tests; fresh Auth, web and module builds; the synthetic Sign suite, the real-binary Sign suite and the workspace shell suite in headless Chrome.
