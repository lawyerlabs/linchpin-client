# Graph attachment byte resolution

The graph can now resolve an enumerated attachment's transfer-decoded bytes
from its exact MIME path and reject ambiguous parts or lossy decoding. This
uses the same strict transfer-decoding checks as text citations; synthetic
tests cover malformed encodings, nested attachment occurrences and non-attachment
paths. A malformed base64 attachment previously produced silently truncated
bytes through the existing `attachments` enumeration API.

This resolver does not validate the parent source identity or filename, prove
that the parser enumerated every attachment, or perform document conversion.
The existing enumeration API remains lenient. A conversion caller must verify
source identity and use the checked bytes, and must report any unsupported or
unverified input rather than presenting it as complete.
