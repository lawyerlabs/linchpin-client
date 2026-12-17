#!/usr/bin/env python3
"""Boot an offline Compose fixture from authority-verified synthetic v2 digests.

No registry pulls or pushes. The signed GHCR references describe image content;
for this rehearsal only, Docker resolves that exact manifest digest under a
unique local repository name. This is not the installer's registry adapter.
"""

import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import uuid

from rehearse_offline import BASE, ROOT, build_binaries, run, smoke

ROLES = ('linchpin-web', 'auth', 'share', 'init', 'backup', 'tailscale')
BINARIES = {'linchpin-web': 'linchpin-web', 'auth': 'auth-server', 'share': 'share-server'}
SERVICES = {'linchpin-web': 'linchpin-web', 'auth': 'auth', 'share': 'share',
            'staff-namespace': 'tailscale', 'recipient-namespace': 'tailscale'}


@dataclass(frozen=True)
class Image:
    manifest_digest: str
    local_reference: str
    engine_id: str


def output(*command, **kwargs):
    return run(*command, capture_output=True, text=True, **kwargs).stdout


def image_description(reference):
    result = json.loads(output('docker', 'image', 'inspect', reference))
    if len(result) != 1:
        raise RuntimeError('expected exactly one local image')
    return result[0]


def build_image(root, prefix, role, target, tags):
    context = root / role
    context.mkdir()
    repository = f'localhost/{prefix}/{role}'
    tag = f'{repository}:fixture'
    tags.append(tag)
    binary = BINARIES.get(role)
    dockerfile = f'FROM {BASE}\nLABEL org.linchpin.rehearsal.role="{role}"\n'
    if binary:
        shutil.copy2(target / 'debug' / binary, context / binary)
        dockerfile += f'COPY {binary} /usr/local/bin/{binary}\nENTRYPOINT ["/usr/local/bin/{binary}"]\n'
    elif role != 'tailscale':
        # Signed for complete role coverage, but deliberately cannot start.
        dockerfile += 'ENTRYPOINT ["/__fixture_role_has_no_runtime__"]\n'
    (context / 'Dockerfile').write_text(dockerfile, encoding='ascii')
    metadata = root / f'{role}-build.json'
    run('docker', 'build', '--pull=false', '--network=none', '--provenance=false', '--sbom=false',
        '--metadata-file', metadata, '-t', tag, context, timeout=120)
    digest = json.loads(metadata.read_text())['containerimage.digest']
    if not re.fullmatch(r'sha256:[0-9a-f]{64}', digest):
        raise RuntimeError(f'{role}: builder did not report a manifest digest')
    reference = f'{repository}@{digest}'
    tagged = image_description(tag)
    if reference not in tagged['RepoDigests'] or image_description(reference)['Id'] != tagged['Id']:
        raise RuntimeError(f'{role}: engine cannot resolve the exact built manifest digest')
    return Image(digest, reference, tagged['Id'])


def existing_candidate(reference):
    if not re.fullmatch(r'localhost/[a-z0-9][a-z0-9/._-]*@sha256:[0-9a-f]{64}', reference):
        raise ValueError('candidate must use a locally loaded localhost repository digest')
    actual = image_description(reference)
    if reference not in actual['RepoDigests']:
        raise ValueError('candidate digest is not registered in the local image store')
    return Image(reference.rsplit('@', 1)[1], reference, actual['Id'])


def authority_verify(directory, rows):
    directory.mkdir(mode=0o700)
    (directory / 'image-input.json').write_text(json.dumps(rows), encoding='ascii')
    env = dict(os.environ, LINCHPIN_SYNTHETIC_BOOT_DIR=str(directory), GOPROXY='off', GOTOOLCHAIN='local')
    run('go', 'test', '-mod=readonly', '-tags', 'firm_boot_rehearsal', './cmd/licensing',
        '-run', '^TestSyntheticFirmBootManifest$', '-count=1',
        cwd=ROOT / 'ee/services/licensing', env=env, timeout=85)
    return json.loads((directory / 'verified-images.json').read_text())


def signed_reference(role, digest):
    return f'ghcr.io/lawyerlabs/linchpin/{role}@{digest}'


def bind_verified_images(rows, local_images):
    if tuple(row['role'] for row in rows) != ROLES:
        raise ValueError('verified role list is not the fixed v2 role set')
    bound = {}
    for row in rows:
        role = row['role']
        local = local_images[role]
        if row['reference'] != signed_reference(role, local.manifest_digest):
            raise ValueError(f'{role}: signed digest does not identify the local image')
        actual = image_description(local.local_reference)
        if actual['Id'] != local.engine_id or local.local_reference not in actual['RepoDigests']:
            raise ValueError(f'{role}: digest now resolves to a different image')
        bound[role] = local
    return bound


