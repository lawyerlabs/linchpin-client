# Progress: three-tier branch model (prepare → dev → main)

Date: 2026-12-19

## What

The repository moves work through three long-lived branches. This records the
model and the doc updates that state it, so the three published docs agree.

- `prepare/linchpin-client` — integration / development. Feature branches start
  from it and target it.
- `dev` — staging. Receives reviewed promotions from `prepare/linchpin-client`.
- `main` — production. Receives reviewed promotions from `dev`.

## Why

`dev` existed as a staging branch but was not described anywhere: `CONTRIBUTING.md`
and `SECURITY.md` named only two tiers (`prepare/linchpin-client` → `main`), and
`AGENTS.md` named only the integration branch. A reader could not tell that `dev`
is a promotion target, not a branch to open issues against.

## Changes

- `CONTRIBUTING.md`: state the three tiers and that each issue is prepared on its
  own branch off `prepare/linchpin-client`; do not open feature/fix pull requests
  against `dev` or `main`.
- `SECURITY.md`: include `dev` in the branches receiving security fixes.
- `AGENTS.md` (This repository): state that `dev` is staging and `main` is
  production, both promotion targets.

## Promotion state

PR #43 promotes `prepare/linchpin-client` into `dev` (the first promotion under
this model). It predates this change and will need a refresh to carry it into
`dev`.

Documentation only; no code or behaviour change.
