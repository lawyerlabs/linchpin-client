Administrators with a Chat grant and configured AI management access can test
the local model from Settings. The app checks admission, effect and disclosure
for the same user. The guard must allow the exact fixed prompt. One test may
run per app process. The page stops waiting after 60 seconds for the model,
and a blocking worker still reading a stream keeps the slot until it exits.

Synthetic loopback tests cover access, prompt contents, concurrency, response
suppression and refusal at disclosure. Real Auth, model and licence deployment,
keyboard navigation and screen reader checks remain unqualified.
