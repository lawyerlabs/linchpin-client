# Draft template retention and rollback

A lifecycle-aware Draft startup atomically tags the existing state key so older binaries
refuse to open the upgraded state. Ciphertext and the encryption key stay the same.
An older binary can only use an independent pre-upgrade backup. Work saved after that
backup requires a lifecycle-aware binary.

The 200-template quota counts pending, published and withdrawn rows. Draft reclaims
deleted packages when no draft still refers to them, and includes recoverable drafts
in that check. It keeps only the tombstones required for a visible predecessor or the
hosted conversion retry window. An unreadable record prevents reclamation rather than
risking a document’s package. The audit trail stays separate from reclaimed records.
