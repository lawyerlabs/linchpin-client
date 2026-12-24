# Dev images for the guided setup

The dev image workflow now also builds `share`, `init` and `backup`. The guided setup needs these images.

The load check now examines each program in `/opt/linchpin/bin/`, not only the start program. `linchpin-backup` is a static program, so the check starts it instead of listing its libraries.

The images stay unsigned and are for tests only.
