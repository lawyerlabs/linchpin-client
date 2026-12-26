# Draft gate tests

Tests only. No service code changed. The tests cover the gates that were left in
`linchpin-ops` #83 and #94.

- **Full disk:** the test runs the Draft store on a real 4 MB file system. It fills the disk and
  tries each change with zero, one, two or more free blocks. Each failed change gives an error, and the last
  good version stays readable after a restart. The test needs its own mount namespace. It uses `unshare`,
  or `sudo -n unshare` where the kernel refuses that.
- **Plugin that lists `draft`:** Draft work sends nothing to such a plugin. Its backend gets only
  the typed inputs of its own action, or the staff ID for an access question. The plugin service
  refuses a request with other fields.
- **Backup:** the backup test now has files in each Draft folder. A Draft test opens a copied
  folder with every version. The two tests together cover the restore.

Not done: a new run of `rehearse_guided_release.py`. CI does not run that script.
