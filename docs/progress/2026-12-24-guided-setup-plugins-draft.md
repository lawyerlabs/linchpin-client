# The guided setup has External Plugins and Draft

The guided setup of `deploy/compose` now starts the plugin service and the Draft service. Both listen
only on `127.0.0.2`. Setup makes their settings, credentials and folders. An earlier stack gets them when
setup runs again.

Nobody can use them until an administrator activates them. Activation needs three values from Linchpin in
`.env`: the licensing address, its public receipt keys and the public catalogue keys. The plugin service
now also starts without a receipt key. It then refuses each receipt.

Backups have version 2. They include the Draft documents with their key, and the encrypted plugin keys.
They never include the vault key. The program still restores a backup of version 1.

Not included: a plugin backend, for example CanLII, and the Draft editor.
