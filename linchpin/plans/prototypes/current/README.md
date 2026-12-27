# Approved Linchpin workspace visual references

For the staff browser app, follow the [workspace spec](../../../docs/staff-web-workspace.md).
The [PWA prototype](staff-web-workspace.html) is historical for layout, and still
shows the approved typography, spacing and colour.

The [native workspace concept](linchpin-workspace-geist.html) is historical. The desktop
apps are removed ([ADR 0028](../../../../docs/adr/linchpin/0028-browser-only-staff-app.md)).
The following approval text is history.

The owner approved the combined Linchpin/Unified composition and then requested icon-only destinations on both supporting panes. This is the authoritative reference for the next shared native workspace appearance and composition. It is not a blanket replacement for existing Word native chrome or product safety policy.

## View locally

Run `python3 fetch-fonts.py` in this directory once to populate the ignored `fonts/` cache, then open the HTML. The fetcher downloads the unmodified Regular, Medium and Semibold WOFF2 files from the pinned original Geist release and verifies SHA-256. With fonts cached, the HTML has no network dependency. Font files are not committed or embedded in an application; any native font adoption follows Craft font packaging requirements.

[Approved desktop capture](workspace.png) and [paired browser accessibility tree](workspace.accessibility.txt) preserve the reviewed state. These are browser-study evidence, not native screenshots.

## Authoritative decisions

- Geist Regular, Medium and Semibold for interface roles; document typography remains independently owned.
- Three primary regions with local headers. No full-width application toolbar or speculative application-switching rail.
- Linchpin identity, workspace context and search at Start; settings/account access anchored to its footer, outside the scrolling body. Expose only supported native capabilities during implementation.
- Icon-only Start and End destination strips, with meaningful accessible names, tooltips, actual focus and a distinct selected indicator.
- Active document identity, quiet state and relevant actions in the centre header; contextual tools at End.
- Quiet surfaces and dividers, open section grouping, restrained input borders and one clear primary action. No dashboard card treatment.
- Supporting panes may be open together, collapse independently and resize. Remember layout by app/task type. These behaviors are native implementation requirements, not functional claims about this HTML.

## Evidence boundary

The document, workspace, account, recipient, PDF rendering and field state are synthetic design content. The account menu and Destination note disclosure can open locally; search, app navigation, pane collapse/resize, field operations and product persistence are not implemented. The narrow stacked arrangement is a study fallback, not approved native responsive behavior. The owner-approved visual gate concerns the desktop composition; native constrained-window policy still needs review.

No authenticated account, saving, uploading, sending, provider service, PDF rendering qualification or screen-reader qualification follows from this approval. Keep the product's metadata-only fallback until actual rendering exists.

Font sources, pinned commit and hashes are in [font-provenance.json](font-provenance.json); notices are [OFL-Geist.txt](OFL-Geist.txt) and [LICENSE-Geist.txt](LICENSE-Geist.txt). Original geometric SVG icons and synthetic document wording were authored for this study. Production must use fitting Craft controls/icons rather than importing this HTML implementation. The only adaptation from the approved served snapshot is relative font paths; both hashes are recorded.
