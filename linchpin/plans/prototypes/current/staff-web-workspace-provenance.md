# Staff web workspace provenance

The [approved HTML](staff-web-workspace.html) is a byte-for-byte copy of the
owner-approved local PWA prototype. Its SHA-256 is
`04b4653a174970247d1e401a8c62820d01247ce8ca2252c0828cd50294d1facf`.
It is an offline, documentation-only artifact with synthetic data.

| Embedded asset | Origin and licence | SHA-256 |
| --- | --- | --- |
| Geist Sans Variable WOFF2 | Vercel, unmodified `Geist-Variable.woff2` from the original [Geist 1.10.0 package release](https://www.npmjs.com/package/geist/v/1.10.0), `package/dist/fonts/geist-sans/`, OFL-1.1. The release licence is embedded verbatim in the HTML. | `67bf41ef6cef0fc7d3e1e5abe1e04e1e1d4ba0792ae2da13658b72c1b6b7c2ef` |
| Sample page 1 thumbnail | Original Linchpin synthetic service-agreement text rendered to a 280 × 396 PNG in headless Chromium. First-party image under the repository licence. | `dcbcf74eb08e18798f49372278ad49aa690bd44068601ac289bf03fcb6abd7e2` |
| Sample page 2 thumbnail | Original Linchpin synthetic acceptance page rendered using the same method. First-party image under the repository licence. | `8d445e0239931e258794aba5bd8c10c5ec5e2f1adb859d356ee5375ec0dc489c` |
| Inline icons and sample wording | Original Linchpin icon geometry and invented document, workspace and account content, assembled for this prototype under the repository licence. | Recorded in the HTML snapshot hash above. |

The Accounting/Finance shell and [native Geist concept](linchpin-workspace-geist.html)
provided first-party design references. The sample Share previews reuse the two
embedded page images and a short synthetic text file. No client material,
third-party product artwork or live service data is included.

Geist is embedded in this one approved snapshot so the exact visual reference
opens offline from a clean checkout. It is not added to the runtime asset
pipeline. Production font packaging remains subject to Craft font guidance.
