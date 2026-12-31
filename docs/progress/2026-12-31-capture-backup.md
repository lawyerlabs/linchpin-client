# Capture backup and restore (2026-12-31)

Archive format 6 includes Capture audio, transcripts and their key. The
restore test uses a new folder and synthetic recordings from two people. It
checks the archived files and modes, and that a restore keeps data on a used
installation. Format 5 still restores, with a warning that it has no recordings.

A synthetic 5 GiB rehearsal on the shared development machine took 273.4 seconds
to write and verify the archive and 21.8 seconds to check it on its own. It was
not a timed update or restore on firm hardware. Several staff members can hold
more than 5 GiB between them; this run does not establish that the 30-minute
update steps are long enough for every firm.
