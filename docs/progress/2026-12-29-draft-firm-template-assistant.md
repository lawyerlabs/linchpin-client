# Firm-side template Assistant

The Draft service implements the firm-side upload, read, correction, acceptance and
cancellation for the [firm templates spec](../specs/draft-firm-templates.md). The
browser application calls Draft, and Draft calls the configured HTTPS service.
Only a Draft publisher with an active licence can use the Assistant.

Set `template_assistant` in the Draft service JSON with `origin`, `deployment_id`
and `credential_file`. The origin is an HTTPS origin. The lowercase deployment
UUID and the private credential file come from firm enrolment. The file contains
the 32-byte enrolment credential encoded as unpadded base64url. Configure trusted
`template_keys` before enabling uploads. The connection is optional. Draft
continues to serve saved documents and published templates without it.

The firm sends a copy of the Word file without document properties, preview picture,
people, labels and custom XML data. It checks every part of that copy and the name of the
template before the upload, and requires confirmation that the file contains no real client
information. A picture, a tracked change, a Word comment, text that only some programs show,
a field that uses the removed data, or a body without a placeholder stops the upload. The other checks find patterns only — amounts, email addresses, telephone
numbers, postal codes and likely names. They can miss an ordinary name or fact, so a person
must still use a file without client details. The same patterns apply to a typed correction,
and a correction with a hit is not sent. The firm sends one
conversion ID on retries. After accept, Draft verifies and stores the signed package
before confirming receipt to the host. If confirmation cannot be verified, accepting
again with the same revision retries cleanup without creating a second template.
Conversion ownership stays tied to the uploading staff member across Draft restarts.
The host expires unfinished conversions within 24 hours. Cancellation can be retried
when another change to the same conversion is in progress.

Withdrawal and deletion of published templates, browser qualification, and the Word
round trip remain separate work.
