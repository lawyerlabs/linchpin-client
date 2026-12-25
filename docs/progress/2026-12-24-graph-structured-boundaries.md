# Graph calendar and contact boundaries

The `.ics` and `.vcf` adapters now check component nesting before they change
the graph. Only direct event and card properties become facts. Malformed or
unsupported input is rejected. Contradictory dates are held for review.

This is a narrow parser. It rejects grouped vCard properties such as
`item1.EMAIL`, encoded values and non-UTF-8 charsets.
