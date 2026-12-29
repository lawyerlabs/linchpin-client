# Revoke a plugin approval

Date: 2026-12-29. Issue: lawyerlabs/linchpin-ops#59. Branch:
`feat/revoke-plugin-approval`, from `origin/dev` at cbc0548.

## What changed

- `DELETE /management/v1/packages/{package}/{digest}/approval` revokes the
  approval of one exact version. The approval bytes are replaced with an
  empty value; the row is kept so `installs` foreign keys stay valid. An
  empty approval fails both approval checks, so an older service version
  also refuses it. No schema change.
- If the version is in use, it is disabled in the same transaction and the
  epoch increases, so new calls stop and pending results are discarded.
  Keys and staff access are kept.
- One audit event (`approval_revoked`) records the time, administrator,
  package, digest and decision. A second revoke is a no-op with no second
  audit event. Revoke of an unknown version is 404; a non-administrator is
  refused. Revoke works after the licence expires (`manage(bearer, false)`).
- `inventory` and `package_detail` ignore an empty approval, so a revoked
  version shows as not approved.
- The app shows **Revoke approval** on the package page and the review page,
  with a confirmation page following the uninstall pattern. Draft is
  included; its revoke takes the same lock as approve and enable.

## Tests

- Service: revoke disables an in-use version and blocks enable until
  re-approval; unknown version and non-administrator refused; second
  revoke adds no audit event; rollback to a revoked version is refused
  while the current version stays in service; revoke works after expiry
  and survives a restart; revoke during a staff call discards the result.
- App: confirmation is required and single-use; a cross-origin confirm
  request is refused; the button appears only for an approved version.

All tests use synthetic data. lawyerlabs/linchpin-ops#59 stays open while
the runner (#74) and signed releases (#122) are open.
