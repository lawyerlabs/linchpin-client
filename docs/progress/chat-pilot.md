# Temporary staff Chat pilot

## Try it locally

The staff catalogue provides a simulated walkthrough. Run `scripts/catalog.sh` and open `/view/light/chat` or `/view/dark/chat`. The catalogue does not call a model.

For the authenticated integration tests, use the local linchpin-libs checkout containing the chat, guard, LLM and unstyled HTML changes (isolated revision a137a55 from lawyerlabs/linchpin-libs#59) and a fresh destination. Start in the client worktree with the normal Rust cache populated.

```sh
scripts/prepare-chat-pilot.py ../linchpin-libs ../chat-test
cd ../chat-test
scripts/cargo-local.sh test --offline -p linchpin-app --test it -- chat:: assistant::
```

The preparation script copies tracked working files and registers the module and tests only in the copy. The first test run updates its lockfile. Validation stops if a registration point has changed. Do not deploy that copy. When reviewed library changes reach main, update the client dependency pins together, move the pilot and tests into their normal modules, replace the temporary registration script with direct wiring and repeat qualification.

## Walkthrough

The recording fake runs on loopback. The integration fixture supplies synthetic staff identity, plan grants and a Draft document. To exercise the browser, run the built integration test binary with `CHAT_BROWSER_PORT=4691` and arguments `chat::draft_editor --nocapture`. Route the synthetic HTTPS host and test cookie from `scripts/test-draft-browser.py` to that listener with a local test proxy. Preserve the browser Origin. Use the sample document ID printed by the fixture to open the editor through POST /app/draft/open. The editor bundle is a placeholder.

1. Open /app/chat, choose Open Assistant and review the included passage. Type an invented question and send. Choose Check answer. Check the cited text yourself.
2. Keep an unsent question and open the sample document. Open Assistant from the right strip or More on a phone. Check the question and send the follow-up. Close Assistant and check focus returns to the opener.
3. Return to Chat and open Assistant. Verify both exchanges. Clear chat and check the old form has expired. The fake returns an invalid citation for “invalid” and delays “slow” to exercise Stop.

## Boundaries

One in-memory thread per authenticated session and actor expires 15 minutes after creation. A reset discards the thread. The host requires a verified Chat grant, the configured loopback mode and one immutable synthetic sample per thread. Requests use a same-origin POST with server-generated thread and request identifiers. The host rejects additional fields and never accepts browser history, document text or destination overrides. An identical retry returns current state. A changed retry conflicts. A valid send reserves one writer. Four worker slots limit concurrent calls even if cancellation is waiting for the upstream socket.

The host retains at most eight complete exchanges within 32 KiB, permits 32 sends per thread, and limits a question to 2048 UTF-8 bytes and an answer to 8192 bytes. It buffers answers until the source reference and entitlement are checked. A valid reference alone cannot establish factual support. No model tools, automatic edits, provider fallback or paid traffic are enabled. Durable storage is off by default. See [private copies](chat-private-copies.md) for the optional synthetic test.

Auth owns sign-out. The pilot drops state on observed access loss, reset or expiry. Immediate eviction on remote logout still needs an Auth signal. A closed or idle tab can retain previously rendered HTML. Cancellation suppresses late answers and requests upstream termination at the next chunk. Review retention, resource revocation, browser caches, logging and real editor integration before allowing any real data. This experiment does not amend the current intent or authorize production access.

## Local verification

The initial isolated app integration suite passed 378 tests with four existing ignored cases for Capture, the Draft browser server and live licensing. The recording fake received two ordered calls across two views. Tests also covered replay, changed requests, source tampering, forged history, conflicting sends, stop, invalid citations, reset, required sessions, origin and missing grants. The eight catalogue tests passed.

Chromium automation at widths 1620, 900 and 390 sent a question by keyboard, checked the answer, opened the Draft Assistant, sent a follow-up, closed the panel, checked focus and returned to clear Chat. The stub editor script returned HTTP 406. Only the shell and conversation were exercised. The separate catalogue walkthrough included stop and retry. Neither browser automation nor accessibility snapshots establish human screen-reader usability.

Still unqualified are real model accuracy, live licensing, revocation during a live run, telemetry inspection, multiple temporary threads, real document sources, real editor interaction and immediate remote logout eviction. The administrator admission and fixed model test require separate security review before merge.


## Comparing and reviewing samples

Choose the Documents sample and Start new chat. The old scope and thread become unavailable. Send /compare and open each reference. Only a comparison citing both versions is admitted. The Research sample has two invented decisions and makes no connector request. Try /research there. The other commands are /summarize, /chronology, /review, /draft, /explain and /redact. Drafting and redaction produce proposals for review. All eight are v1 instructions over synthetic passages. The scripted test provider does not assess answer quality.

Run the test binary from the prepared tree with CHAT_BROWSER_PORT set to a free loopback port, --exact chat::draft_editor --nocapture. Supply the printed synthetic sample ID as CHAT_DOCUMENT when running the browser check. For example, with the local Playwright and pypdf packages installed and the server on port 4691, run:

```sh
CHAT_DOCUMENT=sample-id python3 scripts/test-chat-skills-browser.py 4691 /tmp/chat-evidence
```

Replace sample-id with the printed ID. The test opens a fresh browser context for each width, creates temporary TLS material and directs the test hostname to the local fixture. Screenshots and accessibility snapshots include synthetic content only. A placeholder editor verifies panel placement and focus, not document editing.

The modules are represented by static samples. No live document, connector, calendar, ledger, staff transcript, signing session or project is read. The complete sample is visible before sending. A new scope creates a fresh conversation. Real resources still require independent grants, version checks and renewed authorization at disclosure.

## Local model selection

The default is the configured loopback model. The isolated pilot can also
read a JSON array of approved loopback configurations from
`LINCHPIN_CHAT_LOCAL_MODELS` at startup. Each entry has the same `base_url`
and `model` fields as the existing loopback configuration. Use only short,
distinct public model names. Every entry is available to every licensed
pilot user. Never put secrets in this setting. A duplicate label, invalid
entry or non-loopback address disables the pilot panel. Restart to revoke or
replace entries. The administrator test continues to test only the default.

Switching models clears the thread, draft and source selection. Review the
new model and sample before sending. A failed request never changes route.
To exercise switching without a second running model, add an entry named
`alternate` pointing to an unused loopback port on the synthetic test host.
Pass `--model-switch` to the browser walkthrough. The test switches back to
the recording fake before any subsequent send.

## Session and transport checks

The shared session receives trusted instructions separately from ordered
evidence. The user message contains the question and numbered excerpts.
Source identifiers and revision locators stay with the host. The pilot's
synthetic template counts UTF-8 bytes and delimiters and reserves 8192 units
for output. This does not qualify a real tokenizer or a model context limit.

The adapter requests optional usage and requires an explicit stop before
the stream terminator. Verify both behaviours before adopting a runtime.
The pilot tests malformed and incomplete responses and concurrent retries.
The catalogue-enabled library tests also exercise one synthetic read-only
MCP operation with a recording host. Live tools are disabled.
