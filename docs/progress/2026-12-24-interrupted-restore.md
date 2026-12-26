# Interrupted restore of the pilot stack

A test of the merged backup and restore (#275) found this problem: when a restore was killed and a
person then ran `docker compose up -d`, Auth and the app started on half-restored data.

- A backup now holds all data folders before the configuration folders, and a restore writes them in
  that order. Auth, the app and Share do not start without their configuration.
- Before a second attempt, a restore removes the configuration first and the data after it.
- The format did not change. Earlier backups still restore, but in their own order.
- The message for a wrong recovery key now also names a damaged file. The `age` library cannot tell
  these two apart when the start of the file is damaged.
