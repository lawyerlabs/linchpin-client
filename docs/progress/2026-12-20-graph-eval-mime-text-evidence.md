# Evaluator MIME text evidence

For matched facts, the detached evaluator now resolves MIME text locators
from the contained, hash-checked email and compares the exact decoded range
with the mention. The gold evidence must occur within that mention; a genuine
but unrelated range is unsupported, while a fabricated, invalid, unsupported
or changed source is unverified. Both text bodies and supported plain-text
attachments use the same resolver.

This verifies quote location, not semantic support, source authenticity, body
fact completeness or model quality. Gold body facts remain pending and the
qualification gate remains inapplicable. HTML, other charsets and converted
pages are not covered. The matter directory must be independently supplied.

On Linux, 25 evaluator tests, 80 graph tests, evaluator formatting and Clippy
for both targets passed. All test inputs are synthetic.
