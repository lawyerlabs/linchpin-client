# Windows credential ACL candidate

Share previously inherited its Windows credential file's directory ACL, which did
not meet secure-share-spec section 7 step 9. The client now uses the existing
`craft-platform::owner_only` helper at the workspace's unchanged craft-libs pin.
Windows receives a private user/SYSTEM descriptor in the file-creation call; the
helper writes through that unshared handle and verifies the descriptor. No
create-then-restrict interval, application unsafe code, new Craft revision or new
transitive package is introduced.

Windows loading reads bytes and descriptor through one handle and refuses access
for other accounts. A missing file still means not enrolled. Legacy inherited
credential files are refused instead of trusted; the owner can forget the local
device credentials and enrol again with a newly issued code. The shared credential
lock and atomic replace behavior remain in place. Unix uses mode 0600 at creation
and flushes before replacement as before.

Windows regression coverage uses a deliberately Everyone-readable synthetic
folder, saves/replaces/loads a private file, and refuses an inherited credential
file. The corruption test still checks parsing, using a privately created fixture.
These Windows tests have not run here. Linux full-workspace tests (182) and
all-target Clippy with CI-default configuration passed for this candidate.

A completed read-only GLM review through the requested OpenCode model route found
no correctness or security defect. It noted the fail-closed missing-file race
between metadata and the platform reader, and the bounded OS-tool subprocess
cost; normal client mutation is serialized by the credential lock and the desktop
runs these calls on its worker. Neither observation establishes Windows runtime
proof. Keep this candidate unmerged pending Windows tests. The manual platform
workflow must cover the client, not only the portable crypto core.
