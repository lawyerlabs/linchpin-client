# Redesign plan per coordinator corrections

## A. One file check
1. Modify `checked_document` to return entries with content types
2. Remove `screen_parts` and `ScreenedParts`
3. Keep functions pub(crate) - test through routes

## B. One text check
3. Single text check on each WML text part (by content type, not name)
4. Join paragraphs with newlines between them
5. Read: w:t, w:delText, w:instrText, w:delInstrText, fldSimple instr, wp:docPr descr, pic:cNvPr title, VML alt/title, w:alias, w:tag, w:docVar
6. Text boxes and hidden text via w:t
7. AlternateContent fallback text

## C. Refusals
8. Images: content type starts with image/
9. Tracked changes: ins, del, moveFrom, moveTo, cellIns, cellDel, cellMerge, *PrChange
10. Comments: 4 comment types. Custom XML: customXml/ path or customXml content types
11. All external/file-path relationships, decode %20/%40
12. List each content type in known_type with action

## D. Property stripping
13. Rewrite [Content_Types].xml with quick_xml events
14. Correct: docProps/app.xml (not extended.xml)
15. Remove property rels from _rels/.rels and word/_rels/document.xml.rels
16. Run check_docx on copy; realistic test files (one-line CT, _rels/.rels, etc.)

## E. Page
17. Edit services/app error handler for new hit kinds with place field
18. Correct help text/docs

## F. Order
19. message: admit before text check
20. cargo fmt, clippy, full tests