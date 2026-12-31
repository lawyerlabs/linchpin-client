# Free Convert acceptance

Issue: lawyerlabs/linchpin-ops#271.

The existing staff Convert route already converted typed PDFs and DOCX without
a paid entitlement or usage counter. It refused scans and unsupported files
with distinct errors and retained the configured upload, page, text, process,
time and concurrency bounds. The UI and browser specification state the typed
file scope and operational limits.

Added a synthetic regression that repeats successful PDF and DOCX conversions
through the real child process, and clarified in the feature page that free
Convert has no paid entitlement or per-file quota while operational limits
still apply.

Focused evidence: `convert::` passed all 14 tests, including the repeated
conversion check. `cargo fmt --all --check` and `git diff --check` passed.
This is local Linux synthetic evidence, not a release or deployment claim.
