# Draft starts with the document

ADR 0026, seventh amendment. These are the staff pages. The Draft service part is in [the case of a document](2026-12-29-draft-case-link.md).

- **New document:** staff choose a kind, and one click makes the document and opens it. The proceeding, details and review pages are gone.
- **Case tab:** staff choose a case or fill in a new one beside the document. The groups open in place, as the firm setup steps do. Save case also puts the values in the open document.
- **Party names:** the fields say Plaintiff and Defendant, or Applicant and Respondent, when the type of proceeding is known.
- **A changed case:** each other document shows the earlier and the new values. Staff choose Use the new values or Keep the earlier values.
- **To finish:** a list of the required fields without a value. Each item goes to its field.
- **Save is the main button.** Apply shows only when a value is changed and is not in the document.
- **List:** the documents are in groups, one for each case, and then those without a case. The search works in the page only, so no client text goes into an address.
- **Ask Assistant** is removed from the document tools. It did nothing.

The contract has a new order for the groups of a case: Parties, Court, Our lawyer, Others to serve. The fields are the same.

`scripts/test-draft-browser.py` follows the new steps. It also checks Discard, Use and Keep.

Open: the owner must approve the new look before `approved-look.txt` changes.
