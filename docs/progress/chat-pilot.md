# Temporary staff Chat pilot

## Try it locally

The staff catalogue provides a simulated walkthrough. Run `scripts/catalog.sh` and open `/view/light/chat` or `/view/dark/chat`. The catalogue does not call a model.

For the authenticated integration tests, use the local linchpin-libs checkout containing the chat, guard, LLM and staff UI changes (tested at 42ccf0b) and a fresh destination. Start in the client worktree with the normal Rust cache populated.

```sh
scripts/prepare-chat-pilot.py ../linchpin-libs ../chat-test
cd ../chat-test
scripts/cargo-local.sh test --offline -p linchpin-app --test it -- chat:: assistant::
```

The preparation script copies tracked working files and registers the module and tests only in the copy. The first test run updates its lockfile. Validation stops if a registration point has changed. Do not deploy that copy. When reviewed library changes reach main, update the client dependency pins together, move the pilot and tests into their normal modules, replace the temporary registration script with direct wiring and repeat qualification.

## Walkthrough

The recording fake runs on loopback. The integration fixture supplies synthetic staff identity, plan grants and a Draft document. To exercise the browser, run the built integration test binary with `CHAT_BROWSER_PORT=4691` and arguments `chat::draft_editor --nocapture`. Route the synthetic HTTPS host and test cookie from `scripts/test-draft-browser.py` to that listener with a local test proxy. Preserve the browser Origin. Use the sample document ID printed by the fixture to open the editor through POST /app/draft/open. The editor bundle is a placeholder.

1. Open /app/chat and review the included passage. Type an invented question and send. Choose Check answer. Check the cited text yourself.
2. Keep an unsent question and open the sample document. Open Assistant from the right strip or More on a phone. Check the question and send the follow-up. Close Assistant and check focus returns to the opener.
3. Return to Chat. Verify both exchanges. Clear chat and check the old form has expired. The fake returns an invalid citation for “invalid” and delays “slow” to exercise Stop.

## Boundaries

One in-memory thread per authenticated session and actor expires 15 minutes after creation. A reset discards the thread. The host requires a verified Chat grant, the configured loopback mode and the fixed synthetic agreement. Requests use a same-origin POST with server-generated thread and request identifiers. The host rejects additional fields and never accepts browser history, document text or destination overrides. An identical retry returns current state. A changed retry conflicts. A valid send reserves one writer. Four worker slots limit concurrent calls even if cancellation is waiting for the upstream socket.

The host retains at most eight complete exchanges within 32 KiB, permits 32 sends per thread, and limits a question to 2048 UTF-8 bytes and an answer to 8192 bytes. It buffers answers until the source reference and entitlement are checked. A valid reference alone cannot establish factual support. No tools, automatic edits, provider fallback, paid traffic or durable records are enabled.

Auth owns sign-out. The pilot drops state on observed access loss, reset or expiry. Immediate eviction on remote logout still needs an Auth signal. A closed or idle tab can retain previously rendered HTML. Cancellation suppresses late answers and requests upstream termination at the next chunk. Review retention, resource revocation, browser caches, logging and real editor integration before allowing any real data. This experiment does not amend the current intent or authorize production access.

## Local verification

The isolated app integration suite passed 378 tests with four existing ignored cases for Capture, the Draft browser server and live licensing. The recording fake received two ordered calls across two views. Tests also covered replay, changed requests, source tampering, forged history, conflicting sends, stop, invalid citations, reset, required sessions, origin and missing grants. The eight catalogue tests passed.

Chromium automation at widths 1620, 900 and 390 sent a question by keyboard, checked the answer, opened the Draft Assistant, sent a follow-up, closed the panel, checked focus and returned to clear Chat. The stub editor script returned HTTP 406. Only the shell and conversation were exercised. The separate catalogue walkthrough included stop and retry. Neither browser automation nor accessibility snapshots establish human screen-reader usability.

Still unqualified are real model accuracy, live licensing, revocation during a live run, telemetry inspection, multiple temporary threads, real document sources, real editor interaction and immediate remote logout eviction. Check the separate AI administration branch for overlapping AssistantState changes before integration.
