# Share service in signed release installs

**Issue:** lawyerlabs/linchpin-ops#122, part 3a

`linchpin-stack` refused each stack with a `share` service, so it could not install the guided setup. Now it pins, checks and rolls back `share`, and copies `/instance/share-state` before each change.

The places of the Share data are only in the start command. The tool thus accepts only the exact command in `compose.desktop.yaml`. A test compares the two texts.

Share stays optional. If it is in the stack, it must have a health check.

## Not done

- A run with real containers. The test stack has no Share service. Part 3d does this run with the guided setup.
- The guided setup still has Docker volumes and one image. Part 3b changes this.
