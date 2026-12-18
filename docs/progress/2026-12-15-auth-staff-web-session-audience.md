# Auth: register staff-web's session audience

- staff-web's session gate exchanges the browser session for `linchpin:staff-web:session` (ADR 0014,
  `deploy/staff-web/README.md`). Auth never registered that audience, so `auth-server admission credential`
  refused to mint the credential ("the request was malformed") and staff-web could not start against a real Auth.
  Found while preparing the #280 Edge run.
- Auth now registers the audience with no operations. A delegated token proves only a live session; any admission
  check with it is denied `unknown_operation`.
- Test: `staff_web_session_audience_delegates_but_admits_nothing`. It fails without the registration.
- Checks: `cargo fmt --all --check`, `cargo clippy -p linchpin-auth-server --all-targets --locked -- -D warnings`,
  `cargo test -p linchpin-auth-server --locked`. Not run: the full workspace checks.
