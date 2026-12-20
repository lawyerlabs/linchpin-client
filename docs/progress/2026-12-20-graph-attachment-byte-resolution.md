# Graph attachment byte resolution

The graph can now resolve an enumerated attachment's transfer-decoded bytes
from its exact MIME path and reject ambiguous parts or lossy decoding. This
shares strict transfer-decoding checks with text citations; synthetic
tests cover malformed encodings, nested attachment occurrences and non-attachment
paths. A malformed base64 attachment previously produced silently truncated
bytes through the existing `attachments` enumeration API.

This resolver does not validate parent source identity, filename or the parser's
attachment classification, prove enumeration is exhaustive, or perform document
conversion. Text parts return transfer-decoded bytes without claiming that a
charset-decoded representation is accurate.
The existing enumeration API remains lenient. A conversion caller must verify
source identity and use the checked bytes, and must report any unsupported or
unverified input rather than presenting it as complete.
