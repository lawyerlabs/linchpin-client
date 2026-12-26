# Native Sign, Share and Admin removed

- Deleted `apps/sign`, `apps/share`, `apps/admin` and `crates/linchpin-workspace`.
  [ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md) records the decision.
- `crates/auth-client` keeps only the service client. Its desktop sign-in,
  callback listener and Secret Service storage are gone.
- The AI workflow CI job no longer builds the native Admin probe. The Go tests
  for the same routes stay.
- The Geist licence texts are now in `assets/fonts/`. The pilot image copies
  them from there.
- Firm Setup, `crates/linchpin-theme` and the command-line tools stay.
- Not done here: Auth still serves the `/native/*` paths. A separate security
  change removes them.
