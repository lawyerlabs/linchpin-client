"""Measure explicit Docker OCI save archives without extracting or executing them."""

import hashlib
import json
import re
import tarfile

ROLES = ('linchpin-web', 'auth', 'share', 'init', 'backup', 'tailscale')
MANIFEST = 'application/vnd.oci.image.manifest.v1+json'
CONFIG = 'application/vnd.oci.image.config.v1+json'
_DOCKER_MANIFEST = 'application/vnd.docker.distribution.manifest.v2+json'
_DOCKER_CONFIG = 'application/vnd.docker.container.image.v1+json'
_MAX_METADATA = 4 * 1024 * 1024
_LAYER_TYPES = {
    'application/vnd.oci.image.layer.v1.tar',
    'application/vnd.oci.image.layer.v1.tar+gzip',
    'application/vnd.oci.image.layer.v1.tar+zstd',
    'application/vnd.docker.image.rootfs.diff.tar.gzip',
}
_MAX_MEMBERS = 100000
_DIGEST = re.compile(r'sha256:[0-9a-f]{64}\Z')


def _object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError('duplicate JSON key')
        result[key] = value
    return result


def _json(data):
    try:
        value = json.loads(data, object_pairs_hook=_object)
    except (UnicodeDecodeError, json.JSONDecodeError, RecursionError) as error:
        raise ValueError('invalid metadata JSON') from error
    if not isinstance(value, dict):
        raise ValueError('metadata must be an object')
    return value


def _digest(value):
    if not isinstance(value, str) or not _DIGEST.fullmatch(value):
        raise ValueError('invalid sha256 digest')
    return value


def _measure_image(stream, *, verify_layers=False):
    """Return the unique selected manifest and config digests."""
    try:
        with tarfile.open(fileobj=stream, mode='r:*') as tar:
            members = {}
            for member in tar:
                if len(members) >= _MAX_MEMBERS or member.name in members:
                    raise ValueError('too many or duplicate tar members')
                members[member.name] = member

            def read(name):
                member = members.get(name)
                if member is None or not member.isfile() or member.size > _MAX_METADATA:
                    raise ValueError('missing, non-file, or oversized metadata: ' + name)
                source = tar.extractfile(member)
                if source is None:
                    raise ValueError('unreadable metadata')
                data = source.read(_MAX_METADATA + 1)
                if len(data) != member.size:
                    raise ValueError('truncated metadata')
                return data

            def read_descriptor(desc, media_types):
                if not isinstance(desc, dict) or desc.get('mediaType') not in media_types:
                    raise ValueError('unsupported descriptor')
                digest = _digest(desc.get('digest'))
                size = desc.get('size')
                if type(size) is not int or size < 0 or size > _MAX_METADATA:
                    raise ValueError('invalid descriptor size')
                data = read('blobs/sha256/' + digest[7:])
                if len(data) != size or 'sha256:' + hashlib.sha256(data).hexdigest() != digest:
                    raise ValueError('descriptor content mismatch')
                return digest, _json(data), data

            def verify_layer(desc):
                if not isinstance(desc, dict) or desc.get('mediaType') not in _LAYER_TYPES:
                    raise ValueError('unsupported layer descriptor')
                digest = _digest(desc.get('digest'))
                size = desc.get('size')
                member = members.get('blobs/sha256/' + digest[7:])
                if type(size) is not int or size <= 0 or member is None or not member.isfile() or member.size != size:
                    raise ValueError('missing layer or layer size mismatch')
                source = tar.extractfile(member)
                if source is None:
                    raise ValueError('unreadable layer')
                checksum = hashlib.sha256()
                count = 0
                with source:
                    while chunk := source.read(1024 * 1024):
                        count += len(chunk)
                        checksum.update(chunk)
                if count != size or 'sha256:' + checksum.hexdigest() != digest:
                    raise ValueError('layer content mismatch')

            if _json(read('oci-layout')).get('imageLayoutVersion') != '1.0.0':
                raise ValueError('unsupported OCI layout')
            index = _json(read('index.json'))
            descriptors = index.get('manifests')
            if index.get('schemaVersion') != 2 or not isinstance(descriptors, list) or not descriptors:
                raise ValueError('invalid OCI index')
            selected = None
            for descriptor in descriptors:
                manifest_digest, manifest, manifest_bytes = read_descriptor(descriptor, (MANIFEST, _DOCKER_MANIFEST))
                if manifest.get('schemaVersion') != 2:
                    raise ValueError('invalid image manifest')
                config_digest, config, config_bytes = read_descriptor(manifest.get('config'), (CONFIG, _DOCKER_CONFIG))
                os_name, arch = config.get('os'), config.get('architecture')
                if not isinstance(os_name, str) or not isinstance(arch, str):
                    raise ValueError('missing config platform')
                platform = descriptor.get('platform')
                if platform is not None and (not isinstance(platform, dict) or
                        platform.get('os') != os_name or platform.get('architecture') != arch):
                    raise ValueError('descriptor platform differs from config')
                if os_name == 'linux' and arch == 'amd64':
                    if selected is not None:
                        raise ValueError('ambiguous linux/amd64 image')
                    selected = manifest_digest, config_digest, manifest.get('layers'), manifest_bytes, config_bytes
            if selected is None:
                raise ValueError('missing linux/amd64 image')
            manifest_digest, config_digest, layers, manifest_bytes, config_bytes = selected
            if verify_layers:
                if not isinstance(layers, list) or len(layers) > _MAX_MEMBERS:
                    raise ValueError('invalid layer list')
                for layer in layers:
                    verify_layer(layer)
            return manifest_digest, config_digest, manifest_bytes, config_bytes
    except (tarfile.TarError, OSError, EOFError) as error:
        raise ValueError('invalid or unreadable OCI archive') from error


