# SMTP password file checks

The SMTP password file is now checked when it is read. On Unix it must be a
regular file with one link, owned by the service user or root, with no group or
other access. On Windows it must not be a link, and only the service user and
SYSTEM can access it. A file that fails a check refuses the start.
