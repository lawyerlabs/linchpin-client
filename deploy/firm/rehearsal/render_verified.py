"""Test-only Compose config rendering; never starts or pulls images."""

import json
import os
import subprocess
import sys
from pathlib import Path

import plan


def main():
    # stdin is supplied by the Rust fixture-verifier test, not an authority API.
    images = json.load(sys.stdin)
    draft = plan.compose_draft(images)
    env = {key: value for key, value in os.environ.items()
           if not key.startswith('COMPOSE_')}
    env['COMPOSE_DISABLE_ENV_FILE'] = '1'
    result = subprocess.run(
        ['docker', 'compose', '--project-name', 'linchpin-fixture',
         '--project-directory', str(Path(__file__).resolve().parent),
         '-f', '-', 'config', '--no-interpolate', '--no-env-resolution', '--format', 'json'],
        input=json.dumps(draft), text=True, capture_output=True, check=True, env=env,
    )
    rendered = json.loads(result.stdout)
    services = rendered['services']
    if set(services) != set(draft['services']):
        raise ValueError('rendered service names differ')
    for name, expected in draft['services'].items():
        actual = services[name]
        if (actual.get('image') != expected['image'] or actual.get('pull_policy') != 'never'
                or 'ports' in actual or 'build' in actual):
            raise ValueError(f'unsafe or changed rendered service: {name}')
    if services['tailscale-staff']['image'] != services['tailscale-recipient']['image']:
        raise ValueError('edge instances differ')
    try:
        plan.require_ready(plan.make_plan(images))
    except ValueError as error:
        print(f'Config rendering verified; {error}. Provisioning and isolation are also unqualified.')
    else:
        raise ValueError('fixture unexpectedly declared ready')


if __name__ == '__main__':
    main()
