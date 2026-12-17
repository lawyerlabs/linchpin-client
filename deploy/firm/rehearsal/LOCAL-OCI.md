# Local OCI archive measurement

`local_oci.py` is an offline library for explicit, seekable Docker v29 `docker image save` OCI archive streams. It does not invoke Docker, access a registry, extract files, import, pull, or run images, or verify signatures. Callers must independently supply expected IDs; the tool does not authenticate their source.

For Docker v29 platform-specific image inspection, call `measure_catalogue(archives, expected_manifest_ids)`. The expected IDs are independently recorded Linux/amd64 **manifest** IDs from `docker image inspect --platform linux/amd64 <tag>`; default inspection may instead return an image index ID. The result `(rows, catalogue)` contains ordered `{role, reference}` rows and a role-to-verified-manifest runtime catalogue. `measure_manifest(stream, expected_manifest_id)` provides the single-image operation. Both validate the linked config digest even though the config ID is not supplied by inspection.

The separate `measure(archives, expected_config_ids)` mode is for independently recorded image **config IDs**. It returns the same ordered manifest-reference rows, but its catalogue maps roles to expected config IDs, not manifests. Config IDs and manifest IDs are distinct and must not be interchanged.

Both mapping modes require exactly `linchpin-web`, `auth`, `share`, `init`, `backup`, and `tailscale`. Archive values are open, seekable binary streams, one explicit archive per role; callers own file opening and closing. The archive may have `manifest.json`, but this code relies on the OCI index and content-addressed blobs instead.

The reader bounds metadata and member count, verifies descriptor sizes and hashes, validates the selected config platform and expected identity, and rejects ambiguous Linux/amd64 selections. Manifest-ID mode also streams and hashes each selected layer blob against the pinned manifest. Config-ID mode does not authenticate the manifest or layers. It does not validate a complete runnable image, bind an archive to a WSLC execution, establish provenance, or authorize deployment. It accepts direct OCI/Docker v2 image manifest descriptors in the root index, not nested indexes or image indexes with other artifact types. Signing and release verification are separate steps.

Synthetic tests: `python3 -m unittest discover -s deploy/firm/rehearsal -p test_local_oci.py`.

For Windows Setup release preparation, ship the approved signed envelope as
`release.json` beside the executable. Put the exact registry manifest and config
bytes in `release-images/<role>.manifest.json` and
`release-images/<role>.config.json` for each signed role. Preserve the original
bytes, including whitespace. Setup checks the manifest against the signed digest,
the config against its descriptor, and WSLC inspection against the config ID
and ordered layer IDs. The launch path must use the inspected immutable image ID
and confirm the created container references it before starting it. Windows
qualification must confirm WSLC supports this sequence.

To export the Windows metadata from local archives, use
`python3 deploy/firm/rehearsal/local_oci.py --output release-images` with one
`--image ROLE ARCHIVE MANIFEST_DIGEST` per role. The output directory must be
new. The command verifies all six archives before writing and prints ordered
image references for release review. It uses local manifest IDs, so after any
approved push confirm the registry preserved those exact IDs before signing.
