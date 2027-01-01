# Plan: staff app version 2 and the fixes after the first pilot

**Base:** `origin/dev` at `b68dfff`. **Branch:** `feat/staff-app-v2`. **Result:** one PR to `dev`.

The owner chose version 2 of the look comparison on 2026-12-27, and one PR for all of this work.
Rule 8 in `AGENTS.md` prefers one issue for each PR. The PR must say that the owner chose otherwise.

## Rules for each stage

- One stage is one commit, with its tests and one fragment in `docs/progress/`.
- Each stage passes its checks alone, so one commit can be reverted without the others.
- A stage changes only its own subject. Fixes come first, and the new look comes last. Thus the
  fixes can still ship if the look needs more time.
- Tests: change expected text only where this plan changes the text. Keep each access check.
- No new dependency, font or icon package. Icons are our own paths, as now.

## Stages

| Stage | Subject | Depends on |
|---|---|---|
| 0 | This plan | None |
| 1 | Plugin request limit | None |
| 2 | Setup order and statuses | None |
| 3 | Plan page when Sign is not set up | None |
| 4 | Identifiers and duplicate text | 2 |
| 5 | Plugins page text | None |
| 6 | First sign-in and email | None |
| 7 | Next setup step on Home | 2 |
| 8 | Setup messages | None |
| 9 | `setup.sh` and the start guide | 8 |
| 10 | Design rules in `DESIGN.md` | None |
| 11 | Colour and size tokens | 10 |
| 12 | Shared components, rail and panels | 11 |
| 13 | Lists and Settings | 4, 5, 7, 12 |
| 14 | Sign | 12 |
| 15 | Share | 12 |
| 16 | Capture | 12 |
| 17 | Full checks and evidence | All |

### Part A: fixes

**1. Plugin request limit.** Auth change; the owner reviews this commit before merge.
- `services/auth/src/store/admission.rs`, `session_delegate`: add `PLUGINS_STAFF_AUDIENCE` to the
  audiences whose oldest token ends early. The limit of 32 and the token lifetime do not change.
- The management audiences still refuse token 33. Draft staff also still refuses it. Draft is off in
  the pilot, so this stage records that and does not change it.
- Tests: extend the Share and Sign test in `services/auth/tests/it/admission.rs`. Request 33 passes
  for plugin staff, a management audience is refused, and a revoked session is refused.

**2. Setup order and statuses.** `services/app/src/router.rs`
- Give the checklist its own list: Firm details, Email, People, Sharing. Put Signing, External
  Plugins and Recording under "Optional". Change the introduction to match.
- Do not reorder `settings_items`: `settings_directory` cuts it by position. Replace those positions
  with three named groups, so that a later change cannot move an item to the wrong group.
- Plan: "configured" also needs `s.licence`. External Plugins: "Open to see status". The page must
  not wait for the plugin service.
- Remove Audit from `ADMIN_PLACES` and `settings_items`. Keep its route.
- Remove the "All settings" place. Show **Get started** once.

**3. Plan page when Sign is not set up.** `plan_page` in `services/app/src/router.rs`
- If `s.sign` is `None`, show "Sign is not set up" with no receipt form.
- Keep the red error for real failures. Test both cases.

**4. Identifiers and duplicate text.** `services/app/src/router.rs`, `plan.rs`, `shell.js`, `shell.css`
- Show the identifiers only on System, under "Technical details". Remove the configuration
  paragraph and each "(Shown)".
- Firm details: remove "Firm name (Editable)". Keep the field and the "Unavailable" message.
- Signing: "Linchpin sets the filing destination." and "Email: Ready" or "Email: Not ready".
- Plan: "Linchpin has not connected your licence yet. Contact support.", "0 of 10 used this month",
  no repeated Share row, and the receipt form in a closed "Advanced" section.
- Share: remove `share-empty-add` and its script. Keep one labelled file control that works by keyboard.

**5. Plugins page text.** `services/app/src/router/plugins.rs`
- Remove "Other integrations". It says that LegalX is not a plugin, which is wrong.
- Show the licence message once, not once for each product.
- Replace "deployment operator" with "the person who installed Linchpin", also in the two tests.

**6. First sign-in and email.** `services/auth/src/router.rs`, `router/mail_change.rs`. Auth change;
the owner reviews this commit before merge.
- After the first administrator link, open `/app/admin/onboarding`.
- Keep the rule that the passkey must be older than the session.
- The page now treats two cases as one. Separate them:
  - The person has a passkey made in this session: show **Sign in again to continue**. Use the
    present sign-out form, with `/login?next=/app/admin/email` as its redirect.
  - The person has no passkey: keep **Register a passkey**. Signing in again would not help.
- Tests: both cases, the redirect, and a refused change with a new passkey.

**7. Next setup step on Home.** `home` in `services/app/src/router.rs`
- For administrators only: "Setup: 2 of 4 done. Next: Email", with a link.
- Count Firm name set, email on, Share management set up, and more than one person in the list that
  People already reads. If a value cannot be read, do not count it and do not show an error.
