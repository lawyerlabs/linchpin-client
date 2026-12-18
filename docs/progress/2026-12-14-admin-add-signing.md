# Synthetic Add signing walkthrough

Part of #209. The shared Signing setup task retains the original synthetic
walkthrough across navigation. The fixture separates missing prerequisites,
review, connection success, invitation failure and invitation retry. Changing
prerequisites clears results. Signing completion and recovery stay unverified.

On Linux against base 517d2deda, formatting, all-target Admin Clippy with
warnings denied and all 13 Admin integration tests passed. The headless
fixture exited 1 on the first invitation failure and 0 after a successful
simulated retry. The application made no service requests.

Native Enter drove the four stages in a light 800 × 600 window and a dark
390 × 760 window with 150% system text. The screenshots were inspected with
their matching AT-SPI trees. The compact capture exposed an offscreen focus
target. The final build scrolls the focused action into view, confirmed by a
second compact capture. The review details can be scrolled independently.
Windows, macOS and a human screen-reader session were not run.
