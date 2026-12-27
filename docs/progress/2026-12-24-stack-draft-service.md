# Draft service in signed release installs

**Issue:** lawyerlabs/linchpin-ops#122

A schema 4 release has eight images since the Draft service was added. `linchpin-stack` did not know the new service, and refused each stack that had it. Now it installs, checks and rolls back `draft` as it does the other services. See [RELEASE.md](../../deploy/compose/RELEASE.md).

- The temporary copy for a rollback includes the Draft documents and their key.
- The tool reads the Draft configuration, and refuses a stack that keeps the documents outside the copied folder.
- The rehearsal has a bad Draft release that damages the Draft key.
- The tool accepts the Compose field `mem_limit`. It changes neither the program nor the place of its files.

## Not done

- The licensing service still accepts only seven images in schema 4. It needs its own change.
- No automatic check runs the tests of `linchpin-firm-setup`. It needs its own change.
