# Share stage 6 independent review follow-up

A separate GLM review ran through OpenCode using the requested `omnirouter/openrouter/z-ai/glm-5.3-flash` route. It read the completed controller/UI and integration tests, returned findings, and made no edits. The coordinating agent checked the claims and made these fixes:

- A ready share whose link has not been explicitly copied now requires confirmation before New message or OS close. The controller and UI use the same guard; Copy password does not release it. The loopback regression checks that the original share/link survives a rejected reset.
- Adding a file retains the path text, including after a worker failure, so the user can correct it without retyping it.
- Busy and stopped command rejections now update error/status state before the live announcement.

The reviewer also raised intentionally cleared enrolment codes, fixed specification-limit wording, option invalidation, and modal identity. The enrolment code remains ephemeral and is cleared before transmission; server/name inputs remain, and retry is explicit. Existing composition tests cover password/option changes and reject empty/mismatched passwords. The core always invalidates review on an edit, including same-text note assignment used for pending custom-password input. The pinned egui `Id::unique` hashes its supplied source with fixed seeds; it is stable for the constant modal identifier. No speculative framework change was made for those claims.

After rebuilding the app from current source, all 11 app integration tests passed, including the uncopied-link regression. Shared target reuse had linked older component-worktree artifacts in a combined run; those failed combined results are not acceptance evidence. Final combined checks use a dedicated candidate target and rebuild the Share packages. Native clipboard verification is recorded separately and remains pending at this commit.
