# Native Sign preview dependencies

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Inventory against integration base `897db340b`, from `Cargo.lock` and the downloaded
package manifests. All stated licence identifiers are on Craft's allowlist.
Legacy slash expressions below are reproduced from their manifests.

Git packages retain the existing Craft revision. No third-party source or font file
is copied into Sign. Package source releases retain their licence and copyright
notices; release packaging must retain the applicable notices for linked code.
This inventory is not provider/deployment licence qualification (#126).

| Package | Version | Manifest licence | Pinned source release |
| --- | --- | --- | --- |
| `alloc-no-stdlib` | `2.0.4` | BSD-3-Clause | https://crates.io/crates/alloc-no-stdlib/2.0.4 |
| `alloc-stdlib` | `0.2.4` | BSD-3-Clause | https://crates.io/crates/alloc-stdlib/0.2.4 |
| `brotli` | `8.0.4` | BSD-3-Clause AND MIT | https://crates.io/crates/brotli/8.0.4 |
| `brotli-decompressor` | `5.0.3` | BSD-3-Clause/MIT | https://crates.io/crates/brotli-decompressor/5.0.3 |
| `craft-pdf` | `0.1.0` | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `font-types` | `0.11.3` | MIT OR Apache-2.0 | https://crates.io/crates/font-types/0.11.3 |
| `glifo` | `0.1.1` | Apache-2.0 OR MIT | https://crates.io/crates/glifo/0.1.1 |
| `hayro` | `0.7.1` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `hayro-ccitt` | `0.3.0` | Apache-2.0 OR MIT | https://crates.io/crates/hayro-ccitt/0.3.0 |
| `hayro-cmap` | `0.1.0` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `hayro-interpret` | `0.7.0` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `hayro-jbig2` | `0.3.0` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `hayro-jpeg2000` | `0.3.5` | Apache-2.0 OR MIT | https://crates.io/crates/hayro-jpeg2000/0.3.5 |
| `hayro-postscript` | `0.1.0` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `hayro-syntax` | `0.7.2` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `kurbo` | `0.13.1` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `phf` | `0.13.1` | MIT | https://crates.io/crates/phf/0.13.1 |
| `phf_generator` | `0.13.1` | MIT | https://crates.io/crates/phf_generator/0.13.1 |
| `phf_macros` | `0.13.1` | MIT | https://crates.io/crates/phf_macros/0.13.1 |
| `phf_shared` | `0.13.1` | MIT | https://crates.io/crates/phf_shared/0.13.1 |
| `pic-scale` | `0.7.16` | BSD-3-Clause OR Apache-2.0 | https://crates.io/crates/pic-scale/0.7.16 |
| `pxfm` | `0.2.1` | BSD-3-Clause OR Apache-2.0 | https://crates.io/crates/pxfm/0.2.1 |
| `read-fonts` | `0.39.2` | MIT OR Apache-2.0 | https://crates.io/crates/read-fonts/0.39.2 |
| `skrifa` | `0.42.1` | MIT OR Apache-2.0 | https://crates.io/crates/skrifa/0.42.1 |
| `skrifa` | `0.44.0` | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `stringprep` | `0.1.5` | MIT/Apache-2.0 | https://crates.io/crates/stringprep/0.1.5 |
| `vello_common` | `0.0.8` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
| `vello_common` | `0.0.9` | Apache-2.0 OR MIT | https://crates.io/crates/vello_common/0.0.9 |
| `vello_cpu` | `0.0.8` | Apache-2.0 OR MIT | https://github.com/storytold/craft-libs/tree/21804e1e7e523b7d17d6ad6b80d401eee3e14320 |
