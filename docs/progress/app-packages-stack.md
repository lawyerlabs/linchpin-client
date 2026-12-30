# Apps with a separate download: installer commands

`linchpin-stack` has `app-download`, `app-show`, `app-install`, `app-remove` and `app-list` for the signed packages of Finance and the Register (lawyerlabs/linchpin-ops#137). The guided setup makes the network, the settings and the folders of the apps. The plugin service reads the manifest of an app at each use, so an installation needs no restart.

The unit tests use a synthetic key and a fake Docker. A rehearsal with real containers is in the private repository of the apps. The public key of the owner is in the code. No package is signed with it yet, and no firm has used this.
