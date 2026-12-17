#!/usr/bin/env python3
"""Disposable, offline image and Share state rehearsal; not an installer test.

Builds the three binaries from this checkout before copying them into fresh local
images. Requires the pinned Ubuntu base already cached and Docker BuildKit.
All containers have no network; only this run's uniquely tagged images are removed.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[2]
BASE = 'ubuntu@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd'
PACKAGES = ('linchpin-auth-server', 'linchpin-web', 'linchpin-share-server')
BINARIES = ('auth-server', 'linchpin-web', 'share-server')


def run(*args, check=True, timeout=180, **kwargs):
    return subprocess.run([str(x) for x in args], check=check, timeout=timeout, **kwargs)


def smoke(root, project, tags, share_state, *, namespace_image=BASE, override=None, audit=None,
          compose_env=None, probe_service='staff-namespace', audit_auth=None, audit_replacement=None):
    config = root / 'fixture'
    config.mkdir(mode=0o700)
    auth_state = root / 'auth-state'
    auth_state.mkdir(mode=0o700)
    origin = 'https://staff.example.invalid'
    user = f'{os.getuid()}:{os.getgid()}'
    with_state = ['--pull=never', '--network', 'none', '--user', user,
                  '-v', f'{auth_state}:/state', '-v', f'{config}:/fixture', tags[0]]

    def auth_command(*args, **kwargs):
        if audit_auth is None:
            return run('docker', 'run', '--rm', *with_state, *args, **kwargs)
        container = run('docker', 'create', *with_state, *args, capture_output=True, text=True).stdout.strip()
        try:
            audit_auth(container)
            return run('docker', 'start', '-a', container, **kwargs)
        finally:
            run('docker', 'rm', '-f', container, stdout=subprocess.DEVNULL)

    auth_command('bootstrap', '--data-dir', '/state', '--admin-email', 'admin@example.invalid',
        '--admin-name', 'Synthetic Admin', stdout=subprocess.DEVNULL)
    issuer = auth_command('installation', 'init', '--data-dir', '/state',
                 capture_output=True, text=True).stdout.split()[-1]
    auth_command('admission', 'credential', '--data-dir', '/state', '--audience',
        'linchpin:web:session', '--product-installation-id', issuer, '--out', '/fixture/linchpin-web.credential',
        capture_output=True)
    # Disposable synthetic trust material stays in the private temporary fixture.
    # Suppress OpenSSL output (including command diagnostics and key progress).
    def openssl(*args):
        run('openssl', *args, cwd=config, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    for name in ('ca', 'wrong-ca'):
        openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1',
                '-subj', '/CN=Synthetic rehearsal ' + name, '-addext', 'basicConstraints=critical,CA:TRUE',
                '-keyout', name + '.key', '-out', name + '.pem')
    openssl('req', '-new', '-newkey', 'rsa:2048', '-nodes', '-subj', '/CN=localhost',
            '-keyout', 'server.key', '-out', 'server.csr')
    (config / 'server.ext').write_text('subjectAltName=IP:127.0.0.1,DNS:localhost\nextendedKeyUsage=serverAuth\n', encoding='ascii')
    openssl('x509', '-req', '-in', 'server.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key',
            '-CAcreateserial', '-days', '1', '-extfile', 'server.ext', '-out', 'server.pem')
    auth = {'server_address': origin, 'rp_id': 'staff.example.invalid', 'allowed_origins': [origin],
            'tls': 'private_firm', 'private_tls': {'certificate': '/fixture/server.pem', 'ca': '/fixture/ca.pem', 'key': '/fixture/server.key'},
            'bind_address': '127.0.0.1:8080', 'staff_bind_address': '127.0.0.1:8083',
            'data_directory': '/state', 'email_delivery': {'executable': '/bin/true'}}
    staff = {'listen': '127.0.0.1:7000', 'auth_origin': 'https://127.0.0.1:8080',
             'auth_ca_file': '/fixture/ca.pem', 'auth_installation_id': issuer, 'audience': 'linchpin:web:session',
             'service_credential_file': '/fixture/linchpin-web.credential', 'expected_hostname': 'staff.example.invalid'}
    viewer = root / 'viewer'
    viewer.mkdir()
    # Serve-only stand-ins: the rehearsal does not run the browser viewer.
    (viewer / 'viewer.js').write_text('// synthetic route fixture\n', encoding='utf-8')
    (viewer / 'viewer_bg.wasm').write_bytes(b'\x00asm\x01\x00\x00\x00')
    def write_config(name, settings):
        (config / f'{name}.json').write_text(json.dumps(settings), encoding='utf-8')

    write_config('auth', auth)
    write_config('linchpin-web', staff)
    auth_command('check-config', '--config', '/fixture/auth.json', stdout=subprocess.DEVNULL)
    write_config('auth', dict(auth, private_tls=dict(auth['private_tls'], ca='/fixture/wrong-ca.pem')))
    bad_preflight = auth_command('check-config', '--config', '/fixture/auth.json', check=False, capture_output=True)
    if bad_preflight.returncode != 1:
        raise RuntimeError('Auth configuration preflight did not reject the wrong CA')
    write_config('auth', auth)
    env = dict(os.environ, REHEARSAL_USER=user, REHEARSAL_BASE=namespace_image, REHEARSAL_AUTH=tags[0], REHEARSAL_STAFF=tags[1],
               REHEARSAL_SHARE=tags[2], REHEARSAL_CONFIG=str(config),
               REHEARSAL_AUTH_STATE=str(auth_state), REHEARSAL_SHARE_STATE=str(share_state),
               REHEARSAL_VIEWER=str(viewer))
    if compose_env:
        env.update(compose_env)
    compose = ['docker', 'compose', '--env-file', os.devnull, '-p', project, '-f',
               Path(__file__).with_name('compose.rehearsal.yaml')]
    if override is not None:
        compose.extend(['-f', override])
    if audit is not None:
        audit(compose, env, running=False)
    # Probe inside the loopback-only namespace; no test listener is published.
    def status(port, path, allowed, method='GET', cookie=''):
        script = ('exec 3<>"/dev/tcp/127.0.0.1/$1"; '
                  'printf "%s %s HTTP/1.1\\r\\nHost: staff.example.invalid\\r\\nCookie: %s\\r\\nContent-Length: 0\\r\\nConnection: close\\r\\n\\r\\n" "$3" "$2" "$4" >&3; '
                  'IFS=" " read -r version status rest <&3 && printf "%s" "$status"')
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            result = run(*compose, 'exec', '-T', probe_service, 'bash', '-ec', script, '--', port, path, method, cookie,
                         env=env, capture_output=True, text=True, check=False, timeout=5)
            if result.returncode == 0:
                if result.stdout not in allowed:
                    raise RuntimeError(f'{port}{path}: unexpected HTTP {result.stdout}')
                return
            time.sleep(0.25)
        raise RuntimeError(f'{port}{path}: listener did not become ready')

    try:
        run(*compose, 'up', '-d', '--pull', 'never', '--no-build', env=env, timeout=40)
        if audit is not None:
            audit(compose, env, running=True)
        status(7000, '/health', {'200'})
        status(7000, '/app/', {'401'})
        status(8083, '/login', {'200'})
        status(8083, '/internal/v1/session/delegate', {'404'}, method='POST')
        status(8083, '/internal/v1/admission/check', {'404'}, method='POST')
        status(8081, '/api/v1/shares', {'401'})
        status(8082, '/api/v1/shares', {'404'})
        status(8082, '/api/v1/devices/enrol', {'404'}, method='POST')
        status(8082, '/assets/viewer.js', {'200'})
        status(8082, '/', {'404'})
        # A syntactically valid but unknown session forces linchpin-web to call Auth.
        # A 401 means Auth rejected it over the trusted TLS connection; a 503
        # below proves that the unrelated CA cannot validate that connection.
        cookie = '__Host-auth-session=' + 'a' * 64
        status(7000, '/app/', {'401'}, cookie=cookie)
        print('PASS: isolated staff, private Auth TLS and recipient-only Share routes checked', flush=True)

        # Rehearse a stopped/failed linchpin-web replacement without touching Auth
        # or Share state, then restore the previously working configuration.
        def replace_staff():
            run(*compose, 'up', '-d', '--pull', 'never', '--no-build', '--no-deps', '--force-recreate', 'linchpin-web', env=env, timeout=25)
            if audit_replacement is not None:
                audit_replacement(compose, env)

        write_config('linchpin-web', dict(staff, auth_ca_file='/fixture/wrong-ca.pem'))
        replace_staff()
        status(7000, '/health', {'200'})
        status(7000, '/app/', {'503'}, cookie=cookie)
        write_config('linchpin-web', staff)
        replace_staff()
        status(7000, '/health', {'200'})
        status(7000, '/app/', {'401'}, cookie=cookie)
        print('PASS: linchpin-web rejects wrong Auth trust and recovers with the synthetic CA', flush=True)

        write_config('linchpin-web', dict(staff, auth_origin='http://127.0.0.1:8080'))
        replace_staff()
        failed = run(*compose, 'wait', 'linchpin-web', env=env, check=False, timeout=10)
        if failed.returncode != 1:
            raise RuntimeError(f'bad candidate did not report the expected startup failure: {failed.returncode}')
        write_config('linchpin-web', staff)
        replace_staff()
        status(7000, '/health', {'200'})
        status(8083, '/login', {'200'})
        status(8082, '/assets/viewer.js', {'200'})
        if audit is not None:
            audit(compose, env, running=True)
        print('PASS: rejected linchpin-web replacement; previous configuration restored and rechecked', flush=True)
    finally:
        run(*compose, 'down', '--timeout', '2', env=env, timeout=30)


def build_binaries():
    # Never pull a base, and do not use a pre-existing mutable product image.
    run('docker', 'image', 'inspect', BASE, stdout=subprocess.DEVNULL)
    cargo = [ROOT / 'scripts/cargo-local.sh', 'build', '--offline', '--locked']
    for package in PACKAGES:
        cargo += ['-p', package]
    run(*cargo, cwd=ROOT)
    # cargo-local.sh respects explicit CARGO_TARGET_DIR; otherwise it uses this cache.
    target = Path(os.environ.get('CARGO_TARGET_DIR', Path(os.environ.get('XDG_CACHE_HOME', Path.home() / '.cache')) / 'linchpin-apps/target'))
    return target if target.is_absolute() else ROOT / target


def main():
    target = build_binaries()
    tags = []
    prefix = 'firm342-rehearsal-' + uuid.uuid4().hex
    try:
        with tempfile.TemporaryDirectory(prefix=prefix + '-') as tmp:
            root = Path(tmp)
            for binary in BINARIES:
                context = root / binary
                context.mkdir()
                shutil.copy2(target / 'debug' / binary, context / binary)
                (context / 'Dockerfile').write_text(f'FROM {BASE}\nCOPY {binary} /usr/local/bin/{binary}\nENTRYPOINT ["/usr/local/bin/{binary}"]\n')
                tag = f'{prefix}-{binary}:local'
                tags.append(tag)
                run('docker', 'build', '--network', 'none', '--pull=false', '-t', tag, context, timeout=120)
            print('PASS: local Auth, linchpin-web and Share images built from this checkout', flush=True)
            state = root / 'state'
            state.mkdir()
            image = tags[2]
            def admin(*args, check=True, source=state):
                return run('docker', 'run', '--rm', '--pull=never', '--network', 'none', '--user',
                           f'{os.getuid()}:{os.getgid()}', '--mount', f'type=bind,src={source},dst=/state',
                           image, 'admin', '--db', '/state/share.sqlite', *args,
                           check=check, capture_output=True, text=True, timeout=30)
            admin('sender', 'add', '--name', 'Synthetic rehearsal sender', '--email', 'sender@example.invalid')
            assert 'Synthetic rehearsal sender' in admin('sender', 'list').stdout
            # All processes are stopped before snapshot; no live SQLite/WAL copy.
            backup = root / 'backup'
            shutil.copytree(state, backup)
            admin('sender', 'add', '--name', 'Synthetic post-snapshot sender', '--email', 'later@example.invalid')
            assert 'Synthetic post-snapshot sender' in admin('sender', 'list').stdout
            # Deliberately invalid CLI candidate; this tests the rehearsal's fallback,
            # not an installer upgrade, image health gate, or schema migration.
            candidate = admin('not-a-command', check=False)
            assert candidate.returncode != 0, 'invalid candidate unexpectedly succeeded'
            scratch = root / 'restored'
            shutil.copytree(backup, scratch)
            restored = admin('sender', 'list', source=scratch).stdout
            assert 'Synthetic rehearsal sender' in restored
            assert 'Synthetic post-snapshot sender' not in restored
            print('PASS: stopped synthetic Share snapshot verified in an isolated scratch copy', flush=True)
            smoke(root, prefix, tags, scratch)
    finally:
        for tag in tags:
            run('docker', 'image', 'rm', tag, check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)


if __name__ == '__main__':
    main()
