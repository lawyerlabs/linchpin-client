# Add signing in Unified Admin

Design for #209. The archived [Review and export prototype](../../plans/prototypes/archive/draftxspace-review-and-export.html)
groups the job into Contents, Review and Export. Contents makes the
outgoing package explicit. Review gives the user a chance to correct
it before the final action. Export reports what happened. Reuse that
sequence in the current [Unified workspace](responsive-native-adoption.md).

## Entry points

**Set up your firm** links to **Signing setup**. The same task offers
**Add signing** when the firm comes back later. Both entry points open
the same walkthrough and return to the same management task. Navigating
away retains the draft and completed checks for the current session.
Opening the task or moving through review performs no external operation.

## First synthetic walkthrough

| Stage | What the lawyer sees |
| --- | --- |
| Contents | The signing adapter and Documenso as separate components. The fixture shows distinct reserved example hosts and version placeholders labelled as synthetic. |
| Preparation | Which component the operator must configure, which prerequisite is missing, and where the supported instructions live. Connection fields remain owned by Signing setup. |
| Review | Exact synthetic destinations, the access needed to check them, and the scope of the proposed check. The reviewer can see which operations would handle an invitation or document in a later authorized test. |
| Apply | **Run synthetic checks** explicitly runs the fixture. Deployment, service credentials, provider configuration and invitation delivery remain with their owners. |
| Results | Connection, captured invitation, signing completion and recovery appear as separate results. A passed connection cannot complete signing setup. A partial result remains visible across navigation. |

The missing-prerequisite fixture prevents Apply and identifies the operator
step. The partial failure fixture first verifies the connection and fails
the invitation check. Retry resumes at the failed check without repeating
the recorded connection result. The next result verifies stub invitation
capture. Signing completion and recovery remain unverified. Changing a
reviewed prerequisite invalidates the results tied to it.

## Implementation and evidence

Use the existing Signing setup task surface and workspace navigation.
Keep fixture state in the Admin task model and expose the same explicit
operations through headless execution. Keep focus on the next actionable
control after advancing or retrying. Announce result changes through the
existing live status treatment. Verify navigation, dark appearance and
enlarged text, and inspect the accessibility tree with each screenshot.

The [signing handoff](../../../docs/operations/signing-prototype-install-handoff.md)
and #203 own deployment and qualification. The [firm plugin ADR](../../../docs/adr/linchpin-dev/0007-firm-plugin-host.md)
and #81/#82 own package validation, approval and dispatch. This fixture
models checks only. No package install, server changes, email or provider
requests occur, and setup cannot be marked complete from fixture results.
