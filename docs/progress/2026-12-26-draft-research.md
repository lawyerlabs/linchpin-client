# Research in Draft

For `linchpin-ops` #89. The operator put CanLII research in the first release.

- **Tab:** Document details has a Research tab. It shows only when the firm has External Plugins.
  If the plugin service does not answer in 5 seconds, the tab still shows, and the document opens.
- **Plugins:** the tab lists each approved plugin that names `draft` in its `apps` and that the staff
  member can use. It shows only read actions whose inputs are text or a choice.
- **What goes out:** a search sends the plugin, its revision, the action and the typed words. The
  app refuses any other field, so no document text, client name or document ID can go to a plugin.
  Opening the tab and typing send nothing to the plugin. Each button names its words and its destination.
- **Results:** each result says "Retrieved, not verified". Nothing enters the document until staff
  select **Insert citation**. The text then gets its approved `https` link at the cursor. The editor
  refuses locked text.
- **Sources:** Draft saves the source name, address and time of each inserted citation with that
  version, encrypted. It keeps a source only while its link is in the document. Undo and a save
  thus remove it.

`crates/canlii-plugin/src/manifest.json` is now version 0.4.0, because it names `draft`. A firm that
approved 0.3.0 must review, approve and enable 0.4.0. Until then, CanLII is only on the Plugins page.

**Insert citation** needs an editor bundle that can insert a link with its text. An older bundle
does not have this function.

`scripts/test-draft-browser.py` has a new `research` part with a synthetic plugin. CI does not run it.
No live CanLII request was made.
