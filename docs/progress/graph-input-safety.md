# Graph input safety

- `graph-build` skips symbolic links and reports the build as incomplete. It reads input only through the opened input folder, so a link that replaces a listed file or folder cannot lead outside.
- `graph-build` stops with an error when input is deeper than 128 folder levels.
- The graph evaluator no longer verifies a MIME-part file name from duplicate, conflicting or extended filename metadata. It uses `mime_attachment_name`, which also verifies the name of a single-part message's own attachment.
