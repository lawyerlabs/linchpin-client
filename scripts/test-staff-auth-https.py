#!/usr/bin/env python3
"""Loopback-only Auth/Linchpin Web sign-in through a generated private CA."""

import argparse
from contextlib import ExitStack
import http.cookiejar
import importlib.util
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request
import uuid

spec = importlib.util.spec_from_file_location('licence_rehearsal', Path(__file__).with_name('test-linchpin-web-licence.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)
pu = helpers.pu


def start_tailnet(stack, directory, key_file, prefix='staff-rehearsal'):
    info = key_file.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o600:
        raise RuntimeError('Tailscale key must be a private regular file owned by the current user')
    directory.mkdir(mode=0o700)
    socket = directory / 'tailscaled.sock'
    stack.enter_context(pu.started('tailscaled', '--tun=userspace-networking', '--port=0', '--state=mem:',
                                    f'--statedir={directory}', f'--socket={socket}', '--no-logs-no-support', env=os.environ))
    for _ in range(100):
        if socket.exists():
            break
        time.sleep(0.05)
    else:
        raise RuntimeError('isolated tailscaled socket did not start')
    cli = ['tailscale', f'--socket={socket}']

    def tailscale(*args, check=True):
        result = subprocess.run([*cli, *args], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=40, check=False)
        if check and result.returncode:
            raise RuntimeError(f'isolated tailscale {args[0]} failed (exit {result.returncode})')
        return result.stdout

    # Clean up even if up reaches the network but fails before full readiness.
    stack.callback(tailscale, 'logout', check=False)
    tailscale('up', f'--auth-key=file:{key_file}', '--accept-dns=false', '--accept-routes=false',
              f'--hostname={prefix}-{uuid.uuid4().hex[:8]}', '--timeout=30s')
    status = json.loads(tailscale('status', '--json'))
    host = status['Self']['DNSName'].rstrip('.')
    if not host.endswith('.ts.net'):
        raise RuntimeError('private HTTPS test requires the test node to have a ts.net name')
    return tailscale, host


def issue_certificate(tailscale, host, directory):
    # Separate certificate issuance from the first client TLS handshake.
    # Both files are confined to the disposable daemon's private directory.
    cert, key = directory / 'probe.crt', directory / 'probe.key'
    try:
        tailscale('cert', f'--cert-file={cert}', f'--key-file={key}', host)
        if not cert.is_file() or not key.is_file():
            raise RuntimeError('Tailscale did not produce the expected certificate files')
    finally:
        cert.unlink(missing_ok=True)
        key.unlink(missing_ok=True)
    print('PASS: Tailscale HTTPS certificate issued', flush=True)


def rehearse(auth, linchpin_web, tailscale_key=None, signed_in_check=None, share_module=None):
    with tempfile.TemporaryDirectory(prefix='staff-auth-https-') as tmp, ExitStack() as stack:
        root = Path(tmp)
        tls, client_tls, ca = pu.tls_contexts(root)
        auth_port, staff_port = pu.tcp_port(), pu.tcp_port()
        routes = [('/app/', staff_port), ('/login', auth_port), ('/native/', auth_port)]
        internal = stack.enter_context(pu.proxy(tls, auth_port))
        if tailscale_key is None:
            origin = stack.enter_context(helpers.front(tls, routes, {'/': auth_port, '/sign-out': auth_port}))
            rp_id = pu.HOST
        else:
            backend = stack.enter_context(helpers.front(None, routes, {'/': auth_port, '/sign-out': auth_port}))
            tailscale, rp_id = start_tailnet(stack, root / 'ts', tailscale_key)
            print('PASS: disposable staff node enrolled', flush=True)
            issue_certificate(tailscale, rp_id, root / 'ts')
            tailscale('serve', '--bg', '--yes', f'http://127.0.0.1:{urllib.parse.urlsplit(backend).port}')
            peer = subprocess.run(['tailscale', 'ping', '--c=1', '--timeout=5s', rp_id], timeout=8,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
            print('Tailnet peer probe: ' + ('reachable' if peer.returncode == 0 else 'no response; HTTPS still required'), flush=True)
            origin = f'https://{rp_id}'
            client_tls = None  # Verify the private edge's public CA chain normally.
        env = dict(os.environ, NO_PROXY=f'{pu.HOST},127.0.0.1')
        env.pop('SSL_CERT_FILE', None)
        env.pop('SSL_CERT_DIR', None)
        mail = root / 'mail'
        mail.mkdir(mode=0o700)
        env['SYNTHETIC_MAIL'] = str(mail)
        stub = root / 'sendmail'
        stub.write_text('#!/bin/sh\nset -eu\numask 077\nfile=$(mktemp "$SYNTHETIC_MAIL/delivery.XXXXXX")\ncat > "$file"\nmv "$file" "$file.ready"\n')
        stub.chmod(0o700)
        state, credential = root / 'auth', root / 'staff.credential'
        email = 'admin@example.invalid'
        pu.run(auth, 'bootstrap', '--data-dir', state, '--admin-email', email, '--admin-name', 'Synthetic Admin')
        issuer = pu.run(auth, 'installation', 'init', '--data-dir', state).decode().split()[-1]
        pu.run(auth, 'admission', 'credential', '--data-dir', state, '--audience', 'linchpin:web:session',
               '--product-installation-id', issuer, '--out', credential)
        auth_config = pu.write_json(root / 'auth.json', {
            'server_address': origin, 'rp_id': rp_id, 'allowed_origins': [origin], 'tls': 'reverse_proxy',
            'bind_address': f'127.0.0.1:{auth_port}', 'data_directory': str(state),
            'email_delivery': {'executable': str(stub)},
        })
        stack.enter_context(pu.started(auth, 'serve', '--config', auth_config, '--admission', env=env))
        pu.wait_for_port(auth_port)
        client = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=client_tls),
                                             urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        with client.open(origin + '/login', timeout=25) as response:
            if response.status != 200:
                raise RuntimeError('staff edge did not serve the login page')
        print('PASS: staff edge HTTPS and login route ready', flush=True)
        pu.login(client, origin, mail, email)
        pu.request(client, origin, '/internal/v1/admission/check', expected=404)
        staff_config = {
            'listen': f'127.0.0.1:{staff_port}', 'auth_origin': internal, 'auth_installation_id': issuer,
            'audience': 'linchpin:web:session', 'service_credential_file': str(credential),
            'expected_hostname': origin.removeprefix('https://'),
        }
        if share_module is not None:
            share_credential = root / 'share.credential'
            pu.run(auth, 'admission', 'credential', '--data-dir', state, '--audience', 'linchpin:share:staff',
                   '--product-installation-id', 'lps_' + 'b' * 32, '--out', share_credential)
            # Review only: no Share sender listener and no publish attempt.
            staff_config['share'] = {'staff_origin': 'http://127.0.0.1:1', 'credential_file': str(share_credential),
                                     'public_origin': 'https://recipient.example.invalid', 'module_dir': str(share_module)}
        for extra, expected in [({}, 503), ({'auth_ca_file': str(ca)}, 200)]:
            config = pu.write_json(root / 'staff.json', staff_config | extra)
            with pu.started(linchpin_web, '--config', config, env=env):
                pu.wait_for_port(staff_port)
                pu.request(client, origin, '/app/', expected=expected)
                if expected == 200:
                    if signed_in_check is not None:
                        signed_in_check(client, origin, ca)
                    signed_in, _ = pu.request(client, origin, '/')
                    csrf = re.search(rb'data-csrf="([^"]+)"', signed_in)
                    if csrf is None:
                        raise RuntimeError('missing sign-out CSRF proof')
                    pu.request(client, origin, '/sign-out', {}, csrf=csrf[1].decode())
                    pu.request(client, origin, '/app/', expected=401)
        edge = 'private Tailscale Serve' if tailscale_key else 'loopback'
        print(f'PASS: synthetic sign-in via {edge} reaches Linchpin Web only with the configured private Auth CA')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--auth', type=lambda path: Path(path).resolve(), required=True)
    parser.add_argument('--linchpin-web', type=lambda path: Path(path).resolve(), required=True)
    parser.add_argument('--tailscale-key-file', type=lambda path: Path(path).expanduser(),
                        help='opt in to private Serve with a separate ephemeral node; requires a connected tailnet peer')
    args = parser.parse_args()
    rehearse(args.auth, args.linchpin_web, args.tailscale_key_file)
