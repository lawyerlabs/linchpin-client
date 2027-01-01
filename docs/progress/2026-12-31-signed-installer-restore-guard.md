# Signed installer and restore guard

The guided installer checks `guard-init` against the signed backup image and
requires its exact entrypoint and command. It accepts the recovery wrapper used
by guided setup and still checks the complete command behind it for App, Auth,
Share and Plugins. Legacy stacks without the wrapper keep their existing
command checks. The guarded installer also checks its setup command.
The checker may use only DAC_OVERRIDE and its three required binds. The root
filesystem and legacy setup data are read-only, and the checker has no network.

Synthetic fixtures cover guided preparation, installation and update with the
guard. They also exercise refusal of image swaps, extra arguments, unsupported
rights and changed service commands before the update stops the stack.
A detached start that reports success while either device has exited must roll
back to the previous signed release.

Qualified against recovery revision `e598724caa655b879bfb076a71f43b0aa2ff2ae3`.
All 41 synthetic installer tests passed. The native recovery handoff test passed,
as did 14 Convert integration tests. A separate synthetic loopback run started
the actual guarded App, checked its close-on-exec lifetime lock and converted a
PDF with the pause marker present and removed. The same run verified that App,
Auth serve and Auth admin-link refuse an offline writer or a dangling incomplete
marker before touching config. The binaries from before the change refused the
new leading guard argument. No release signatures or packaged firm were used.
