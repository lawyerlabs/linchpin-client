# Sign recovery in desktop backup format 6

The guided backup includes encrypted Sign drafts, outstanding requests and their saved send
history, filed records, and `draft.key`. It takes the Sign store lock and omits interrupted
temporary draft writes. It refuses a format 6 archive with Sign data and a missing or
malformed key before publishing a backup or extracting a restore. The key check covers
file type, size and permissions. An archive check does not decrypt the individual records.

The Go backup tests restore a clean instance, retain Capture, read formats 1 through 5,
and reject invalid Sign archives without changing the target. The format 5 recovery
case retains filed Sign records and warns about missing drafts and requests.

Recovery reflects what had reached disk at the time of the backup. It cannot recover
later mail ledger updates or hosted artifacts that were erased after that time.

Format 6 also preserves the setup marker that requires registration and the private
registration record. The record contains the administrator email and whether Sign
worked before. It contains no code or expiry. The restored installation keeps its
deployment ID and licence credential. Ops still decides whether an outstanding code
has expired, a registration has activated, or the account moved. Restore does not
resend a code, confirm a registration or move an account.

Older archives omitted both registration files. They still restore, but cannot
reconstruct whether an installation without the marker required registration or was
connected by hand. The restore warns about this omission.
