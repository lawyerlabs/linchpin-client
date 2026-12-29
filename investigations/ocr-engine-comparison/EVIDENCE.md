# OCR engine comparison

**Date:** 2026-12-28. **For:** the OCR amendment of [ADR 0020](../../docs/adr/linchpin/0020-local-document-conversion.md#amendment-ocr-engine-2026-12-28).

This is a first comparison on synthetic pages, with a later test on [real scans](#real-scans). It does not qualify an engine for release.

## Method

- Computer: AMD Ryzen 5 5500, 12 threads, Linux x86-64, no graphics card used. Other work ran at the same time, so all times are approximate.
- Each engine ran without network access.
- Except in [Real scans](#real-scans), all pages are synthetic images in a PDF without a text layer. The page generators and outputs are not in this repository.
- A "fact" is a name, date, amount, court file number or phone number. It counts only if every character is correct. Spaces are ignored.

| Engine | Parts |
|---|---|
| A. Current | `doc-convert` at linchpin-libs `e82467c`: `pdf_oxide` 0.3.78 with `tract` 0.22.7. Models: `ch_PP-OCRv3_det` and `en_PP-OCRv5_mobile_rec` |
| B. Current models, other pipeline | The same two models and dictionary, with RapidOCR 3.10.1 and ONNX Runtime 1.32.0 |
| C. Indra Tiny | `indra-ocr` 1.3.1, `--variant tiny --mode ocr`, ONNX Runtime 1.32.0 |

## Speed and memory

| Test | A | B | C |
|---|---|---|---|
| Dense page, one core | 16 to 19 s | 8 to 9 s | 1 to 2 s |
| 50 dense pages at 300 dpi | 929 s, 2.7 GB (2-core cap) | Not run | 17 s, 1.2 GB (4 cores) |
| 5 dense pages, peak memory | 1.2 GB | 0.8 GB | 0.3 GB on one core, 1.1 GB on four |

A uses one core for one file. More cores did not make it faster.

## Facts read correctly

| Page | A | B | C |
|---|---|---|---|
| Clean, 300 dpi | 44 of 45 | 44 of 45 | 45 of 45 |
| 1.3 degrees tilt, blur and noise | 0 of 45 | 45 of 45 | 45 of 45 |
| Fax quality, 200 dpi, 0.5 degrees tilt | 13 of 45 | 45 of 45 | 45 of 45 |

On 50 dense pages, A and C each read 398 of 400 amounts correctly.

## Tilt alone

One clean page, turned by a small angle:

| Tilt in degrees | 0 | 0.3 | 0.6 | 1.0 | 1.3 |
|---|---|---|---|---|---|
| A | 44 of 45 | 41 | 8 | 0 | 0 |
| B | Not run | Not run | 44 | Not run | 44 |
| C | 45 | Not run | 45 | Not run | 45 |

At 0.6 degrees, A gave only its usual notes. It did not report the missing lines.

Cause, from the source of `pdf_oxide` 0.3.78 (`src/ocr/postprocessor.rs`): `calculate_contour_score` takes the mean score of the upright box around a line. A long tilted line fills less of that box, so its score falls below `box_threshold` (0.6), and the line is dropped. Short table cells were not affected.

## Tables

Rows with every cell correct and in the correct column, engine C:

| Table | Clean | 1 degree tilt and noise | Fax quality |
|---|---|---|---|
| With lines, 17 rows | 17 | 17 | 16 |
| Without lines, 31 rows | 31 | 31 | 30 |
| Cells with two lines of text, 10 rows | 6 | 6 | 7 |

- In the third table, C read every word. It put the second line of some cells in a separate row.
- At fax quality, C read `2025-09-11` as `2025-09-1i`, with confidence 0.94. Some correct amounts had a lower confidence. Confidence does not find these errors.
- A read most cell values, but it does not build tables. Values in one row can be in the wrong order.

## Real scans

Source: the 98 `old_scans` pages of [olmOCR-bench](https://huggingface.co/datasets/allenai/olmOCR-bench) (ODC-BY-1.0), from the Library of Congress. The text checks were verified by people. The scans are not in this repository.

30 pages are typed or printed, 63 are handwritten, and 5 are mixed. We sorted them by eye. The table gives the character errors in the checked passages of the 30 pages: the edit distance to the best match in the output, divided by the length of the passage. Lost text counts as errors.

| Pages | A | C |
|---|---|---|
| 18 images with one page | 28.6% | 7.9% |
| 12 images with two pages | 40.6% | 18.6% |
| The same 12, cut in half before OCR | Not run | 11.7% |

- **Two pages in one image.** The pages can have different tilts. C then reads one page correctly and the other badly. On one letter, the cut reduced the errors from 67 characters to 1.
- **Narrow columns.** On three newspaper images, C joined lines from adjacent columns. Most words were correct, but the order was wrong. 6% to 9% of the lines had a confidence below 0.8, so confidence does not show this fault. These three images caused most of the remaining errors of C.
- **Handwriting.** C passed 0 of 185 `present` checks on the 63 handwritten pages. This is expected, because it does not support handwriting.
- **Confidence.** On 7 handwritten pages, 75% to 100% of the lines had a confidence below 0.9. On 6 clean typed letters, 4% to 28% did.
- **Wrong text with high confidence.** C read "be expected?" as "e expected?" with confidence 0.99.

These are historic letters, booklets and newspapers. They do not show the result for modern office documents. Results of the `absent` checks are not given: they expect that page headers are removed, and C ran with `--keep-furniture`.

## Can `tract` run Indra Tiny?

Not without changes to the models. `tract-onnx` 0.22.7 did not load the published files, which hold compact weights. After the weights were unpacked, one of six models loaded (`orient`). The others stopped at `Resize`, `Gelu` or `Clip`.

## Model files

`datalab-to/indra-tiny` at `3ad0f39b22b21028792139f257a80986b51ea51b`, Apache-2.0. SHA-256:

```
3b7af3238a3fdc7edb042a169b977bcc9fa24675ba89d580e0603c4ba4132c82  det.onnx
bed19d0e6d1fdc4b536d920765efdcd68362c9a81033c1e793b39720d88b064c  order.onnx
1d3b50d64ac37774475db48511ae2c0e8819e0728df3af43bde4dd5138773592  orient.onnx
b8606c991c411b4f7c95dbe0b87d4de952bcb1fe418190ddfbc53a5080d17019  rec.onnx
587225948bd8dd39be9cdb41d932084dd35a33f16258cba2cc2609059899a0a1  tsr_rel.onnx
644528ba4c613967dad4ad2b3d7c71e59b7a193b7f785b23858d14bff9425371  tsr_split.onnx
269982c8d877324427ab90c2a99b3d07995a168e8f3873e5ef8cedcb6886e3bd  meta.json
3aa1e21044109c17d46842f8306b68c4919e506840fa3a76ba071ca2c850edd9  table_verify.json
```

## Not tested

Modern real scans, French documents, merged cells, tables that continue on a second page, Windows, ARM, and a Rust version of the Indra Tiny steps.
