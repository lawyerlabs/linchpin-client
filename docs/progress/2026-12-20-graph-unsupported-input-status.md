# Graph demo reports incomplete inputs

The development `graph-build` command exits unsuccessfully when it skips an
unsupported input or an attachment without a filename. It still writes the
partial graph and timelines and identifies each skip on stderr. This prevents
a folder containing calendars, contacts, spreadsheets or `.msg` files from
appearing fully processed when the demo only ingests `.eml` files.

This is an incomplete-processing signal, not ingestion of those formats or
attachment contents. The demo still records attachment metadata only; it is
not qualified for firm use. Partial output files do not carry a completeness
marker, so callers must preserve and check the command's exit status.