def measure_image(stream, expected_config_id):
    """Return the manifest digest after matching the independently supplied config ID."""
    expected_config_id = _digest(expected_config_id)
    manifest, config, _, _ = _measure_image(stream)
    if config != expected_config_id:
        raise ValueError('substituted linux/amd64 image config')
    return manifest


def measure_manifest(stream, expected_manifest_id):
    """Return the verified manifest digest after matching the expected manifest ID."""
    expected_manifest_id = _digest(expected_manifest_id)
    manifest, _config, _, _ = _measure_image(stream, verify_layers=True)
    if manifest != expected_manifest_id:
        raise ValueError('substituted linux/amd64 image manifest')
    return manifest


def measure_catalogue(archives, expected_manifest_ids):
    """Return ordered release rows and a role-to-verified-manifest catalogue."""
    if set(archives) != set(ROLES) or set(expected_manifest_ids) != set(ROLES):
        raise ValueError('exactly the six explicit roles are required')
    rows, catalogue = [], {}
    for role in ROLES:
        manifest = measure_manifest(archives[role], expected_manifest_ids[role])
        rows.append({'role': role, 'reference': 'ghcr.io/lawyerlabs/linchpin/' + role + '@' + manifest})
        catalogue[role] = manifest
    return rows, catalogue


def measure(archives, expected_config_ids):
    """Return ordered release rows and a role-to-config-ID local catalogue.

    Both mappings must name exactly the six roles; archive values are seekable
    binary streams, and expected IDs must come from an independent local record.
    """
    if set(archives) != set(ROLES) or set(expected_config_ids) != set(ROLES):
        raise ValueError('exactly the six explicit roles are required')
    rows, catalogue = [], {}
    for role in ROLES:
        config_id = _digest(expected_config_ids[role])
        manifest = measure_image(archives[role], config_id)
        rows.append({'role': role, 'reference': 'ghcr.io/lawyerlabs/linchpin/' + role + '@' + manifest})
        catalogue[role] = config_id
    return rows, catalogue

def export_windows_metadata(images, output):
    """Write exact metadata for a six-role set, then return rows for release review."""
    if set(images) != set(ROLES):
        raise ValueError('exactly the six explicit roles are required')
    rows = []
    files = []
    for role in ROLES:
        archive, expected = images[role]
        expected = _digest(expected)
        with archive.open('rb') as source:
            manifest, _, manifest_bytes, config_bytes = _measure_image(source, verify_layers=True)
        if manifest != expected:
            raise ValueError('substituted linux/amd64 image manifest for ' + role)
        if max(len(manifest_bytes), len(config_bytes)) > 1024 * 1024:
            raise ValueError('metadata exceeds Windows installer size limit for ' + role)
        files.extend(((role + '.manifest.json', manifest_bytes), (role + '.config.json', config_bytes)))
        rows.append({'role': role, 'reference': 'ghcr.io/lawyerlabs/linchpin/' + role + '@' + manifest})
    output.mkdir()
    created = []
    try:
        for name, data in files:
            path = output / name
            with path.open('xb') as destination:
                created.append(path)
                destination.write(data)
    except OSError:
        for path in reversed(created):
            path.unlink(missing_ok=True)
        output.rmdir()
        raise
    return rows


if __name__ == '__main__':
    import argparse
    from pathlib import Path

    parser = argparse.ArgumentParser(description='Export measured Windows pilot image metadata without publishing images.')
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--image', required=True, action='append', nargs=3, metavar=('ROLE', 'ARCHIVE', 'MANIFEST_DIGEST'))
    args = parser.parse_args()
    images = {role: (Path(archive), digest) for role, archive, digest in args.image}
    if len(images) != len(args.image):
        parser.error('duplicate image role')
    try:
        rows = export_windows_metadata(images, args.output)
    except (ValueError, OSError) as error:
        parser.error(str(error))
    print(json.dumps(rows, separators=(',', ':')))
