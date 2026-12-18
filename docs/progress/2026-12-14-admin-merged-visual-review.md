# Admin merged Add signing visual review

For #176. Native Linux build at `51ab68319`, using the optional Geist font
input and an isolated Xvfb and D-Bus session. **Provisional owner visual
approval** applies to the shared wide Linux review and retry captures for
the synthetic Add signing walkthrough. Final visual acceptance remains open.

In the wide light window and at 390 × 760 in dark appearance with 150%
system text, native Enter advanced through missing prerequisites, review,
invitation failure and simulated retry. Each capture was inspected alongside
its matching AT-SPI tree. In the compact view the focused action scrolls
into view, and earlier review details remain above it in the scroll area.
Signing completion and recovery remained unverified on both layouts.

Headless execution of the same build returned exit 1 after the simulated
invitation failure and exit 0 after explicit retry. No signing service was
contacted. Windows and macOS verification and a human screen-reader
session remain open.
