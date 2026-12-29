# Clear steps in the guided setup

In the first pilot, a person could not see how far setup was, or that the second Tailscale link is a different one.

- Setup shows "Step 1 of 4" to "Step 4 of 4", and "Done." after each step. A repeated run shows the same parts without
  numbers, because it does not do all of them.
- The link for the public Share device says that it is a second, different link.
- Setup repeats "Still waiting" with the link every 30 seconds. Ctrl+C at step 2 still leaves Share for later.

`test_desktop_setup.py` tests the messages with a simulated clock. No real Tailscale device was used.
