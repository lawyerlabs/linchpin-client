#!/usr/bin/env python3
"""Exercise the Share recipient route boundary with disposable synthetic state.

Without a key this is loopback-only. A key explicitly opts into a temporary
public HTTPS endpoint on a separate ephemeral node. No real Share is published.
"""

import argparse
from contextlib import ExitStack
import importlib.util
import ipaddress
import os
from pathlib import Path
import subprocess
import tempfile
import time
import urllib.parse

spec = importlib.util.spec_from_file_location('staff_auth_https', Path(__file__).with_name('test-staff-auth-https.py'))
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)
pu, helpers = probe.pu, probe.helpers

ROUTES = (
    ('/s/synthetic-fixture', 200),
    ('/assets/viewer.js', 200),
    ('/app/', 404),
    ('/login', 404),
    ('/internal/v1/admission/check', 404),
    ('/manage/v1/plan', 404),
    ('/api/v1/shares', 404),
)


def public_addresses(host):
    # Use public DNS, not the caller's MagicDNS view. Only globally routable
    # IPv4 addresses count toward an off-tailnet result.
    result = subprocess.run(['dig', '@1.1.1.1', '+short', '+time=3', '+tries=1', host, 'A'],
                            capture_output=True, text=True, timeout=5, check=False)
    for word in result.stdout.split():
        try:
            address = ipaddress.IPv4Address(word)
        except ValueError:
            continue
        if address.is_global:
            yield address


def http_status(origin, path, address=None):
    args = ['curl', '--noproxy', '*', '--silent', '--output', os.devnull, '--write-out', '%{http_code}',
            '--connect-timeout', '5', '--max-time', '10']
    if address:
        args += ['--resolve', f'{urllib.parse.urlsplit(origin).hostname}:443:{address}']
    result = subprocess.run([*args, origin + path], capture_output=True, text=True, timeout=12, check=False)
    return int(result.stdout) if result.returncode == 0 and result.stdout.isdigit() else None


def run(share, key):
    with tempfile.TemporaryDirectory(prefix='share-funnel-') as tmp, ExitStack() as stack:
        root = Path(tmp)
        viewer = root / 'viewer'
        viewer.mkdir()
        (viewer / 'viewer.js').write_text('// synthetic route fixture, not the Share viewer\n')
        (viewer / 'viewer_bg.wasm').write_bytes(b'\x00asm\x01\x00\x00\x00')
        port = pu.tcp_port()
        routes = [(prefix, port) for prefix in ('/s/', '/assets/', '/v1/shares/')]
        front = stack.enter_context(helpers.front(None, routes))
        local = f'http://127.0.0.1:{urllib.parse.urlsplit(front).port}'
        if key:
            ts, host = probe.start_tailnet(stack, root / 'ts', key, prefix='share-rehearsal')
            print('PASS: separate disposable Share node enrolled', flush=True)
            probe.issue_certificate(ts, host, root / 'ts')
            origin = f'https://{host}'
        else:
            origin = 'https://recipient.example.invalid'
        stack.enter_context(pu.started(share, 'serve', '--db', root / 'share.sqlite', '--blobs', root / 'blobs',
                                       '--listen', f'127.0.0.1:{port}', '--public-url', origin, '--viewer-dir', viewer,
                                       env=os.environ))
        pu.wait_for_port(port)
        for path, expected in ROUTES:
            if http_status(local, path) != expected:
                raise RuntimeError(f'loopback Share edge failed for {path}')
        print('PASS: loopback Share edge serves recipient routes and refuses staff, sender and management routes', flush=True)
        if not key:
            return
        try:
            ts('funnel', '--bg', '--yes', local)
            print('PASS: isolated node accepted the Funnel configuration', flush=True)
            deadline = time.monotonic() + 75
            address = None
            saw_public_dns = False
            observed_http = set()
            while time.monotonic() < deadline:
                for candidate in public_addresses(host):
                    saw_public_dns = True
                    status = http_status(origin, '/assets/viewer.js', candidate)
                    if status is not None:
                        observed_http.add(status)
                    if status == 200:
                        address = candidate
                        break
                if address:
                    break
                time.sleep(2)
            if not address:
                if not saw_public_dns:
                    raise RuntimeError('Funnel readiness: no globally routable IPv4 answer from public DNS')
                if not observed_http:
                    raise RuntimeError('Funnel readiness: public DNS resolved, but verified HTTPS did not respond')
                raise RuntimeError(f'Funnel readiness: verified HTTPS returned {sorted(observed_http)}, expected HTTP 200')
            for path, expected in ROUTES:
                if http_status(origin, path, address) != expected:
                    raise RuntimeError(f'public Share edge failed for {path}')
            print('PASS: public DNS and verified HTTPS reach only the synthetic Share recipient surface', flush=True)
        finally:
            ts('funnel', 'reset', check=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--share', type=lambda path: Path(path).resolve(), required=True)
    parser.add_argument('--enable-funnel-key-file', type=lambda path: Path(path).expanduser(),
                        help='explicitly expose the disposable synthetic recipient edge')
    args = parser.parse_args()
    run(args.share, args.enable_funnel_key_file)
