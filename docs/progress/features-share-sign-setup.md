# Feature pages: Share, Sign and Firm Setup

Added customer-facing pages for secure file sharing, document signing and
firm setup, and indexed them in `docs/features/README.md`.
Read the Share, Sign and firm-setup records listed on each page, plus
`PRODUCT.md`, the root `README.md` and the OCR spike evidence.
The document-conversion accuracy claim was corrected separately in #77.
Not verified: no code was run; link and status claims rest on
the records read, not on live testing.

Follow-up: the owner ruled that code is canon. Native Sign renders PDF pages
(`apps/sign/src/preview/`), and browser Sign sends through the Linchpin Web relay
(`services/linchpin-web/src/router/sign.rs`, `firm_sign.rs`) once the firm
configures the hosted signing service and mail. Updated the Sign feature page
to match. The matching `PRODUCT.md` and `AGENTS.md` changes are in a separate
policy PR. Historical
design records under `linchpin/docs/ui-foundation/` keep their dated wording.
