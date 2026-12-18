# LinchpinShare CLI

Build with `cargo build --locked -p linchpin-share-cli`. Run `share-cli --help` for commands.
The CLI and desktop app use the same device file: `LINCHPIN_SHARE_CREDENTIALS`, or the platform settings folder (`$XDG_CONFIG_HOME/linchpin-share/device.json` on Linux, falling back to `$HOME/.config/linchpin-share/device.json`). There is no built-in server, enrolment code or token. Ask the firm admin for a single-use code; `enrol --code -` reads it from standard input without placing it in shell history.

`create` reads a bounded snapshot, shows the note, file names, sizes, hashes and options, then asks for confirmation. `--yes` is explicit unattended confirmation for the CLI; it does not enable MCP creation. A password is generated unless explicitly disabled. Link and password are printed separately on success. Protect terminal output and share the password through another channel. Password input currently uses standard input and is echoed on interactive terminals; the prompt warns about this.

`open - --out DIR --password-prompt` reads the link and then password from standard input. It verifies the envelope and all file digests before writing, and never overwrites existing files. A failed completion request reports that the server acknowledgement is missing. An uncertain upload is not described as having shared nothing; check the sender list before creating another share.

**MCP is deferred and is excluded from the default build and stage 6 deployment gate.** Its existing implementation is retained behind the optional `mcp` Cargo feature for later review. When explicitly built with that feature, MCP requires both existing directories:

```sh
share-cli mcp --automation-read-root /absolute/agent/input --automation-write-root /absolute/agent/output
```

Supported tools are `share.list`, `share.delete`, `share.device.status`, and `share.open`. `share.create` returns unavailable pending firm-authorized review. Downloads use a held directory capability; relative paths and symlinks cannot escape the write root. Device credentials are application configuration, not tool-selected document paths. Never place credentials in Git or pass them as tool arguments. MCP list and status never reveal tokens, keys or passwords.