- Hide the card when all four are done. A person who is not an administrator never sees it.

**8. Setup messages.** `deploy/compose/desktop-setup.py`
- "Step 1 of 4: staff device", "Step 2 of 4: public Share device", "Step 3 of 4: administrator and
  email", "Step 4 of 4: save settings".
- At step 2, say "This is a second, different link". Print "Done" after each step.
- Print "Still waiting" with the link every 30 seconds. Ctrl+C at step 2 still skips Share.
- Tests: `test_desktop_setup.py`, with a simulated clock.

**9. `setup.sh` and the start guide.** `deploy/compose/`
- Setup runs in a container, after Docker creates the networks. It cannot find a network overlap.
  Thus `setup.sh` runs on the computer.
- It checks Docker, sets `RUN_UID` and `RUN_GID`, runs `init`, then runs `docker compose up -d`. It
  does not start Linchpin if `init` fails.
- On a new installation only, it selects a free `SHARE_NETWORK`. It never changes the range of an
  installation that has data or networks. It checks the Docker networks and the computer's routes.
- It changes only those three lines of `.env`, and does not print the file.
- Add it to `make-pilot-zip.py`. The guide uses `sh setup.sh`, because an unzip can lose the file mode.
- `pilot-start-here.txt`: use the script, add the network fix, and say that `gh attestation verify`
  needs a recent `gh`. Version 2.46.0 does not have it. Update `DESKTOP.md` to match.
- Tests: an occupied range, a second run, no Docker, and a failed `init`. Then `rehearse_pilot_zip.py`.

### Part B: version 2

**10. Design rules in `DESIGN.md`.**
- Put the staff app first: colour roles, spacing, the four regions, buttons, rows, status labels and
  icons. Move the historical native material to a separate file, and keep it.
- Rules: background separates regions; a line separates only table rows; one solid button for each
  screen; an extra form stays hidden until needed; an icon never replaces a status word.
- An icon-only button is only for a common action. It has a name, a tooltip and a 44 px touch target.
- Change the Share row: one left panel, with no tabs. Change the Capture row: the transcript is an item.

**11. Colour and size tokens.** `assets/browser-tokens.css`,
`crates/linchpin-theme/assets/linchpin-theme.json` and `linchpin-sizes.json`
- A test in `linchpin-theme` requires equal browser and native values. Change both, in light and dark.
- Four other surfaces use these values: Auth, the Share recipient page, the AI console and native
  Firm Setup. Look at each one before the commit.
- Add roles for good, information and warning text. Keep Geist.
- Add a test for contrast: text 4.5:1, and control edges and focus 3:1, in light and dark.

**12. Shared components, rail and panels.** `services/app/assets/shell.css`, `shell.js`
- Buttons, icon buttons, plain rows, status labels, search box, rail, strips and panels.
- Remove the dividers. Keep the focus ring and forced-colours support.
- Do not add a build step or a framework. ADR 0018 limits the script code.

**13. Lists and Settings.** Drafts, Filed records, Sent, People and the Settings pages
- Count beside the title, icon and text status, light row lines.
- On a phone, show the date under the title. The mock-up wraps dates to three lines.

**14. Sign.** `sign-workspace.html`, `shell.css`, the Sign script and module
- Add-recipient form hidden until **Add recipient**, plain recipient rows, three field rows, one
  "Selected field" area, and arrow page controls with names.
- Keep keyboard move and resize, review, save, recovery and signing order.

**15. Share.** `services/app/src/router.rs`, `shell.js`, `shell.css`
- One left panel: files, message, link settings. No tabs.
- "Add files" adds only if the present code adds. The drop text must say what a drop does.
- Keep review before publish, Copy link, Copy password and "Send the password separately".

**16. Capture.** `capture-workspace.html`, `capture-tool.js`, `shell.css`
- Search above the list. Open a recording from its date. Icon buttons for try again, save and delete.
- The transcript replaces the list, with **Recordings** to go back. Back returns focus to the same row.
- A recording in progress continues when the person opens or closes a transcript.

**17. Full checks and evidence.**
- `cargo fmt`, `clippy`, `test` and the wasm check, as `AGENTS.md` lists them.
- `go test` for the AI console, the compose tests, and the browser scripts for the workspace, Sign,
  Share and Draft. Then `rehearse_pilot_zip.py` and `rehearse_browser.py` with a local image.
- Synthetic screenshots: each staff screen, light and dark, desktop and 390 px, with a keyboard pass.
- The PR says what ran, what did not run, and which commits need the owner's review.

## Not in this PR

- LegalX: short citations, the example citation and raw marks. That code is in other repositories.
- Five-step setup guide, adding a plugin from the catalogue, and one activation code for all products.
  Each needs its own plan.
- Document extraction.
- The AI admin pages (#278). They should use the components of stage 12.
