#!/usr/bin/env python3
"""Disposable signed-image rehearsal. Synthetic key and prebuilt local images only."""

import argparse
from contextlib import ExitStack
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import uuid

from local_oci import ROLES, measure_catalogue

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
IMAGE_ID = re.compile(r'sha256:[0-9a-f]{64}\Z')
MARKER = 'LINCHPIN_VERIFIED_REHEARSAL_REFS='


def read_local_ids(catalogue_file):
    with catalogue_file.open('rb') as file:
        text = file.read(4097)
    if len(text) > 4096:
        raise ValueError('local build catalogue too large')
    ids = {}
    for line in text.decode('ascii').splitlines():
        role, _disposable_tag, identity = line.split('\t')
        if role not in ROLES or role in ids or not IMAGE_ID.fullmatch(identity):
            raise ValueError('bad local build catalogue')
        ids[role] = identity
    if set(ids) != set(ROLES) or len(set(ids.values())) != len(ROLES):
        raise ValueError('six distinct locally recorded image IDs required')
    return ids


def verify_output(stdout, measured):
    markers = [line.removeprefix(MARKER) for line in stdout.splitlines() if line.startswith(MARKER)]
    if len(markers) != 1 or json.loads(markers[0]) != measured:
        raise ValueError('verified release does not match local OCI measurements')


def capture(*args, **kwargs):
    return subprocess.run(args, check=True, capture_output=True, timeout=180, **kwargs)


def selected_manifest(identity):
    raw = capture('docker', 'image', 'inspect', '--platform', 'linux/amd64', identity).stdout
    (image,) = json.loads(raw)
    selected = image['Id']
    if not IMAGE_ID.fullmatch(selected) or image['Descriptor']['digest'] != selected:
        raise ValueError('cannot bind local image ID to a selected manifest')
    return selected


def attest(ids, archives, sandbox):
    manifests = {role: selected_manifest(identity) for role, identity in ids.items()}
    with ExitStack() as stack:
        files = {role: stack.enter_context((archives / f'{role}.tar').open('rb')) for role in ROLES}
        measured, verified = measure_catalogue(files, manifests)
    if verified != manifests:
        raise ValueError('local catalogue differs from measured OCI manifests')
    signer = HERE / 'sign-local-fixture/main.go'
    signed = capture('go', 'run', str(signer), input=json.dumps(measured).encode(), cwd=ROOT).stdout
    envelope = sandbox / 'synthetic-release.json'
    with envelope.open('xb') as file:
        file.write(signed)
    env = dict(os.environ, LINCHPIN_REHEARSAL_ENVELOPE=str(envelope))
    result = capture(str(ROOT / 'scripts/cargo-local.sh'), 'test', '-p', 'linchpin-firm-setup', '--features',
                     'compose-rehearsal', '--offline', '--locked', 'verify_supplied_local_rehearsal_envelope',
                     '--', '--nocapture', cwd=ROOT, env=env)
    verify_output(result.stdout.decode(), measured)
    # Check every exact local ID again before allowing any container operations.
    if any(selected_manifest(ids[role]) != manifest for role, manifest in verified.items()):
        raise ValueError('daemon manifest binding changed')
    print('PASS: verified synthetic signature bound six actual local OCI manifests to immutable local image IDs', flush=True)
    for item in measured:
        print(f"  {item['role']}: {item['reference'].rsplit('@', 1)[1]}", flush=True)
    return verified


def check_container(container, identity, manifest):
    raw = capture('docker', 'inspect', '--type=container', container).stdout
    (actual,) = json.loads(raw)
    if (actual['Image'] != identity or actual['ImageManifestDescriptor']['digest'] != manifest
            or actual['HostConfig']['Privileged'] or actual['HostConfig']['PortBindings']):
        raise RuntimeError('container image, privileges, or port bindings differ from the rehearsal plan')


