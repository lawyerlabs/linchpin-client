# Apps with a separate download: Approve and install

An administrator can install and update Finance from **Manage plugins** (lawyerlabs/linchpin-ops#137). The staff app downloads the signed packages with the licence of the firm. The new service `linchpin-stack serve` installs them. It runs on the server without a network, and reads one request file. After the installation, the staff app approves and enables the app for the same administrator.

The tests use a synthetic key, a pretend licensing service and a pretend installer. A rehearsal with real containers is in the private repository of the apps. The public key of the owner is in the code. No package is signed with it yet, and no firm has used this.
