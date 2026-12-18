# Native clipboard backend correction

The first real native Linux probe reached compose, file snapshot, review, upload and the uncopied-link guard by keyboard, with screenshots paired with AT-SPI trees. It then found that Copy link updated app status but the OS clipboard had no share link. This was not a passing native end-to-end run.

The pinned eframe fork makes native clipboard support an explicit opt-in feature. Without it, egui-winit simulates a clipboard inside the application. The Share app now enables eframe's `clipboard` feature so link/password copy reaches the OS backend. This uses the installed framework's backend rather than another clipboard implementation or an application-owned service. No credentials or generated links are built in.

The initial no-dependencies metadata check did not prove the feature graph. Native resolution also requires six clipboard/Wayland support packages, now recorded in the lockfile. A final native clipboard/recipient round trip and the combined acceptance checks are pending; this commit does not claim those have passed. The earlier 11 app tests exercise the controller and AccessKit keyboard path, and cannot prove the OS clipboard.

For final proof use a build target dedicated to the acceptance checkout. Component worktrees and the combined checkout must not overwrite each other's acceptance artifacts. The current candidate target is `<scratch>/linchpin-share-acceptance-target`; old artifacts are retained, and Share package artifacts in the candidate target are rebuilt before final checks. This is build isolation, not a source-code change to Cargo or a deletion of other worktrees.
