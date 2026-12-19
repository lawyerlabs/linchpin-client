# PR #200 attribution refresh

The integration branch advanced while the first conflict resolution was being
verified and published. A further sync with `44a8b2e55` incorporates #202, #204
and #205. The only new conflict was in `ATTRIBUTION.md`: the integration branch
moved historical prototype references into `archive/` and added the approved
Geist study provenance, while Sign appended its synthetic preview/placement rows.

The resolution retains the integration branch's complete attribution file and
appends Sign's synthetic preview, dependency and placement provenance sections.
It keeps the archived prototype paths and all new study/font provenance intact.
No Sign source changed. All locked package/source/version identities are
unchanged from the first resolved tree; the automatic lockfile merge adds only
the integration branch's Windows-target `craft-platform` dependency edge for
Share credentials. No new platform qualification is claimed by this sync.

Formatting, workspace all-target clippy, workspace tests, Sign library WASM,
Share workflow WASM and staged diff checks all passed again, using the same
locked/offline commands as the first resolution. The Go suite and native capture
matrix were not repeated because Sign/service source and package versions did
not change. Logs are under
`<scratch>/tmp/claude-1000/sign-pr200-refresh/`. Phase 3 remains paused and separate.