def offline_services(sandbox, ids, manifests):
    script = ROOT / 'deploy/firm-stack/rehearse_offline.py'
    spec = importlib.util.spec_from_file_location('offline_firm_rehearsal', script)
    if spec is None or spec.loader is None:
        raise RuntimeError('cannot load offline rehearsal')
    offline = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(offline)
    scratch = sandbox / 'services'
    scratch.mkdir(mode=0o700)
    share_state = scratch / 'share-state'
    share_state.mkdir(mode=0o700)
    helper_id = capture('docker', 'image', 'inspect', '--format', '{{.Id}}', offline.BASE).stdout.decode().strip()
    expected = {role: (ids[role], manifests[role]) for role in ('auth', 'linchpin-web', 'share')}
    expected['staff-namespace'] = (helper_id, selected_manifest(helper_id))

    def audit_service(compose, env, role, *, include_stopped=False):
        flags = ('-a', '-q') if include_stopped else ('-q',)
        container = capture(*compose, 'ps', *flags, role, env=env).stdout.decode().strip()
        if not re.fullmatch(r'[0-9a-f]{64}', container):
            raise RuntimeError(f'{role}: expected one rehearsal container')
        check_container(container, *expected[role])

    def audit(compose, env, *, running):
        config = json.loads(capture(*compose, 'config', '--format', 'json', env=env).stdout)
        if set(config['services']) != set(expected):
            raise RuntimeError('unexpected rehearsal Compose service set')
        for role, (identity, _) in expected.items():
            service = config['services'][role]
            helper = role == 'staff-namespace'
            if (service.get('image') != (offline.BASE if helper else identity)
                    or service.get('pull_policy') != 'never'
                    or service.get('network_mode') != ('none' if helper else 'service:staff-namespace')
                    or service.get('ports') or service.get('build') or service.get('privileged')):
                raise RuntimeError(f'{role}: unexpected Compose image or isolation settings')
            if running:
                audit_service(compose, env, role)

    offline.smoke(scratch, 'firm-signed-local-' + uuid.uuid4().hex,
                  [ids[role] for role in ('auth', 'linchpin-web', 'share')], share_state,
                  audit=audit, audit_auth=lambda container: check_container(container, *expected['auth']),
                  audit_replacement=lambda compose, env: audit_service(compose, env, 'linchpin-web', include_stopped=True))
    return offline.BASE


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--local-builds', type=Path, required=True, help='private fixture directory with images.tsv and archives/')
    args = parser.parse_args()
    # The chosen manifest is always linux/amd64, including on multi-platform daemons.
    os.environ['DOCKER_DEFAULT_PLATFORM'] = 'linux/amd64'
    for name in tuple(os.environ):
        if name.startswith('COMPOSE_'):
            os.environ.pop(name)
    ids = read_local_ids(args.local_builds / 'images.tsv')
    with tempfile.TemporaryDirectory(prefix='firm-signed-local-') as location:
        sandbox = Path(location)
        manifests = attest(ids, args.local_builds / 'archives', sandbox)
        for role in ('init', 'backup'):
            subprocess.run([sys.executable, str(HERE / 'fixture_roles/launcher.py'), f'--run-{role}', ids[role]], check=True, timeout=90)
        helper = offline_services(sandbox, ids, manifests)
        subprocess.run([sys.executable, str(HERE / 'edge_boundary.py'), '--helper-image', helper,
                        '--edge-image', ids['tailscale'], '--share-image', ids['share']], check=True, timeout=160)
    print('PASS: signed local container rehearsal; NOT Windows, Serve/Funnel, live backup, or deployment qualification', flush=True)


if __name__ == '__main__':
    try:
        main()
    except subprocess.CalledProcessError as error:
        print(f'Signed local rehearsal failed: a required command exited {error.returncode}', file=sys.stderr)
        if error.stderr:
            message = error.stderr.decode(errors='replace') if isinstance(error.stderr, bytes) else error.stderr
            print(message[-4000:], file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, RuntimeError, KeyError, subprocess.TimeoutExpired) as error:
        print(f'Signed local rehearsal failed: {error}', file=sys.stderr)
        sys.exit(1)
