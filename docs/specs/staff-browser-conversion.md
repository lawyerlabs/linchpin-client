# Tech spec: single-file conversion in the staff browser

Status: **Proposed. Convert for typed PDF and Word files is built, with its screens, and is off by default. There is no OCR and no qualified deployment.** See [First part](#first-part-typed-files-ocr-off). [ADR 0020](../adr/linchpin/0020-local-document-conversion.md) describes the conversion engine; the [Linux acceptance record](../../investigations/doc-convert-acceptance-v1/EVIDENCE.md) covers synthetic CLI and OCR checks, not a deployed browser flow. The [staff browser access ADR](../adr/linchpin/0014-staff-browser-access.md) defines the private staff-origin boundary. This spec records the proposed first browser slice without changing those decisions.

## First part: typed files, OCR off

This part is `services/app/src/convert.rs`, `services/app/src/router/convert.rs` and the browser module `services/app/convert-module`. Where it differs from the text below, this section applies to it.

**Request.** `POST /app/convert/api/files` has one file as its body. The answer to the same request is the text, as JSON. The host gives a result no address, so a result cannot be asked for again, by any session. The browser makes the copy and the download from that answer. This replaces steps 4 and 5 below for the download. The file name does not leave the browser.

**Access.** Any signed-in staff member, as for Recordings. The route needs the staff host name, the exact origin and a session. It checks the session again before it sends the text.

**Isolation.** Each file gets one child process of the same binary. The child has no environment. It sets its limits before it reads the file, and then cannot open a file or a socket. A supported host is Linux.

**Storage and deletion.** The host writes no document, text or temporary file to disk. The file and the text are in the memory of two processes for the time of the request. The end of the request frees them, also after an error, a time-out or a cancel. If the person closes the page or cancels, the child is killed. If the app itself crashes, a child that is in work ends at its processor limit at the latest. There is nothing to clean at the next start. Memory is not overwritten, and the host can have swap: this is not a promise of secure deletion.

**Log.** One line for each conversion: the file type or the reason for a refusal, the count of pages, if it is complete, and the time. It has no person, file name or text. The output of the child for errors is discarded, because it can quote the document.

| Limit | Value | At the limit |
|---|---|---|
| File size | 32 MB, counted during the upload | `too_large` |
| Pages | 200 | `too_many_pages` |
| Text of one result | 8 MB | `text_too_long` |
| Memory of one child | 512 MB of address space | `too_complex` |
| Processor time of one child | 30 seconds | `too_complex` |
| Time of one child | 40 seconds | `timed_out` |
| Upload time | 5 minutes | `upload_timed_out` |
| Files on the host at the same time | 4, uploads included | `busy`, before the upload is read |
| Conversions at the same time | 2 | The next file waits for 15 seconds, then `busy` |

The most memory for documents is thus about 4 × 32 MB in the app and 2 × 512 MB in the children. The answers of the children add up to 2 × 24 MB.

Measured on 2026-12-28 on one Linux x86-64 development computer, with a release build and synthetic files: 200 dense typed pages took 1.3 seconds and 40 MB. A Word file with 4 million characters took 0.3 seconds and 45 MB. The largest use was 121 MB, for a 28 MB file of scans. Measure again on each supported host.

**Pages without typed text.** They have the state `not_read`, and a mark stands in their place in the text. A file that has only such pages gets `no_typed_text`, never an empty result. A PNG or JPEG file gets `picture`.

**Screens.** The start, the wait, the failure, the PDF result and the Word result. `scripts/catalog.sh` shows them from the real code.

- The browser draws the original page from the chosen file, with the code that Sign uses (`crates/pdf-pages`). The limit is 32 MB here and 10 MiB in Sign.
- The list of pages has a row with a state for each page. It has no small page pictures.
- The wait has no percentage: the upload and the reading are one request.
- On a phone, the text is first. "Show original" shows the page.
- The text of an unfinished Convert stays in the tab while the person uses another app. The [amendment of ADR 0027](../adr/linchpin/0027-retained-staff-work.md#amendment-proposed-convert) proposes this.
- "New file" asks first, if the person did not copy or download all of the text.

`scripts/test-convert-browser.py` tests this part from sign-in to download, with the real Auth and app programs and synthetic files.

**Not in this part:** OCR, a setting for administrators, and the block that turns Convert on in a release. OCR needs more time than one request can wait behind a proxy, so it needs a different answer format.

## Outcome and scope

An authorized, signed-in firm staff member uploads one PDF, DOCX, PNG or JPEG to the firm's processing host. They check the text on the screen, then copy it or download it as Markdown. The UI explicitly states that the selected file is transferred from the browser to the firm host, is processed there, and that the result is **unredacted**. OCR-derived text is **approximate** and must be reviewed, especially dates and amounts. Show unsupported, partial or skipped content and meaningful conversion warnings; never call output redacted or anonymized.

Reuse the existing `doc-convert` engine with locally provisioned models. No remote OCR, model download during conversion, batch, redaction, MCP, customer CLI, saved job history or automatic filing is included. Native text is used where the engine reports it; provenance and confidence must not be invented. The CLI is an engineering tool.

## Access and request flow

The user enters through the private HTTPS staff origin and authenticates. Require the existing session, firm binding, operation authorization, exact-origin/CSRF protections and recheck appropriate to every protected request, upload and download. Tailscale membership by itself does not authorize a staff member. Never expose the staff operation through public Share or Sign recipient routes, nor put service credentials in the browser. A dedicated conversion operation/admission rule must be reviewed if the existing contract does not cover it; fail closed until it does.

1. Render a labeled single-file form showing accepted formats, the firm-host transfer, unredacted output, OCR approximation and applicable limits. One explicit user action begins processing. Accessible errors must identify the failed stage without exposing host paths or contents.
2. Enforce request and per-file bounds while receiving the stream, including when content length is absent or false. Validate actual content and supported format independently of filename and MIME hints. Reject excess, malformed, encrypted or unsupported inputs unless their support is explicitly implemented and tested; do not treat an empty or partial engine failure as success.
3. Run the engine on the firm's approved processing host with a bounded number of concurrent jobs and bounded memory, CPU/time, document pages, expansion and output size. Resource accounting must cover decompression and parser expansion, not just upload bytes. Resource exhaustion, timeout or unavailable models returns a truthful error. Avoid an unbounded in-memory or disk buffer. Count the scanned pages before OCR starts, and refuse a file above that limit before any page is read.
4. Present the result only to the initiating authorized session, as set out in [Result screen](#result-screen). Show the text as plain text. A download is a same-origin authorized response with a safe generated filename, Markdown content type, `Content-Disposition: attachment`, no content sniffing, and `Cache-Control: no-store`. Do not embed untrusted Markdown as executable HTML. No pages, uploaded documents, outputs or credentials enter service-worker or browser application caches.
5. Recheck session and authorization at result retrieval. Expiry, sign-out, revocation or a different user/session denies access and triggers the approved cleanup path. Avoid placing content, session secrets or sensitive filenames in URLs. Do not expose public or reusable download links.

## Result screen

- Show the list of pages, the original page and the text of that page. A person needs the original to check OCR text.
- Draw the original in the browser from the file that the person selected. Do not send page images from the host. The crate `crates/pdf-pages` does this for Sign and Convert.
- A DOCX has no page image. Show its text only.
- Give each page one state in words and an icon: text from the file, from a scan, check this page, or not read.
- Read the pictures on typed PDF pages and in DOCX files. Keep picture text apart from typed text, and mark it: "From a picture. Check it against the original."
- The engine puts DOCX picture text after the document text, because it does not know the place of each picture. Say so on the screen.
- Never say that a page is blank. Say that it was not read, and why.
- Do not show the OCR confidence value. In synthetic tests, wrong amounts had high values.
- Put the same marks in the screen text, the copied text and the download. Each output says that it is unredacted, which text came from a scan or a picture, and which pages were not read.
- An incomplete download says so in its button, its file name and its first line. A mark stands in the place of each missing page.
- Ask before the person leaves a result that they did not download. The text is not kept.

## Lifecycle, limits and logging: decisions required before coding

The owner agreed to test these values on 2026-12-27. They are **not measured and not yet approved** for a deployment.

| Limit | Value to test | At the limit |
|---|---|---|
| File size | 32 MB | Refuse the file. |
| Pages in a file | 200 | Refuse the file. |
| Scanned pages in a file | 50 | Refuse the file before OCR starts. Say the count and the limit. |
| Processing time | 5 minutes | Stop, delete the partial result and say so. |
| Files with OCR in progress, per firm | 1 | The next file waits. Show the wait and permit a cancel. |

The other limits and the deployment implementation are also **not yet approved**. Set how many files can wait, how long a file can wait, and how pictures count toward the OCR limit. Before coding the upload/processing path, document and review the upload byte cap; decompressed/input character and output byte budgets; page, image/pixel and processing-time limits; per-firm concurrency and aggregate storage ceiling; response behavior at each limit; and how the engine's process-wide limits are safely initialized and enforced under concurrent requests. Select limits from measured memory, disk and latency on each supported processing host. No unlimited or library-default fallback is acceptable.

Prefer transient in-memory handling only where all applicable bounds can be enforced. If temporary files are necessary, use a private, access-controlled, non-public location with unpredictable server-generated names; never trust a user-supplied path. Record the location, access owner, disk capacity control and encryption requirements for each supported host. Delete input, intermediate and output files on successful download, failure, timeout, cancellation and session expiry; define a bounded expiry and startup/periodic recovery for crashes and abandoned uploads before implementation. Do not promise secure erasure on SSDs, snapshots, swap or backups; document and verify the deployment's actual storage and backup policy. Cleanup failures must be observable without leaking contents and must not be represented as successful deletion.

No durable document or output retention is intended for this slice. Approve the transient lifetime, behavior when download fails or disconnects, cleanup retries, crash recovery and any exceptional retention before building. Never log uploaded bytes, Markdown, document names, paths, credentials or model contents. Define permitted minimal operational metadata, its access, retention and purge; ensure proxy, application, model and error logs follow the same policy. Avoid response-body logging and payload-bearing crash reports.

Name supported processing host operating systems and architecture, model provisioning and licence/provenance, sandboxing/resource isolation and the fail-closed no-network configuration. Linux synthetic OCR results do not qualify other hosts. Windows OCR runtime needs qualification only if Windows is chosen as a processing host; a Windows browser alone does not trigger it.

## Result behavior and accessibility

A successful download must be accompanied by the unredacted warning. Mark results using OCR as approximate and expose available per-page provenance and skipped content without fabricating data or presenting unsupported pages as complete. A result with partial content may be offered only when the engine explicitly reports it and the UI clearly identifies the missing content; otherwise fail with a clear error. Model absence on a scan must not return empty success. Output should reflect the engine's text, with no silent redaction or substantive alteration.

The form and result state must work by keyboard with visible focus, clear labels, translated user-facing text, error/status announcements and no color-only signals. Review the accessibility tree with screenshots and complete applicable human keyboard and screen-reader checks.

## Acceptance and rollout

Using synthetic fixtures, test authenticated browser upload and download for text PDF and DOCX, scanned PDF with and without local OCR models, PNG and JPEG OCR, pictures on typed pages and in DOCX files, mixed or incomplete results, invalid input, oversized/expanded input, timeouts, a second scanned file while one is in progress and each configured limit. Exercise cleanup after success, failure, cancellation, disconnect, expiry and simulated process crash; verify the approved recovery process and restricted temporary location. Test that another user or expired session cannot retrieve a result; cross-origin requests, missing CSRF, unauthenticated staff and public-recipient paths cannot use conversion. Verify no document or output is cached or appears in logs, and that the actual processing deployment makes no external OCR calls.

Qualify OCR and resource limits on each selected processing host with real local models and synthetic inputs, including dates and amounts; disclose that real-world scan quality remains unmeasured until separately evaluated. Full live staff and external-recipient boundary verification is a separate board task; a browser conversion test or a login-page probe alone does not establish that deployment boundary. No customer release is implied by this spec.
