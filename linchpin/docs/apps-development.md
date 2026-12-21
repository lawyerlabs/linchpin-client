# Linchpin apps development base

> **Branch model note.** The branch narrative below is historical. For current
> PR targets, follow `AGENTS.md` (`## This repository: Linchpin Client`): feature
> and fix branches start from and target `origin/dev` in `lawyerlabs/linchpin-client`.
> `prepare/linchpin-client` and `linchpin-apps-dev` are not development destinations.

`linchpin-apps-dev` is the integration branch for Sign, Share, Admin, Auth and
their supporting services. WordCraft and PDFCraft source lives elsewhere.
Changes scoped to the extracted workspace target this branch. Monorepo `dev`
is a later destination for selected, tested integrations.

The Share-only `linchpinshare-dev` branch remains a checkpoint. Do not develop two
independent copies of the same product. Existing issue numbers belong to
the private LawyerLabs development repository. The combined branch is published as
`origin/linchpin-apps-dev`; individual local commits and feature branches may still
be unpublished, so verify their status before handing work to another clone.

## Current product and deployment guidance

For browser UI work, use the [Linchpin browser application workspace spec](staff-web-workspace.md)
and [approved prototype](../plans/prototypes/current/staff-web-workspace.html).
The [prototype index](../plans/prototypes/README.md) records scope and precedence.

The [ADR index](../../docs/adr/linchpin/INDEX.md) links the current staff PWA,
Auth admission, firm stack and licensing decisions. The [workspace README](../../README.md)
lists the current components. Use the [linchpin-app runbook](../../deploy/app/README.md)
for host-based qualification and the [Share operations runbook](../../docs/operations/share.md)
for standalone Share qualification.

The original extraction, PDF preview spike and Share-agent handoff are
historical. See the [extraction checkpoint](../../docs/progress/2026-12-13-apps-development-base.md)
and [native Sign review](ui-foundation/native-sign-review.md) for their context.
Native Sign now has integrated preview and placement code. Browser Sign is
tracked separately in #278. Share now includes its native sender, CLI,
public recipient viewer and linchpin-app module.

## CI scope

The Rust apps workflow selects affected Sign, Share and Admin packages and
their dependencies. The Go signing and AI workflow services have separate
path-filtered checks. Auth server and linchpin-app source do not yet have
automatic Rust package groups on this branch. Linchpin browser application coverage is tracked in
#334 (internal).

The automatic workflows use the existing private Linux `local-ci` pool. Their
product-specific Cargo targets live outside checkout cleanup to retain builds.

Windows/macOS checks are manual-only in `.github/workflows/printing.yml`, with a
choice of Sign, Share's portable core, both Sign and Share, or Admin. Use them before release candidates
and after relevant platform changes. The Share service and Go adapter retain
Linux-only checks. The manual jobs cache dependencies and target output by OS,
architecture, compiler, product and lockfile. They do not test installers,
code-signing, packaging or screen readers.

The workflow retains its already-registered path (currently labelled Printing on
default monorepo `dev`). To dispatch an approved manual platform run:

```sh
gh workflow run printing.yml --repo <private-repo> --ref <private-branch> -f product=both
```

This command starts hosted jobs; it was not run during preparation. The combined
branch's definition has no push, PR or scheduled trigger. Existing default-branch
monorepo workflows remain unchanged. Local validation is not a GitHub Actions run
or Windows/macOS/native accessibility qualification.
