# #360: retained synthetic Auth and Share snapshot experiment

On source `e552349d995cb6801bc66349a8c48a693987e81d`, built Auth, Share and
Share CLI offline with a dedicated Cargo target directory. A disposable Docker
container with networking disabled ran both real service binaries, a synthetic
mail sink, the existing Auth init role, and private Auth TLS. It created a
synthetic administrator, Share sender, device, reusable link and attachment.
The runner stopped and joined both service processes before capturing their
state and deployment configuration. No real firm data was used.

The runner retained an age-encrypted archive and a separate synthetic identity
file, authenticated the archive before extracting it into a fresh directory,
and compared the stopped source and restored directory entries, modes and file
hashes before adapting the Auth configuration paths. A fresh Auth login worked
and the pre-existing Share link retrieved the original attachment bytes. Wrong
key, a last-byte modification and one truncation failed; a sentinel in an
existing destination remained unchanged, and one authenticated traversal entry
was refused. A subsequent process authenticated the retained archive and matched
entry types, modes and file hashes to the stopped synthetic source, excluding the
archive's top-level directory entry. The existing link and client state,
and the synthetic mail sink, remained outside the archive.

The retained archive SHA-256 was
`9a985dfabfb635546a1fa707ac723766fa3b0c25e66e5a5870adfc80cfd75db7`.
The container base was
`ubuntu@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd`;
the Auth, Share and Share CLI binaries were bind-mounted, not image releases.
Their respective SHA-256 values were
`e7af70872f9eaac48750558101290fe3931289147eff91cded77a239593d6121`,
`4b95f89c44e82014e6818fddbe5ac647263bd3690151278828e00e154d555887`,
and `d0e20bec0b71907017ddb4faf02762966f0ee6ff3cf8704253fa1144d782ea95`.
The retained synthetic evidence, key and experimental scripts remain outside
Git; none is an approved release artifact.

Terra Pi reviewed the experimental harness; its review was static and did not
independently witness the run or verify the recorded hashes. The source and
restored services shared one container namespace, the original was stopped, and
the restore reused its origin. The key and archive are separate owner-only
directories on the same host, not independently protected custody. This is not
a production backup implementation, a distinct-host recovery, a complete
hostile-archive audit, a power-loss durability qualification, or a proof of all
Auth and Share state. The experimental scripts are not a reviewed operator runbook.
Real init interruption inside a write, separately protected key custody,
separate-service image-digest update/rollback, and interrupted-driver recovery
with this retained service state remain open under #360.
