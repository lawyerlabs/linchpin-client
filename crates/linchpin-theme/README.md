# Linchpin theme and interface fonts

Craft owns the theme resolver, controls and fallback stacks. The existing semantic JSON assets supply Linchpin values; Firm Setup uses this crate. The browser application gets the same values from `assets/browser-tokens.css`.

Geist-Regular.ttf and Geist-SemiBold.ttf are committed in `fonts/`, unmodified from vercel/geist-font at pinned commit d07fbc10040381664adb11ca590ba9402ee1914c. Hashes are pinned in `geist-fonts.json` and verified by the unit test `committed_ttf_hashes_match_pins`. Licence notices are in `assets/fonts/` at the repository root, because the browser application also serves Geist.

`install_fonts` embeds both TTFs via `include_bytes!` and inserts them at the front of Craft's existing proportional and semibold families, keeping fallback coverage and document fonts independent. No external font directory (`CRAFT_FONTS_DIR`) is required or consulted. No network operation occurs during build or app startup.

`interface_font()` always returns `"Geist"`. Release packaging must carry `LICENSE-Geist.txt` and `OFL-Geist.txt` when the font is embedded.