def audit_compose(bound, compose, env, *, running, candidates=False):
    exits = {'init': '3', 'backup': '0'} if candidates else {}
    services = SERVICES | {role: role for role in exits}
    config = json.loads(output(*compose, 'config', '--format', 'json', env=env, timeout=15))
    if set(config['services']) != set(services):
        raise RuntimeError('Compose service set differs from the rehearsal role map')
    for service, role in services.items():
        actual, expected = config['services'][service], bound[role]
        if actual.get('image') != expected.local_reference or actual.get('pull_policy') != 'never':
            raise RuntimeError(f'{service}: Compose did not select the verified digest')
        if actual.get('ports') or actual.get('build') or actual.get('privileged'):
            raise RuntimeError(f'{service}: rehearsal may not publish ports, build, or add privileges')
        # Compose translates service: namespace names only when starting containers.
        expected_network = 'none' if service.endswith('-namespace') or service in exits else 'service:staff-namespace'
        if actual.get('network_mode') != expected_network:
            raise RuntimeError(f'{service}: rehearsal must remain isolated from the network')
        if running:
            container = output(*compose, 'ps', '-a', '-q', service, env=env, timeout=10).strip()
            if not container or '\n' in container:
                raise RuntimeError(f'{service}: expected one rehearsal container')
            if service in exits:
                if output('docker', 'wait', container, timeout=35).strip() != exits[service]:
                    raise RuntimeError(f'{service}: unexpected fixture exit status')
            expected_state = f'{expected.engine_id} {str(service not in exits).lower()}'
            actual_state = output('docker', 'inspect', '--type=container', '--format',
                                  '{{.Image}} {{.State.Running}}', container, timeout=10).strip()
            if actual_state != expected_state:
                raise RuntimeError(f'{service}: container state or image does not match the verified digest')
            if candidates and service.endswith('-namespace'):
                children = {'tailscaled'} if service == 'staff-namespace' else {'tailscaled', 'recipient-relay'}
                deadline = time.monotonic() + 12
                while time.monotonic() < deadline:
                    if children.issubset(output('docker', 'top', container, '-eo', 'pid,comm', timeout=5).split()):
                        break
                    time.sleep(0.25)
                else:
                    raise RuntimeError(f'{service}: expected offline edge children did not start')
    if running and candidates:
        print('PASS: seven containers matched signed digests; both edge daemons ran, init refused readiness (3), backup fixture passed (0)', flush=True)
    elif running:
        print('PASS: all five running containers match the signed manifest through their local digest references', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--candidate-role-images', nargs=3, metavar=('EDGE', 'INIT', 'BACKUP'),
                        help='trusted, local digest refs for an offline edge, init preflight and backup fixture')
    args = parser.parse_args()
    candidates = bool(args.candidate_role_images)
    supplied = dict(zip(('tailscale', 'init', 'backup'), map(existing_candidate, args.candidate_role_images))) if candidates else {}
    target = build_binaries()
    prefix = 'firm326-signed-' + uuid.uuid4().hex
    tags = []
    try:
        with tempfile.TemporaryDirectory(prefix=prefix + '-') as tmp:
            root = Path(tmp)
            local = {role: supplied[role] if role in supplied else build_image(root, prefix, role, target, tags) for role in ROLES}
            rows = [{'role': role, 'reference': signed_reference(role, local[role].manifest_digest)} for role in ROLES]
            verified = authority_verify(root / 'verified', rows)
            bound = bind_verified_images(verified, local)

            # Even a valid synthetic signature must not permit a different
            # artifact from the one supplied to this offline rehearsal.
            wrong = [dict(row) for row in rows]
            wrong[0]['reference'] = signed_reference('linchpin-web', local['auth'].manifest_digest)
            signed_substitution = authority_verify(root / 'wrong-image', wrong)
            try:
                bind_verified_images(signed_substitution, local)
            except ValueError as error:
                if 'signed digest does not identify' not in str(error):
                    raise
            else:
                raise RuntimeError('a different signed image was accepted for the local role')
            print('PASS: authority rejects signed-data tampering; offline binding rejects a valid signature over the wrong image', flush=True)

            share = root / 'share-state'
            share.mkdir()
            extra = None
            override = 'compose.signed-rehearsal.yaml'
            if candidates:
                staff_mode, recipient_mode = root / 'staff-mode', root / 'recipient-mode'
                staff_mode.write_text('staff\n', encoding='ascii')
                recipient_mode.write_text('recipient\nhttp://10.2.0.4:8082\n', encoding='ascii')
                staff_mode.chmod(0o444)
                recipient_mode.chmod(0o444)
                extra = {'REHEARSAL_STAFF_MODE': str(staff_mode), 'REHEARSAL_RECIPIENT_MODE': str(recipient_mode),
                         'REHEARSAL_INIT': bound['init'].local_reference, 'REHEARSAL_BACKUP': bound['backup'].local_reference}
                override = 'compose.candidate-rehearsal.yaml'
            smoke(root, prefix, [bound[role].local_reference for role in ('auth', 'linchpin-web', 'share')], share,
                  namespace_image=bound['tailscale'].local_reference, override=Path(__file__).with_name(override),
                  audit=lambda compose, env, *, running: audit_compose(bound, compose, env, running=running, candidates=candidates),
                  compose_env=extra, probe_service='linchpin-web' if candidates else 'staff-namespace')
    finally:
        for tag in tags:
            run('docker', 'image', 'rm', tag, check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)


if __name__ == '__main__':
    main()
