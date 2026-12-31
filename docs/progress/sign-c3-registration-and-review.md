# Sign registration and first-send review

Client implementation for lawyerlabs/linchpin-ops#297 uses the approved R4 mockups. Signing registration remains in Admin > Signing and uses typed codes, with the saved licensing origin preserved for existing installations. The allowance renewal uses the existing local-time rendering.

Set all three service environment values from the approved publication record to open registration: LINCHPIN_SIGN_TERMS_URL, LINCHPIN_SIGN_PRIVACY_URL and LINCHPIN_SIGN_TERMS_VERSION. The URLs must be HTTPS. The service has no publication defaults. The terms version sent to licensing is the version shown by the registration form.

The first-send notice stays inside the existing Sign review. Back returns to the saved draft. Send requires an explicit acknowledgment until the firm's settings record it, and the send endpoint refuses a linked colleague's draft. A missing firm settings store requires the acknowledgment on each send. Filing, attachment delivery and retries remain with the existing Sign pipeline.
