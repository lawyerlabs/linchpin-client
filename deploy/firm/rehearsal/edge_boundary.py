#!/usr/bin/env python3
"""Disposable, offline edge boundary experiment; not a production qualification."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
import uuid


def docker(*args, check=True):
    return subprocess.run(['docker', *args], check=check, text=True, capture_output=True, timeout=60)


def parse_status(line):
    match = re.fullmatch(r'HTTP/1\.[01] ([1-5][0-9][0-9])(?: [^\r\n]*)?\r?\n?', line)
    if not match:
        raise ValueError('probe did not receive an HTTP status')
    return int(match.group(1))


def request(probe, host, port, method, path):
    # Arguments are positional, not interpolated into shell code.
    script = 'exec 3<>/dev/tcp/$1/$2 || exit 1; printf "%s %s HTTP/1.1\\r\\nHost: fixture\\r\\nConnection: close\\r\\nContent-Length: 0\\r\\n\\r\\n" "$3" "$4" >&3; IFS= read -r line <&3 || exit 1; printf "%s\\n" "$line"'
    out = docker('exec', probe, 'timeout', '5', 'bash', '-c', script, 'probe', host, str(port), method, path)
    return parse_status(out.stdout)


def expect_status(probe, host, port, method, path, expected):
    actual = request(probe, host, port, method, path)
    if actual != expected:
        raise RuntimeError(f'{host}:{port} {method} {path}: expected {expected}, got {actual}')


def healthy(probe):
    expect_status(probe, '127.0.0.1', 8080, 'GET', '/assets/boot.js', 200)


def refused(probe, host, port):
    result = docker('exec', probe, 'timeout', '5', 'bash', '-c', 'exec 3<>/dev/tcp/$1/$2', 'probe', host, str(port), check=False)
    # Bash reports refused connections as 1; timeout (124), missing tools and
    # Docker errors are not evidence of isolation.
    if result.returncode != 1 or 'Connection refused' not in result.stderr:
        raise RuntimeError(f'could not prove connection refusal for {host}:{port}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--edge-image', required=True, help='already built local scratch edge image ID')
    parser.add_argument('--helper-image', required=True, help='cached pinned Ubuntu image, reference with @sha256 digest')
    share_source = parser.add_mutually_exclusive_group(required=True)
    share_source.add_argument('--share-binary', type=Path, help='freshly built Linux Share server binary')
    share_source.add_argument('--share-image', help='locally verified immutable Share image ID')
    args = parser.parse_args()
    if not re.fullmatch(r'.+@sha256:[0-9a-f]{64}', args.helper_image):
        parser.error('helper image must be pinned by sha256 digest')
    binary = args.share_binary.resolve(strict=True) if args.share_binary else None
    if binary is not None and not binary.is_file():
        parser.error('share binary must be a file')
    if args.share_image and not re.fullmatch(r'sha256:[0-9a-f]{64}', args.share_image):
        parser.error('share image must be a full immutable image ID')
    if not re.fullmatch(r'sha256:[0-9a-f]{64}', args.edge_image):
        parser.error('edge image must be a full immutable image ID')

    def binding(reference):
        # Inspect only; --pull=never below prevents fallback to a registry.
        image_id = docker('image', 'inspect', '--format', '{{.Id}}', reference).stdout.strip()
        manifest = docker('image', 'inspect', '--platform', 'linux/amd64', '--format', '{{.Id}}', image_id).stdout.strip()
        return image_id, manifest

    edge = binding(args.edge_image)
    helper = binding(args.helper_image)
    share_binding = binding(args.share_image) if args.share_image else helper
    name = 'firm-edge-rehearsal-' + uuid.uuid4().hex
    containers = []
    network = None
    errors = []
    try:
        with tempfile.TemporaryDirectory(prefix=name + '-') as directory:
            root = Path(directory)
            # Bind-mounted mode files are synthetic and readable by UID 10001.
            os.chmod(root, 0o755)
            (root / 'staff').write_text('staff\n')
            (root / 'viewer').mkdir()
            (root / 'viewer' / 'viewer.js').write_text('synthetic viewer\n')
            (root / 'viewer' / 'viewer_bg.wasm').write_bytes(b'\0asm\x01\0\0\0')
            network = docker('network', 'create', '--internal', '--driver', 'bridge', name).stdout.strip()
            data = json.loads(docker('network', 'inspect', network).stdout)[0]
            if not data.get('Internal') or data.get('Driver') != 'bridge':
                raise RuntimeError('internal bridge could not be verified')

            def create(suffix, images, network_mode, *options):
                container = docker('create', '--name', name + '-' + suffix, '--pull=never',
                                   '--platform', 'linux/amd64', '--network', network_mode, *options).stdout.strip()
                containers.append(container)
                (actual,) = json.loads(docker('inspect', container).stdout)
                host = actual['HostConfig']
                if ((actual['Image'], actual['ImageManifestDescriptor']['digest']) != images
                        or host['NetworkMode'] != network_mode or host['PortBindings'] or host['Privileged']):
                    raise RuntimeError(f'{suffix}: container image or isolation differs from the rehearsal plan')
                return container

            def start(container):
                docker('start', container)

            staff = create('staff', edge, network, '--dns', '127.0.0.1', '--tmpfs', '/var/lib/tailscale:rw,noexec,nosuid,nodev,uid=10001,gid=10001,mode=0700', '--mount', f'type=bind,src={root}/staff,dst=/etc/linchpin-edge/mode,readonly', args.edge_image)
            start(staff)
            inspect = json.loads(docker('inspect', staff).stdout)[0]
            address = inspect['NetworkSettings']['Networks'][name]['IPAddress']
            import ipaddress
            if not ipaddress.ip_address(address).is_private:
                raise RuntimeError('staff bridge address is not private')
            (root / 'recipient').write_text(f'recipient\nhttp://{address}:8082\n')
            recipient = create('recipient', edge, network, '--dns', '127.0.0.1', '--tmpfs', '/var/lib/tailscale:rw,noexec,nosuid,nodev,uid=10001,gid=10001,mode=0700', '--mount', f'type=bind,src={root}/recipient,dst=/etc/linchpin-edge/mode,readonly', args.edge_image)
            start(recipient)
            if args.share_image:
                share_launch = (args.share_image,)
                viewer = '/opt/linchpin/share-viewer'
            else:
                share_launch = ('--mount', f'type=bind,src={binary},dst=/share,readonly',
                                '--mount', f'type=bind,src={root}/viewer,dst=/viewer,readonly',
                                '--entrypoint', '/share', args.helper_image)
                viewer = '/viewer'
            share = create('share', share_binding, 'container:' + staff, '--tmpfs', '/data:rw,nosuid,nodev,mode=0700',
                           *share_launch, 'serve', '--db', '/data/share.db', '--blobs', '/data/blobs',
                           '--listen', '127.0.0.1:8081', '--recipient-listen', f'{address}:8082',
                           '--public-url', 'https://share.example.test', '--viewer-dir', viewer)
            start(share)
            probe = create('probe', helper, 'container:' + recipient, '--entrypoint', '/bin/sleep', args.helper_image, 'infinity')
            start(probe)
            # Startup races must not be mistaken for a healthy service.
            deadline = time.monotonic() + 20
            while True:
                try:
                    healthy(probe)
                    break
                except (ValueError, RuntimeError, subprocess.SubprocessError):
                    if time.monotonic() >= deadline:
                        # These are only this run's synthetic containers. Keep
                        # the bounded diagnostic local, before fixture teardown.
                        for label, container in (('share', share), ('recipient edge', recipient)):
                            state = docker('inspect', '--format', '{{.State.Status}}', container, check=False).stdout.strip()
                            logs = docker('logs', '--tail', '8', container, check=False)
                            print(f'{label} ({state}): {logs.stdout[-2000:]}{logs.stderr[-2000:]}')
                        raise RuntimeError('recipient health unavailable')
                    time.sleep(0.5)
            expect_status(probe, address, 8082, 'GET', '/assets/boot.js', 200)
            for host, port in [('127.0.0.1', 8080), (address, 8082)]:
                for method, path in [('POST', '/api/v1/devices/enrol'), ('GET', '/api/v1/shares'), ('GET', '/internal/health'), ('GET', '/manage/v1/senders'), ('GET', '/staff/v1/shares')]:
                    expect_status(probe, host, port, method, path, 404)
            refused(probe, address, 8081)
            refused(probe, '127.0.0.1', 8081)
            print('READY (synthetic recipient path only): relay reaches Share and private routes are refused', flush=True)
            docker('stop', '--time', '3', share)
            expect_status(probe, '127.0.0.1', 8080, 'GET', '/assets/boot.js', 502)
            try:
                healthy(probe)
            except RuntimeError:
                pass
            else:
                raise RuntimeError('health incorrectly succeeded after Share stopped')
            print('NON-READY (synthetic recipient path): stopping Share made the relay report HTTP 502', flush=True)
            print('PASS: local recipient boundary and failure probe; NOT a deployment qualification')
    finally:
        for container in reversed(containers):
            result = docker('rm', '-f', container, check=False)
            if result.returncode:
                errors.append('container ' + container)
        if network:
            result = docker('network', 'rm', network, check=False)
            if result.returncode:
                errors.append('network ' + network)
        if errors:
            raise RuntimeError('cleanup failed: ' + ', '.join(errors))


if __name__ == '__main__':
    main()
