Draft research now rechecks staff access and the approved destination before showing results.

## Shared panel and Draft

The staff shell offers one Research tool on desktop and phone. Direct lookup needs External Plugins and the staff member's provider grant. It works without Chat and MCP Gateway. Only the reviewed CanLII 0.4.1 and LegalX 0.1.2 manifest bytes enable this placement. Updating an allowlist entry requires review. Ship the plugin service and staff app before offering a new manifest. Check the placement and destination on the approval page, approve each manifest, set each key and grant staff access separately.

Keep the previous manifests available. To roll back, restore and approve the previous provider version and reload the workspace. Existing Draft tabs continue to use the original endpoints. During a mixed upgrade the editor keeps all Draft providers together in its original tab. Standalone pages remain available.

## Synthetic checks

Run the app integration tests filtered by `research`. For browser checks build the Draft service and app integration test executable, then run the following with Chrome, Playwright and the matching editor bundle. Use an approved test copy of the provider manifest. All provider replies come from the fixture.

```sh
python3 scripts/test-draft-browser.py --chromium "$CHROME" --editor-dir "$EDITOR" \
  --draft-service "$DRAFT" --app-tests "$APP_TESTS" --legalx-manifest "$MANIFEST" \
  --evidence "$OUTPUT" --only shared-research research insert-canlii insert-legalx --jobs 2
```

The four browser cases passed with the real plugin service and synthetic backend. Desktop and phone each exercised seven operations. The checks compare exact inputs and audit attribution, inspect focus and capture accessibility snapshots. Both providers passed protected heading refusal, insertion, one Undo, redo, save, reopen and Word link export. The prior Draft entry passed separately. Sign and Share used stub browser modules. Live access, a production upgrade and human screen reader review remain separate checks.

## Optional Assistant

Staff can prepare a typed lookup in Assistant, then review and edit it in Research. The in-process MCP adapter requires Chat, MCP Gateway and the approved provider. No model generates a query or sends one automatically. The earlier opt-in listener remains available for existing configurations.

For a comparison select two excerpts. For a memorandum select one to four. Review the exact excerpts and the active local model before confirming. The staff gateway keeps up to 128 candidate excerpts per session in memory for up to 15 minutes from the first eligible lookup. Each review covers one ordered selection and one deployment, and expires after use. Once the limit is reached, new selection controls return after expiry. Search and Draft insertion remain independent. The runtime receives only the approved excerpts alongside the request scope, action and deployment. It uses a fresh conversation without saved history or tools. Numbered citations still require human checking.

Ship the compatible Assistant runtime before enabling the new client. Without an active local model, model review is unavailable. Reverting the client leaves the earlier listener and stored citations intact. Run the Assistant service synthetic tests, the staff app tests, and `scripts/test-workspace-browser.py --chromium "$CHROME"`. Include `research-session` in the Draft browser cases to check unsaved work and session lock.
