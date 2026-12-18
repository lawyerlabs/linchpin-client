# Product contracts

## Word → Sign: reviewed PDF to unsent draft

Target behavior, not a claim about the deployed Documenso API:

1. The lawyer reviews a PDF in Word. Cancelling sends nothing.
2. On explicit confirmation, Word submits those exact bytes. Later edits to the DOCX do not update the submitted snapshot.
3. Success means an **unsent draft** exists in the intended Documenso tenant. Word must not report an invitation or a signature. If the outcome is unknown, do not silently retry draft creation.

Verify with a synthetic document in an approved test tenant before treating this contract as implemented. See [issue #5](https://github.com/lawyerlabs/linchpin-dev/issues/5) for the API contract check.
