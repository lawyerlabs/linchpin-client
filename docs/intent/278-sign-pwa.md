# Intent: #278 Sign PWA

Confirmed by the operator on 2026-12-15 in an interview. This records what
the operator wants; the spec is [docs/specs/sign-pwa.md](../specs/sign-pwa.md).

- **Outcome:** Staff use the installed PWA to prepare, review and send a PDF
  for signature in the browser. The result is production quality, not the
  smallest version.
- **Users:** Active firm members send their own documents. Members with an
  administrator's grant also act for the colleagues named in that grant.
- **Rendering:** `craft-pdf` raster runs in WebAssembly in the browser. The
  PDF reaches no server before a draft save or Send. A fallback renderer is
  chosen only if `craft-pdf` is shown to fail. No upstream craft-libs fixes.
- **Placement:** Click on the rendered page, or use the keyboard with
  live-region announcements. Fields are stored as page percentages.
- **Drafts:** Drafts are stored in the firm's own stack, not on Linchpin
  servers, so they survive a refresh, a closed tab or another device. Only
  Send reaches the Linchpin API (ADR 0015). Each draft records its
  owner. (Revised 2026-12-15 after ADR 0015.)
- **Acting for others:** A member with a grant can view, edit, delete and send
  drafts for the colleagues named in the grant. The journal, the audit log and
  the replies record the owner and the person who acted.
- **Email:** The firm's own mail server sends every Sign email: invitations,
  next-signer invitations, reminders, the completed copy and notices to the
  owner. Documenso sends none. `Reply-To` is the owner. Sign needs the firm's
  mail to be configured. (Added 2026-12-15, ADR 0017 §3.) The owner, the sender
  and other granted members can read the send outcome.
- **Grants:** An administrator grants permission to act for named colleagues.
  Auth stores and checks each member-to-member link. Administrators do not
  get the grant automatically.
- **Destination:** One filing destination per firm. The signing service owns
  it. The page shows it as read-only text.
- **Send safety:** The allowance, the uncertain-send block and request-ID
  recovery stay unchanged. Only the opaque request ID is kept in
  `sessionStorage`.
- **Retention:** A successful Send removes the stored draft PDF. Unsent
  drafts expire after 30 days. Drafts are encrypted at rest in the firm
  stack. A deleted or expired draft cannot be recovered.
- **Success:** A synthetic send works end to end. The sixth free send is
  refused before dispatch. (Superseded 2026-12-31: Free Sign now gives
  ten accepted sends each UTC calendar month in both modes, so the eleventh is
  refused.) Recovery after a lost response does not dispatch
  again. An uncertain send stays blocked after a restart. Direct requests obey
  the same rules. A non-administrator member can send. A granted member can
  send for a named colleague and for nobody else. A synthetic two-signer
  sequential request completes with every email from the firm's mail
  server and none from Documenso.
- **Constraints:** Rust only, with no handwritten JavaScript beyond ADR 0014.
  No upstream craft-libs changes. Synthetic data only. Base:
  `origin/linchpin-apps-dev`.
- **Out of scope:** PDFCraft. Server-side rendering. pdf.js or PDFium unless
  `craft-pdf` fails. More than one destination. Firm-wide grants.
  Reconciliation accounting (#79).
