# Security Policy

Linchpin is Alpha software. It is not yet suitable for production use with real
client data.

## Supported versions

Only the latest `main`, `dev` and `prepare/linchpin-client` branches receive security fixes. Older
commits, branches and tags are not supported. Synthetic pilot releases are test-only and
are not covered.

## Reporting a vulnerability

Report privately through GitHub private vulnerability reporting:

https://github.com/lawyerlabs/linchpin-client/security/advisories/new

Do not open a public issue for a vulnerability.

Do not include real client data, credentials, keys or other personal details in a
report. Use synthetic examples. If you must show a real value, replace it.

Please include:

- a description of the issue and its impact;
- the affected component, version or commit;
- steps to reproduce, with synthetic inputs;
- any suggested fix or mitigation.

We aim to acknowledge a report within 5 business days. This is a target, not a
guarantee.

## Scope

In scope: code in this repository, including the `ee/` directory.

Out of scope: third-party services, dependencies and infrastructure we do not
operate. Report issues in those to their own maintainers.
