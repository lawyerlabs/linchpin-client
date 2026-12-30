# Shared component audit

| Surface | Current duplication or risk | Shared owner |
| --- | --- | --- |
| Catalogue, plugin rows, people and connections | Labelled add actions draw their own symbols or omit them | Staff UI button and icon helpers |
| Selection groups, list filters and research sources | Separately built labels, clear actions and removal buttons | Shared choice controls and row actions |
| Sign recipients and fields | Adding uses plus, removing may also delete dependent fields | Keep destructive removal explicit |
| Assistant, standalone conversation and saved copies | Only Assistant uses the message wrapper | Host message renderer over the shared escaped utterance |
| Tool strip | Simultaneous activities compete with phone navigation | Shell activity controls |
| Record settings and firm controls | Removing access or shortening retention changes policy or data | Keep explicit labels and confirmations |

Use a common presentation for equivalent actions. A change to presentation must preserve the submitted
name, value, default button, authorisation, native fallback and the ability to distinguish undo from deletion.
