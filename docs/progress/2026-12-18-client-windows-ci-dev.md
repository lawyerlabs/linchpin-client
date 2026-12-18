# Windows CI development-branch correction

The Windows installer package workflow now targets pull requests and pushes to `dev`; the hosted WSL probe targets pull requests to `dev`. Both replace the obsolete `prepare/linchpin-client` branch selector. Their path filters, read-only permissions and lack of signing secrets are unchanged. The installer job still builds and labels the unsigned synthetic pilot; it is not a production artifact or signing workflow.

Manual dispatch is explicitly not yet available. `lawyerlabs/linchpin-client` currently has default branch `main`, and neither Windows workflow exists on `origin/main`. GitHub requires a workflow with `workflow_dispatch` on the default branch before exposing manual dispatch. Both development-branch definitions retain `workflow_dispatch`, but this pull request cannot make the button or dispatch API usable by itself. Landing an approved workflow definition on `main`, or an operator-approved repository default-branch policy change, is required before dispatch can be tested. No repository setting was changed and no CI run was triggered.

No production build, protected signing job or release promotion is claimed here. Those depend on production trust selection, package lifecycle implementation and separately approved signing credentials.
