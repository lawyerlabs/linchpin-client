# Private copies in the isolated Chat pilot

Linchpin controls retention. The reusable conversation engine and HTML fragments
receive no database path or retention policy. Use synthetic examples only.

With no configuration, Chat stays temporary. To test explicit saves in a
[prepared pilot](chat-pilot.md), use a dedicated empty SQLite file in a
private directory accessible only to the service account. Use one file per
firm. The firm operator sets an absolute path in `LINCHPIN_CHAT_DATABASE` and
a positive number of days in `LINCHPIN_CHAT_RETENTION_DAYS` before launch.
Restart after changes. No lifetime is selected for the firm.

From the prepared tree, this example uses a disposable file and a seven-day
test policy for one process.

```sh
folder=$(mktemp -d)
LINCHPIN_CHAT_DATABASE=$(mktemp "$folder/store.XXXXXX") \
LINCHPIN_CHAT_RETENTION_DAYS=7 LINCHPIN_CHAT_TEST_COPIES=1 \
scripts/cargo-local.sh test --offline -p linchpin-app --test it -- chat::private_copies
```

In the Assistant panel, **Save private copy** stores the currently retained completed
questions and answers and the sample label. Drafts, feedback, usage counts,
credentials and source passages stay out of the copy. **View private copies**
lists up to ten read-only snapshots per Auth installation and staff account.
A user at the limit can delete a copy or update an existing one. Updating
preserves the original expiry. Clearing a temporary chat leaves copies intact.
Viewing and deleting require a current session and Chat grant. Saved text
never enters another model request.

Expired rows are excluded on read and purged on access, startup and once a
minute while the pilot runs. Shortening retention shortens existing lifetimes.
To disable saving and viewing, unset the days and restart with the database
path still configured so cleanup continues. Removing the path or stopping the
pilot stops cleanup. The operator must dispose of the synthetic file and any
backups when retiring the pilot.

SQLite is local plaintext. File permissions, backup expiry, encryption at rest,
revocation and real-source permissions need production review. A page already
open can keep displaying earlier content. No real firm data is permitted.

For the optional browser walkthrough, start the synthetic Draft test server
with the database path and retention days set for that process. Give it a
fresh, empty database and pass `--private-copies` to the browser script.
The check saves, clears, reopens and deletes its own sample at each width.

## Managing copies

Search checks the title, sample label and completed exchanges in active and
archived copies for the current account. Rename, pin, archive and unarchive
leave the original expiry intact. Archived copies count toward the ten-copy
limit. Delete removes a copy from both lists and search. These actions never
send a prompt. The browser walkthrough exercises them at each width.

Back up the disposable database before upgrading. On first access the pilot
adds title, pin and archive columns in one transaction. To roll back, stop
the pilot and restore the pre-upgrade file under the same retention policy.
Older binaries cannot insert into the expanded table. Restoring an old file
loses later edits and may restore deletions, so prefer discarding test data.
