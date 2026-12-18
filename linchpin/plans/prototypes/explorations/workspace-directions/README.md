# Historical workspace direction explorations

Three earlier comparable proposals requested by the owner after reviewing the responsive native workspace. The owner subsequently agreed to consolidate their roles into [one workspace candidate](../workspace-refined/index.html); these files are retained as historical comparison studies. The approved `../../current/` reference remains authoritative; these studies do not supersede it.

Open `index.html` to compare the narrow layouts, or `study.html?direction=document`, `?direction=guided`, and `?direction=review` for full-width interactive studies. Each supports Sign/Admin, narrow/wide windows, light/dark appearance and keyboard navigation.

1. **Document first:** document-centred workspace with supporting request/tools panes; mobile uses one surface at a time.
2. **Guided preparation:** sequential Document/Recipients/Fields/Review for Sign, Service checks/Backup evidence/Review for Admin.
3. **Review first:** read-only request/evidence summary with contextual editing.

All three use the same original synthetic service agreement, two example recipients and two fields. Interactions change only in-memory study state: add a recipient/field, assign a field, edit the message, switch stages and simulate failure/retry. No filesystem, account, tenant, network, service or provider operation is implemented. The illustrative page is design intent; native Sign remains metadata-only until a renderer is implemented and qualified.

The HTML/CSS/JavaScript is an offline design artifact, not a production toolkit or native implementation. Source, synthetic copy and arrangement are original Linchpin work under MIT OR Apache-2.0. No third-party product code or artwork was copied. Geist uses the already recorded original source commit and hashes in `../../current/font-provenance.json`, with notices in that directory. Only verified, ignored font-cache copies are used here. Captures and paired browser accessibility trees stay in ignored `evidence/`.

The Sign/Admin toggle on the comparison page changes all three frames. Full studies also offer a dark appearance toggle. No implementation direction is selected by these files.

## Icon and label comparison

The comparison page and each full study offer **Icons + labels** (default), **Labels only** and **Icons only**. Changes apply in place to workspace navigation and contextual view selectors, preserving entered values, focus and scroll. The comparison page updates all frames without reloading them. Primary actions and guided stage labels retain their text in every mode.

Icons are original small geometric SVGs authored in `study.js`. Contextual selectors pair small icons with labels; the floating mobile dock stacks icons above labels. Items have no individual borders. Selection keeps an accessible pressed/current state and a visible underline or soft dock highlight with stronger text/icon weight. Icons-only controls retain accessible names and native title tooltips. This is a visual comparison, not a decision to remove primary navigation labels from the native apps.

The icon comparison was checked in 54 combinations (three directions, two apps, three navigation styles, at 320/390/1440 px), with named controls and no horizontal overflow. In-place mode changes preserved pending recipient text, focused message input and scroll. Paired browser screenshots/accessibility trees and the local check report are served under `evidence/`; they are browser-study evidence, not native or screen-reader qualification.

## Floating dock refinement

At the owner's request, the narrow layouts now follow the visual arrangement of the first-party `app-linchpin` bottom toolbar: one inset rounded container, restrained elevation, unframed items, icons above labels and a soft active-state highlight. Geometry and SVGs were authored here; no Svelte component or CSS implementation was copied. The current source reference is `frontend/src/lib/components/shell/MobileTopBar.svelte` in app-linchpin.

Document-first and Review-first use the dock for destinations. Guided preparation uses the same container for its existing Back/Continue/Review actions; stage names retain their text. Primary actions stay labelled in every comparison mode. No unsupported Search, Ask or account capabilities are introduced. Existing native Rust changes remain untouched by this prototype refinement.
