# Draft documents know their case

ADR 0026, seventh amendment. The Draft service only: the pages that use it come in the next change.

- A document records the case that its values came from, and the revision of that case. Each version of the document records it too.
- Staff can create a document without a case. They choose or make the case later.
- Apply takes the case values from the request, from the document itself, or from a case. For a case, staff must have seen its present revision.
- `documents/keep-values` records that staff saw a changed case and keep the values of the document.
- A list says how many required values are missing, which case each document has, and the type of each case.
- The same person must be able to read the case, and it must have the same owner as the document. The audit record names the case.

The service calls a case a *proceeding*, as before.

Documents from before this change have no case and no count. The service reads them as they are. An older program can read the new records: the audit actions are the same, and it ignores the new fields.
