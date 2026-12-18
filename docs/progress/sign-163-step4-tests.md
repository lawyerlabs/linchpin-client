# Sign #163 step 4 — preview integration tests (2026-12-14)

Added `apps/sign/tests/it/fixtures.rs` and `apps/sign/tests/it/preview.rs`,
registered both under `#[cfg(not(target_arch = "wasm32"))]` mod lines in
`tests/it/main.rs`. No production source was changed.

## What was added

### `tests/it/fixtures.rs`
Port of `investigations/shared-ui/sign-pdf-preview/src/fixtures.rs`.
Original synthetic work (MIT OR Apache-2.0); no third-party content, no client
documents. Generates deterministic PDF bytes for: portrait/landscape/mixed-size
pages, /Rotate 90/180/270, offset CropBox, UserUnit, scan (gray raster) and
vector-heavy pages, and hostile inputs (not-a-pdf, no-pages, truncated,
declared-encryption, zero-area-page).

Differences from the prototype:
- `PageSpec::user_unit` builder method renamed to `with_user_unit` to avoid
  an ambiguous method/field pair of the same name.
- `A4_LANDSCAPE` and `A5` made private (only used internally by `mixed_sizes`).
- `vector_heavy` closure uses `move` and writes the constant 16 777 216.0 as a
  literal to avoid a potential `cast_precision_loss` concern.

### `tests/it/preview.rs`
20 integration tests (16 ported from prototype + 4 new):

| # | Test | What it guards |
|---|------|----------------|
| 1 | portrait_and_landscape_report_orientation | geometry orientation |
| 2 | rendered_image_matches_page_aspect | aspect-ratio preservation |
| 3 | markers_land_at_expected_positions_unrotated | marker placement (no rotation) |
| 4 | rotation_swaps_extent_and_moves_markers_clockwise | /Rotate 90/180/270 |
| 5 | crop_box_defines_visible_area | CropBox narrowing + offset |
| 6 | crop_rotation_offset_compose | CropBox + /Rotate + non-zero origin |
| 7 | user_unit_scales_displayed_size | /UserUnit scaling |
| 8 | mixed_page_sizes_report_per_page_geometry | per-page geometry |
| 9 | standard_font_text_produces_ink | Type1 standard font without embed |
|10 | scan_and_vector_pages_render | raster + dense-vector pages |
|11 | hostile_inputs_fail_specifically | PreviewError variants, not blank pages |
|12 | zero_area_page_characterization | backend behaviour on zero-area MediaBox |
|13 | cancelled_render_leaves_document_usable | Cancelled + recovery |
|14 | out_of_range_page_errors | PageOutOfRange |
|15 | plan_budget_and_width_step | MAX_PIXELS budget + WIDTH_STEP rounding |
|16 | worker_events_carry_document_id | DocId isolation between workers |
|17 | document_switch_drops_stale_events_from_old_document | (new) stale event drop |
|18 | cache_budget_refuses_oversized_and_stays_within_budget | (new) ByteLru budget |
|19 | sign_ui_no_document_shows_preview_fallback | (new) no-doc fallback text |
|20 | sign_ui_real_render_shows_page_image | (new) full open→render→display path |

No items needed to be made `pub` beyond what was already public.

## Checks run

```
cargo fmt --all --check          → clean
cargo clippy -p linchpin-sign --all-targets --locked -- -D warnings → 0 warnings
cargo test -p linchpin-sign --locked → 43 passed, 0 failed
git diff --check                 → clean
```
