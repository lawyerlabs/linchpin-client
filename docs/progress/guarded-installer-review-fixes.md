# Guarded installer review fixes

The installer validates the exact packaged archive commands as Docker Compose
renders them, including the restore action in the entrypoint with no
command. The bundle builder requires the signed recovery guard field.

After a rollback restores and syncs the saved data, the installer pins the
previous images and atomically converts the saved-copy record into a rollback
receipt. An automatic rollback durably records that phase in the cutover
journal before removing the guard marker. The previous release can then
start, and its health is recorded separately. Explicit recovery uses the
receipt to finish the rollback without replaying the copy. A crash after
the marker clears cannot cause a later recovery to overwrite new writes.

Archive restore and data move accept only their own marker. A legacy empty
marker in setup-data belongs to archive restore. The guarded installer
refuses a legacy or foreign marker. Guard creation sets mode 0755
explicitly. An existing directory whose access would stop services or
allow writes by other accounts produces a repair message.
