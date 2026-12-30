# Draft firm template encoded currency check

Firm template validation refuses decimal and hexadecimal XML character references for a dollar sign immediately before a money field, just as it refuses a literal dollar sign. This prevents the filled value from displaying a second currency symbol.

The regression failed before the fix. `scripts/cargo-local.sh test --offline --locked -p linchpin-draft-document` passed all 58 integration tests after the fix.
