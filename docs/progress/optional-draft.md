# Optional Draft

Schema 5 hosts can install Draft separately. Existing schema 4 stacks keep their bundled
service until an offline migration. See the [Linux guide](../../deploy/compose/LINUX-BUNDLE.md)
before changing a stack. Core updates stop installed apps before taking an encrypted backup
and restart them with the selected release. Register the recovery key before the first update.
Uninstalling Draft leaves its state and key in the backup set.
