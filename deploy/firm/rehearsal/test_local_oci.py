import hashlib
import io
import json
import tarfile
import tempfile
from pathlib import Path
import unittest

import local_oci


def blob(value):
    return json.dumps(value, separators=(',', ':')).encode()


def digest(data):
    return 'sha256:' + hashlib.sha256(data).hexdigest()


def archive(arch='amd64', duplicate=False, corrupt=None, platform=None):
    config = blob({'architecture': arch, 'os': 'linux'})
    layer = b'synthetic layer bytes'
    layer_path = 'blobs/sha256/' + digest(layer)[7:]
    layers = [{'mediaType': 'application/vnd.oci.image.layer.v1.tar', 'digest': digest(layer), 'size': len(layer)}]
    manifest = blob({'schemaVersion': 2, 'mediaType': local_oci.MANIFEST,
                     'config': {'mediaType': local_oci.CONFIG, 'digest': digest(config), 'size': len(config)}, 'layers': layers})
    descriptor = {'mediaType': local_oci.MANIFEST, 'digest': digest(manifest), 'size': len(manifest)}
    if platform is not None:
        descriptor['platform'] = platform
    index = blob({'schemaVersion': 2, 'manifests': [descriptor, descriptor] if duplicate else [descriptor]})
    members = [('oci-layout', blob({'imageLayoutVersion': '1.0.0'})), ('index.json', index),
               ('manifest.json', b'[]'), ('blobs/sha256/' + digest(manifest)[7:], manifest),
               ('blobs/sha256/' + digest(config)[7:], config), (layer_path, layer)]
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode='w') as tar:
        for name, data in members:
            if corrupt == 'layer' and name == layer_path:
                data = b'x' * len(data)
            if corrupt == 'missing' and name.endswith(digest(config)[7:]):
                continue
            if corrupt == 'config' and name.endswith(digest(config)[7:]):
                data = b'x' * len(data)
            if corrupt == 'manifest' and name.endswith(digest(manifest)[7:]):
                data = b'x' * len(data)
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
            if corrupt == 'duplicate' and name == 'index.json':
                tar.addfile(info, io.BytesIO(data))
    out.seek(0)
    return out, digest(config), digest(manifest)


class LocalOciTests(unittest.TestCase):
    def test_order_and_distinct_config_and_manifest(self):
        archives = {}
        expected = {}
        manifests = {}
        for role in local_oci.ROLES:
            archives[role], expected[role], manifests[role] = archive()
        rows, catalogue = local_oci.measure(archives, expected)
        self.assertEqual([row['role'] for row in rows], list(local_oci.ROLES))
        for row in rows:
            role = row['role']
            self.assertEqual(row['reference'], 'ghcr.io/lawyerlabs/linchpin/' + role + '@' + manifests[role])
            self.assertEqual(catalogue[role], expected[role])
            self.assertNotEqual(expected[role], manifests[role])

    def test_rejects_wrong_identity_or_archive(self):
        for change in ('config', 'manifest', 'missing', 'duplicate', 'architecture', 'ambiguous', 'platform', 'substitution'):
            with self.subTest(change=change):
                stream, config, _ = archive(arch='arm64' if change == 'architecture' else 'amd64',
                                            duplicate=change == 'ambiguous',
                                            corrupt=change if change in ('config', 'manifest', 'missing', 'duplicate') else None,
                                            platform={'os': 'linux', 'architecture': 'arm64'} if change == 'platform' else None)
                if change == 'substitution':
                    config = 'sha256:' + '0' * 64
                with self.assertRaises(ValueError):
                    local_oci.measure_image(stream, config)

    def test_manifest_mode_matches_platform_inspection_not_config_id(self):
        streams, expected, configs = {}, {}, {}
        for role in local_oci.ROLES:
            streams[role], configs[role], expected[role] = archive()
        rows, catalogue = local_oci.measure_catalogue(streams, expected)
        self.assertEqual(catalogue, expected)
        self.assertEqual([row['reference'].split('@')[1] for row in rows], list(expected.values()))
        self.assertNotEqual(expected, configs)
        stream, config, manifest = archive()
        self.assertEqual(local_oci.measure_manifest(stream, manifest), manifest)
        stream, config, manifest = archive()
        with self.assertRaises(ValueError):
            local_oci.measure_manifest(stream, config)

    def test_manifest_mode_rejects_mismatches_and_corrupt_config(self):
        stream, _, _ = archive()
        with self.assertRaises(ValueError):
            local_oci.measure_manifest(stream, 'sha256:' + '0' * 64)
        stream, _, manifest = archive(corrupt='config')
        with self.assertRaises(ValueError):
            local_oci.measure_manifest(stream, manifest)
        with self.assertRaises(ValueError):
            local_oci.measure_catalogue({}, {})

    def test_manifest_mode_rejects_modified_layer_bytes(self):
        stream, _, manifest = archive(corrupt='layer')
        with self.assertRaisesRegex(ValueError, 'layer content mismatch'):
            local_oci.measure_manifest(stream, manifest)

    def test_windows_export_preserves_exact_metadata_and_checks_digest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive_path = root / 'image.tar'
            saved, config, manifest = archive()
            archive_path.write_bytes(saved.getvalue())
            images = {role: (archive_path, manifest) for role in local_oci.ROLES}
            output = root / 'release-images'
            rows = local_oci.export_windows_metadata(images, output)
            self.assertEqual([row['role'] for row in rows], list(local_oci.ROLES))
            self.assertEqual(digest((output / 'auth.manifest.json').read_bytes()), manifest)
            self.assertEqual(digest((output / 'auth.config.json').read_bytes()), config)
            images['auth'] = (archive_path, config)
            rejected = root / 'rejected'
            with self.assertRaisesRegex(ValueError, 'substituted'):
                local_oci.export_windows_metadata(images, rejected)
            self.assertFalse(rejected.exists())

    def test_six_roles_are_required(self):
        with self.assertRaises(ValueError):
            local_oci.measure({}, {})

    def test_rejects_non_file_and_oversized_metadata(self):
        for oversized in (False, True):
            with self.subTest(oversized=oversized):
                stream = io.BytesIO()
                with tarfile.open(fileobj=stream, mode='w') as tar:
                    info = tarfile.TarInfo('oci-layout')
                    if oversized:
                        data = b' ' * (local_oci._MAX_METADATA + 1)
                        info.size = len(data)
                        tar.addfile(info, io.BytesIO(data))
                    else:
                        info.type = tarfile.SYMTYPE
                        info.linkname = '/etc/passwd'
                        tar.addfile(info)
                stream.seek(0)
                with self.assertRaises(ValueError):
                    local_oci.measure_image(stream, 'sha256:' + '0' * 64)

    def test_rejects_duplicate_json_keys(self):
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode='w') as tar:
            data = b'{"imageLayoutVersion":"1.0.0","imageLayoutVersion":"1.0.0"}'
            info = tarfile.TarInfo('oci-layout')
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
        stream.seek(0)
        with self.assertRaises(ValueError):
            local_oci.measure_image(stream, 'sha256:' + '0' * 64)


if __name__ == '__main__':
    unittest.main()
