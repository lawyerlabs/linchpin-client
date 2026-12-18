# Standalone Share extraction

Created `linchpinshare-dev` from monorepo `origin/dev` at `f01177f25` and
cherry-picked the pushed Share service commit `d76d14b98`. Retained the workflow
core, service, tests, specification, wire contract and licences. Removed unrelated
product trees on this branch and replaced inherited workspace configuration with
Share-only settings using the same dependency versions and feature sets.

No Share runtime source, test or synthetic vector is changed by the extraction.
The native app, CLI, bridge and recipient viewer remain future work. Validation
results are recorded in the completion report; extraction is not deployment or
end-to-end product acceptance. The branch retains private monorepo history.
