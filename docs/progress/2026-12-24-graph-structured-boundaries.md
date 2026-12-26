# Graph calendar and contact boundaries

The `.ics` and `.vcf` adapters now check component nesting before they change
the graph. Only direct event and card properties become facts. Malformed or
unsupported input is rejected. Contradictory dates are held for review.

This is a narrow parser. It rejects grouped vCard properties such as
`item1.EMAIL` and vCard 2.1 bare parameters such as `TEL;HOME`. It rejects
encoded values and non-UTF-8 charsets on the properties it reads. It rejects
quoted-printable on every property, because a soft line break can hide one. An
unsupported address is held for review, and the rest of the file is kept.
