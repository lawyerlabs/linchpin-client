# ADR 0012 hardening

Added the loopback safety rules to ADR 0012: a `state` value, a single-use code
that expires in about 120 seconds, codes returned only to loopback addresses, and
a one-request listener. Added a firm setting for passkey-only new devices and a
new-device notice. Recorded the interim development-only caller token, the #79
send allowance and links to #117, #119 and #165. Listed Sign's caller token in the
`apps/auth/` reuse inventory. Documentation only; no behaviour changes.
