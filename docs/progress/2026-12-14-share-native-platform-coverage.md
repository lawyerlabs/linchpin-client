# Share Windows/macOS manual gate coverage

The manual Native checks workflow previously selected only Share's portable core.
Its Share selection now runs formatting, all-target Clippy, tests and a build for
all six Share packages, including the client credential tests and native app.
The Both selection includes Sign and these same Share packages. This corrects the
coverage boundary; the workflow remains manual-only and no hosted job was
requested by this change.

The existing pinned actions, toolchain and Windows/macOS matrix are retained.
This follows the extraction's existing departure from WordCraft-specific shared
Craft jobs. Actionlint validates the modified workflow, but is not platform build
or runtime proof. Dispatch consumes hosted runner minutes and requires operator
authorization under AGENTS.md rule 4. Synthetic tests do not use firm credentials.
Native GUI interaction and assistive-technology qualification remain separate
from these build/test jobs.
