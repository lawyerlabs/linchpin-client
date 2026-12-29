# Features

One page per user-facing feature. Each page says what a customer can do, in
plain language, and links to the engineering records behind it. Use these pages
to ground work: start a task from the feature page, and update the page when the
feature's state changes.

A feature page does not replace the other records. It points at them:

| Record | Answers | Folder |
|---|---|---|
| Intent | What is wanted, and why | `docs/intent/` |
| ADR | What was decided | `docs/adr/linchpin/` |
| Spec | How it must behave | `docs/specs/` |
| Plan | How it gets built | `docs/plans/` |
| Progress | What was done, with evidence | `docs/progress/` |

[PRODUCT.md](../../PRODUCT.md) remains the source for what Linchpin is. A feature
page must not claim more than its linked evidence shows.

## Status values

- **Proposed**: intent or ADR exists; nothing is built.
- **In development**: work is under way; not usable by customers.
- **Built, not released**: merged and tested; not in a release.
- **Released**: in a named release.

## Template

Copy this into `docs/features/<feature-name>.md`.

```markdown
# <Feature name>

Status: <status value>. Last updated <YYYY-MM-DD>.

## What a customer can do

<Plain-language description, written for the customer.>

## Limits

<What it does not do yet. What the customer must check themselves.>

## Records

- Intent:
- ADR:
- Spec:
- Plan:
- Progress:
- Code:

## Next

<Steps before the next status, in order.>
```

## Index

| Feature | Status |
|---|---|
| [Document conversion](document-conversion.md) | Built, not released |
| [AI surface](ai-surface.md) | In development |
| [Secure file sharing](secure-file-sharing.md) | Built, not released |
| [Document signing](document-signing.md) | In development |
| [Firm setup](firm-setup.md) | In development |
| [Capture](capture.md) | Built, not released |
| [Draft](draft.md) | Built, not released |
| [External Plugins](external-plugins.md) | Built, not released |
