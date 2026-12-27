# Firm Setup windows

- Firm Setup status and Linchpin Setup now install the Craft runtime when they start. Before, a debug build stopped at the second frame, and a release build did not use the Linchpin theme.
- Both windows paint the theme's panel colour behind their content. Before, dark text showed on eframe's dark clear colour.
- The windows follow the light, dark, contrast, motion and text size settings of the system.
- Linchpin Setup stays open while a step runs, also when the window is minimized.
- New tests open the window with its real hooks, and compare the background and text colours in light and dark.
- Linux windows were checked in light and dark. The Windows code was type-checked only.
