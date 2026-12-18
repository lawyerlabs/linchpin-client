# #280 Windows/Edge rerun 1: results

**Status:** partial. #280 stays open. A, C, E and F pass in the tab; D fails in the installed app (drag and drop, #387); several rows are not covered (below).

## Environment

- Windows 10.0.26200.8117 (`dell9380`), Microsoft Edge 159.0.4402.55, throwaway profile (`--user-data-dir`). The profile enabled the operator's synced extensions (Kommodo and others); no effect on results was seen.
- Stack: `scripts/linchpin-web-manual-stack.py` on Linux, final build `bd392f507`, `--sign-scenario accepted`. Origin `https://auth.localhost:18443`, reached from Windows through an SSH reverse forward. A private one-day test CA was trusted in `Cert:\CurrentUser\Root` for the run and removed afterwards.
- Tab rows were driven by the agent over the Edge DevTools protocol (CDP). The Edge window was 771 px wide, so the narrow layout (collapsed Tools) was in use. Installed-PWA rows were done by the operator by hand; the CDP link could not see the app window, so those results are the operator's report.
- Synthetic users only: `admin@example.invalid`, `member@example.invalid`, recipient `signer@example.test`, a synthetic one-page PDF and a 27-byte text file.

## Results: Edge tab (agent, CDP)

| Row | Result | Observed |
| --- | --- | --- |
| A Shell and navigation | pass | Code sign-in. The rail opens Home, Sign, Share, Settings and Profile with the right `h1` and `aria-current="page"`; Back works; `/app/admin` opens directly. A signed-out request for `/app/sign` shows "Staff sign-in". The service worker at scope `/app/` is activated and controls the page. |
| B Admin | partial | Plan and usage shown (Sign and Share Free, 0 of 5, reset 2027-01-01) with the licence controls. Receipt activation and member refusal not run. |
| C Sign | pass (accepted only) | PDF chosen from the Windows disk; `h1` becomes the file name; title, recipient and field added; Save draft, Review and Send. Send returned 200 `send_accepted`. The page says the firm's mail service accepted the messages and that delivery is not confirmed. Stub recorded one firm POST. Recovery scenario not run. |
| D Share | pass (picker only) | File chosen from the Windows disk, reviewed, published; Copy link says "Link copied." Lost-response retry not run. |
| E Same-tab work | pass | Share file and note kept across Share → Sign → Share without a reload (same document). Reload with unsent work raised Edge's leave-page prompt; after cancelling, the note was still there. |
| F Session end | pass | Admin disabled the signed-in member; the member's next workspace switch went to "Staff sign-in"; re-enable worked. Admin sign-out returned 200, removed the session cookie, and `/app/sign` then showed sign-in. A first scripted sign-out attempt did not end the session; it was not reproduced and is treated as script timing. |
| G Network failure | partial | With the switch on, Sign showed "Destination unavailable." (destination 504) and no false success; recovered when off. Share published while the switch was on, because the browser's Share path goes through the staff listener, which the switch does not cover. Share under failure needs the forward cut; not run. |
| H Keyboard and zoom | partial | "Skip to content" is the first stop and moves focus to `main`; tab order runs through the rail and panels with a visible focus indicator at every stop. Emulated 125% and 200% zoom: no horizontal scroll. Real Ctrl+zoom not run. Narrator is #356. |
| I Update | blocked | Needs a second build or a `sw.js` proxy. |

## Results: installed PWA (operator)

| Row | Result | Observed |
| --- | --- | --- |
| A | pass | Sign, Share and Home open from the rail. |
| E | pass | Share note kept across Share → Sign → Share. Close and reopen accepted by the operator. |
| D | **fail** | Dragging a file onto Share does nothing: there is no drop target. Share code has no drop handling; the picker is the only way in. Tracked in #387. |
| F | pass | Sign-out works; reopening requires sign-in. |

## Not covered

Sign and Share lost-response recovery; Share under network failure; member refused on Admin; receipt activation; real browser zoom; service-worker update (row I); Narrator (#356).

## Cleanup

Stack stopped with SIGTERM (temp directory and public CA removed, as the script reports); SSH forward stopped; `C:\Users\Public\lp280-*` deleted and verified. The operator removes the test CA, uninstalls the app, closes Edge and deletes the temporary profile, and removes the temporary `lp280` local account.
