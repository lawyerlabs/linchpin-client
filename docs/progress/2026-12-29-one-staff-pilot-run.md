# One Staff pilot run for each commit

While a release pull request from `dev` to `main` was open, each merge to `dev` built and tested the staff image twice.
On #389 the second build continued after the required check had passed.

The run on `dev` now looks for the run of the release pull request on the same commit. If it finds one, it stops. If it
finds none, or GitHub does not answer, it builds as before. Runs for a pull request and for a release tag do not change.
