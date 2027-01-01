# Sign filing recovery

[lawyerlabs/linchpin-ops#294](https://github.com/lawyerlabs/linchpin-ops/issues/294)

When a filed record is missing, the firm stops retrying its filing confirmation
and shows who still has no completed copy. A confirmation requires the signed
PDF, certificate page and audit log to match the saved record and their
directory entries to be synced. The server sends the SHA-256 of the signed PDF
read from disk.

Synthetic tests interrupt filing between each pair of files. They check the
files at acknowledgment, then restart again to check that acknowledgment and
mail do not repeat. Captured messages check the attachment contents for the
sender and signers, including separate messages when they share a mailbox.

The sender copy requires the signing certificate page and audit log. When
either file is unreadable, the automatic copy is shown as failed and a
manual retry returns the read error. When all required attachments together
cannot fit the mail limit, the copy is marked incomplete and staff can share
the files from Filed records. Older owner and sender retry labels resolve to
the same sender copy.

The completion email explains that the self-signed seal helps detect later
changes to the PDF. The existing status and resend action guide staff when
the complete message cannot be sent.
