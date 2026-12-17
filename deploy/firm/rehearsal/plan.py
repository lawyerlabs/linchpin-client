"""Inert synthetic fixture plan. Never starts containers or verifies signatures."""

import copy
import json
from pathlib import Path

FIXTURE = (Path(__file__).resolve().parents[3] /
           'linchpin/contracts/firm-apps/fixtures/release-v2-envelope.json')


def fixture_images():
    # This is an exact-vector guard, not signature verification.
    return json.loads(FIXTURE.read_text())['manifest']['images']


def _service(role, *, namespace, command, mounts=(), health='unavailable'):
    return {
        'role': role,
        'image': next(image['reference'] for image in fixture_images() if image['role'] == role),
        'namespace': namespace,
        'command': list(command),
        'mounts': list(mounts),
        'health': health,
        'pull_policy': 'never',
    }


def make_plan(images):
    """Accept only the exact public synthetic vector, not release references.

    `images` is an ordered list of {role, reference}. The caller must obtain it
    from the Rust fixture verifier; this comparison is not signature verification.
    Even a correct list never makes this draft ready or executable.
    """
    if images != fixture_images():
        raise ValueError('not the exact synthetic signed-role vector')
    return {
        'kind': 'inert-synthetic-fixture-plan-v1',
        'signature_status': 'not-verified-by-planner',
        'ready': False,
        'host_published_ports': [],
        'bindings': {
            'auth-private': '127.0.0.1:8080',
            'auth-staff': '127.0.0.1:8083',
            'linchpin-web': '127.0.0.1:7000',
            'share-sender': '127.0.0.1:8081',
            'share-recipient': '172.30.0.2:8082',
            'recipient-relay': '127.0.0.1:8084',
        },
        'network': {
            'staff-namespace': ['auth', 'linchpin-web', 'share', 'tailscale-staff'],
            'recipient-namespace': ['tailscale-recipient'],
            'recipient-only-bridge': {'share': '172.30.0.2', 'tailscale-recipient': '172.30.0.3'},
            'note': 'Proposed isolation only; no network is created or qualified.',
        },
        'fixture_configuration': {
            'auth': {
                'server_address': 'https://staff.example.invalid',
                'rp_id': 'staff.example.invalid',
                'allowed_origins': ['https://staff.example.invalid'],
                'tls': 'private_firm',
                'private_tls': {'certificate': '/fixture/server.pem', 'key': '/fixture/server.key'},
                'bind_address': '127.0.0.1:8080',
                'staff_bind_address': '127.0.0.1:8083',
                'data_directory': '/state',
                'email_delivery': {'executable': '/bin/true'},
            },
            'linchpin-web': {
                'listen': '127.0.0.1:7000',
                'auth_origin': 'https://127.0.0.1:8080',
                'auth_ca_file': '/fixture/ca.pem',
                'auth_installation_id': 'GENERATED_SYNTHETIC_INSTALLATION_ID',
                'audience': 'linchpin:web:session',
                'service_credential_file': '/fixture/linchpin-web.credential',
                'expected_hostname': 'staff.example.invalid',
            },
        },
        'services': {
            'linchpin-web': _service('linchpin-web', namespace='staff', command=['--config', '/fixture/linchpin-web.json'], mounts=['fixture/config:/fixture:ro'], health='HTTP /health on 127.0.0.1:7000 only; not stack readiness'),
            'auth': _service('auth', namespace='staff', command=['serve', '--config', '/fixture/auth.json', '--admission'], mounts=['fixture/config:/fixture:ro', 'fixture/auth:/state:rw']),
            'share': _service('share', namespace='staff', command=['serve', '--db', '/state/share.sqlite', '--blobs', '/state/blobs', '--listen', '127.0.0.1:8081', '--recipient-listen', '172.30.0.2:8082', '--public-url', 'https://recipient.example.invalid', '--viewer-dir', '/opt/linchpin/share-viewer'], mounts=['fixture/share:/state:rw']),
            'init': _service('init', namespace='none', command=[], mounts=['fixture/data:/var/lib/linchpin:rw']),
            'backup': _service('backup', namespace='none', command=[], mounts=['fixture/data:/source:ro', 'fixture/backup:/backup:rw']),
            'tailscale-staff': _service('tailscale', namespace='staff', command=[], mounts=['fixture/tailscale-staff:/var/lib/tailscale:rw']),
            'tailscale-recipient': _service('tailscale', namespace='recipient', command=[], mounts=['fixture/tailscale-recipient:/var/lib/tailscale:rw']),
        },
        'recipient_edge': {
            'loopback_relay_command': ['--upstream', 'http://172.30.0.2:8082', '--port', '8084'],
            'status': 'unavailable: relay is not integrated into the signed tailscale image',
        },
        'blockers': [
            'fixture provisioning and isolated bridge not implemented',
            'signed edge and loopback relay not integrated',
            'init completion and verified backup health unavailable',
            'service and end-to-end readiness not qualified',
        ],
    }


def compose_draft(images):
    """Render only image mapping; deliberately omits executable stack configuration."""
    draft = make_plan(images)
    return {'services': {
        name: {'image': service['image'], 'pull_policy': 'never'}
        for name, service in draft['services'].items()
    }}


def require_ready(draft):
    """Fail closed: a config-only draft has no verified execution or probes."""
    missing = [name for name, service in draft['services'].items()
               if not service['command'] or service['health'] == 'unavailable']
    if missing or draft['blockers'] or not draft['ready']:
        raise ValueError('NON-READY: missing executable roles or probes: ' + ', '.join(missing))


def validate(rendered, images):
    """Reject any change to the complete fixed draft, including service ordering."""
    expected = make_plan(images)
    # Mapping equality ignores key order, so compare the explicit service order too.
    if (not isinstance(rendered, dict)
            or list(rendered.get('services', {})) != list(expected['services'])
            or rendered != expected):
        raise ValueError('rendered plan drift')


def fixture_plan():
    """Return a detached draft; this does not establish authenticity."""
    return copy.deepcopy(make_plan(fixture_images()))


if __name__ == '__main__':
    print(json.dumps(fixture_plan(), indent=2))
