# Workspace controls and saving

The catalogue covers responsive rows, entity selectors, compact actions, resizable panels and the tool strip. Run scripts/test-layout.py against the catalogue in Blood. Review changed visual marks in light and dark at desktop and phone widths.

Only forms explicitly marked data-autosave use the shell draft protocol. The service must check the viewer, permissions, current revision and request key inside its save flow. A successful response supplies the edit path and revision on an output element and a fresh request key. The shell retries an uncertain request with the original values and key before sending newer edits. Unacknowledged changes stay in the current tab with a navigation guard. Closing the tab can lose those changes.

Draft keeps its document editor, revision checks and conflict recovery. Panel width preferences stay local. Recording retention can delete audio and remains explicit, as do policy changes, permissions, spending limits, recording consent and publication. Forms marked data-confirm require confirmation before submission.
