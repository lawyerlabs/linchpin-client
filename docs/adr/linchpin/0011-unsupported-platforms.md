# ADR 0011: Do not build, test or package Linchpin for NixOS or FreeBSD

**Status:** Accepted by the owner.

**Date:** 2026-12-13

## Context

This repository started from upstream WordCraft, which targets macOS, Windows, Linux, BSD and the web. Its CI came with it. Three inherited workflows do not apply to Linchpin:

- `nix.yml` checks Nix packaging (NixOS and Nix users). This repository has no `flake.nix` and no `nix/` folder, so the check has nothing to evaluate.
- `freebsd.yml` and the FreeBSD leg of `release.yml` build and test on FreeBSD in a VM.
- `sonarcloud.yml` uploads the source code to SonarCloud, an outside analysis service.

These workflows use actions that are not on this repository's allowed-actions list. Each run ends with `startup_failure` before any job starts. On 2026-12-13 every Nix and SonarCloud run in the history had failed this way, on many unrelated PRs. People then spent time on failures that have nothing to do with Linchpin.

The upstream line in `AGENTS.md` ("macOS, Windows, Linux, BSD") also made BSD look like a Linchpin target.

## Decision

1. Linchpin does not support NixOS, Nix packaging, FreeBSD or other BSDs. Do not build, test, package or release Linchpin for them, and do not treat a failure on them as a Linchpin defect.
2. Disable `nix.yml`, `freebsd.yml` and `sonarcloud.yml` in the repository's Actions settings. Do not delete the files: upstream WordCraft updates would add them back, and disabling needs no file change.
3. Do not add the actions these workflows need to the allowed-actions list. The list is correct. It also guards the shared workflows that are tracked at `@main`.
4. Do not run the FreeBSD leg of `release.yml` for Linchpin. Before Linchpin uses `release.yml`, remove that leg in a separate CI PR (`AGENTS.md` rule 17).
5. Sending Linchpin source to SonarCloud or any other outside service needs a separate owner decision.

Linux stays a build and CI platform: the CI gate runs on the Linux `local-ci` runner pool. This ADR does not decide whether Linchpin ships Linux desktop builds.

**Note (2026-12-26):** `nix.yml`, `freebsd.yml`, `sonarcloud.yml`, `release.yml` and the `local-ci` runner
pool are not in this repository. CI uses GitHub-hosted runners.

## Consequences

- A `startup_failure` or a failure in these three workflows is not a reason to block, change or retry a Linchpin PR.
- Changes for NixOS or BSD from upstream WordCraft may come in with upstream merges. Keep them as they are, so upstream merges stay simple, but do not spend Linchpin work on them.
- To support one of these platforms later, write a new ADR. Re-enable the workflow and add its actions to the allowed list in the same change.
