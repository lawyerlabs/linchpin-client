# Firm-hosted redaction — ADR 0021 proposed

ADR 0021 proposes redaction as an enterprise module, `ee/services/redaction`, run only on firm-controlled infrastructure and never hosted by LawyerLabs. The client would convert locally, send markdown to the firm service, review each detection, and pass only the reviewed result to `ai-workflows`. v1 detection would be fixed patterns plus firm name lists; it is not complete and must never be called anonymization.

Nothing is implemented. The ADR is Proposed and depends on Proposed ADR 0019 for per-module receipts. ADR 0004 and ADR 0006 stay in force until an amendment is accepted. Vault TTL, encryption at rest, ML name detection and the amendment wording remain open.
