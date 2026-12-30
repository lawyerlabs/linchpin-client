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
