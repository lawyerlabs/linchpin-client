# Protect copies of the plugin keys

These rules apply to each server that runs the External Plugins service. Follow them before an administrator saves a real key.

## What to protect

| Item | Content | Location |
|---|---|---|
| `plugin-keys/` | Saved plugin keys, encrypted | Beside the plugin database |
| Vault key | The key that opens `plugin-keys/` | `vault_key_file`, or `plugin-vault.key` beside the database |
| `canlii_key_mount` | A plain-text copy of the CanLII key | A folder in memory |
| `key_mounts` | A plain-text copy of the key of each named package | One folder in memory for each package |
| Backend token | The plain-text token of each plugin backend | `credential_file` |

> **Warning:** A copy that has both `plugin-keys/` and the vault key gives access to each saved key. The encryption does not protect that copy.

## Rules for copies

1. Copy `plugin-keys/` only with the encrypted firm backup.
2. Keep the vault key out of that backup. Keep a separate copy, for example in a password manager.
3. Never copy the `canlii_key_mount` folder or a `key_mounts` folder. The service makes them again at each start.
4. Do not send a full copy of the stack folder to another person or service.

The backup command of the [guided setup](../../deploy/compose/DESKTOP.md#back-up-and-restore) obeys rules 1 and 2. If you do not have a copy of the vault key after a restore, the administrator saves the plugin keys again. Other stacks have no backup command. For these, do not back up `plugin-keys/`.

An update with [`linchpin-stack`](../../deploy/compose/RELEASE.md) copies `plugin-keys/` to `.release/rollback` in the stack folder. The copy never includes the vault key, and the tool deletes it after the update. If an update needs recovery, the copy stays until then. Exclude `.release/` from the same programs.

These tools can make a copy without a warning. Exclude the four items above from each one:

- Backup programs on the server.
- File sync programs, for example a cloud drive.
- Support bundles and archives of the stack folder.

Disk and virtual machine snapshots cannot exclude a folder. This includes an export of a WSL distribution. Do not make one on a server with a real key, unless the snapshot is encrypted and its key is stored in another place.

The update steps of a test stack can copy the full folder. Do this only if no real key is saved in the stack.

## Encrypt the disk

Full-disk encryption is recommended. It protects a lost or stolen disk. It does not protect a copy that a program makes while the server runs.

- **Linux:** use LUKS. Select disk encryption when you install the system. To check it, find the disk that holds the plugin database, then list its layers:

  ```sh
  findmnt -n -v -o SOURCE -T <database folder>
  lsblk -s -o NAME,TYPE <disk from the first command>
  ```

  A line of type `crypt` means that the disk is encrypted. This check does not apply inside WSL.
- **Windows, also with WSL or Docker Desktop:** use BitLocker on the drive that holds the virtual disk files. Linux tools inside WSL cannot show this. In an administrator terminal on Windows, run `manage-bde -status`.

Keep the recovery key away from the server.

Memory can move to swap. Encrypt the swap or turn it off. For WSL, set `swap=0` under `[wsl2]` in `.wslconfig` on Windows. Then run `wsl --shutdown`.

> **Warning:** `wsl --shutdown` stops every WSL distribution and each service in it.

## Check the server

Do these checks on each server before a real key is saved. Record the result, the date and the image version on the related issue.

1. Each key folder is in memory. On the host, use the folder in `canlii_key_mount`. Do this again for each folder in `key_mounts`:

   ```sh
   findmnt -n -o FSTYPE -T <canlii_key_mount>
   ```

   In a Compose stack:

   ```sh
   docker compose exec plugins grep canlii-key /proc/mounts
   ```

   If the LegalX backend is in the stack, do this again for `legalx-key`.

   The type must be `tmpfs`.

2. The swap is off or encrypted. `swapon --show` must show nothing, or only an encrypted device.
3. The disk encryption is on or off. Record which.
4. No backup, sync or snapshot program includes the four items.

## If you find a copy

1. Make a new key at the provider, for example at CanLII.
2. Save the new key in the app.
3. Cancel the old key at the provider.
4. If the copy has the backend token, change the token. See [Change the backend token](../progress/canlii-operator-steps.md#change-the-backend-token).
5. Delete the copy. Also delete it from the trash and from earlier versions in the sync or backup program.
6. Record what was copied, where, and when you canceled the key. Do not write the key in the record.
