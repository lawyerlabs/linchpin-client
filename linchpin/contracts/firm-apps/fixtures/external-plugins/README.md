# External Plugins G0 fixtures

These synthetic inputs record expected behavior for the schema-2 manifest, wire-v2 requests and responses, approval matching, and installation-bound LM1 receipts. The approval record layout remains a draft. The fixture files are covered by the repository license.

- Parse each fixture file and compare its cases by name. For manifest and wire cases, feed the embedded UTF-8 strings into the reader so duplicate members survive. To reproduce a size case, append the specified ASCII spaces to the named base string and count its UTF-8 bytes.
- For approval, hash the exact raw manifest and compare all approval fields. Changing only the raw manifest whitespace invalidates the original approval. The proposed record layout lets the examples express those comparisons.
- For LM1, use only the embedded public test keys. Verify the original signed bytes, then check the receipt against the case's installation, time, module, and no-usage-limit requirement. Signature verification and receipt acceptance are separate checks.
- For the two blocked-link cases, retain the typed card and its source while suppressing the link.

Manual check on this draft inspected all four JSON documents and their 78 named case entries, checked all six size constructions, recomputed both manifest digests, and verified the expected signature outcome for all 13 synthetic LM1 tokens. The deliberately invalid signature failed verification. Running the vectors through the schema-2, wire-v2 and approval implementation and through the updated module reader remains downstream work.
