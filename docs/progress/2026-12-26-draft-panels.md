# Draft outline and "Ask Assistant" tab

For `linchpin-ops` #84 and #86. The operator put both in the first release.

- **Outline:** a new tab in the left panel lists the headings of the document. Staff select a
  heading by mouse or keyboard, and the editor goes to it. The page reads the headings from the
  editor in the browser. Nothing goes to a server, and the saved document does not change.
- **Left panel:** its name is now "Workspace". "Shared details" is its first tab.
- **Ask Assistant:** the last tab in Document details. It says that the function is not available
  and that nothing goes to an assistant. It has no controls.
- **Tabs:** tabs in the right panel now wrap when the names do not fit. A repeated style rule had stopped
  this on all pages.

Limits: the editor describes the first 2,000 parts of a document. The outline says so when a
document is longer. Headings inside tables are not in the outline.

`scripts/test-draft-browser.py` has a new `outline` part. CI does not run that script.
