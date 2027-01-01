# Client filing qualification

The filing integration at `d91cadc8da44e6139937b9c9a80aebb00f8eab48` passed
the full Rust workspace suite with 2,338 passes and 13 existing ignores. The
workspace run used `flock --close`; the parent held the build lock without
passing its descriptor into child sandboxes.

The C5 regression passed. App unit tests had 228 passes. App integration had
434 passes and six existing ignores. Draft integration had 188 passes,
including editor save and missing-template recovery. Workspace Clippy with
warnings denied and 109 Compose tests also passed on this source.
