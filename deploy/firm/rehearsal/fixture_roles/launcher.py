#!/usr/bin/env python3
"""Build or run the fixed offline fixture image; never a deployment tool."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
BACKUP = HERE.parents[1] / 'backup'
IMAGE = re.compile(r'sha256:[0-9a-f]{64}\Z')
RESULTS = {
    '--run-init': ('--synthetic-init', 'SYNTHETIC_LAYOUT_VALIDATED NOT_DEPLOYMENT_READY\n'),
    '--run-backup': ('--synthetic-backup', 'SYNTHETIC_FIXTURE_RESTORE_VERIFIED NOT_DEPLOYMENT_READY\n'),
}


def invoke(argv, **kwargs):
    return subprocess.run(argv, check=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=90, **kwargs)


def build(fixture_role):
    if fixture_role not in ('init', 'backup'):
        raise ValueError('unknown synthetic role')
    # Only the enumerated source files enter the isolated compilation tree;
    # the Docker build context contains only the static binary and Dockerfile.
    with tempfile.TemporaryDirectory(prefix='linchpin-fixture-build-') as tmp:
        root = Path(tmp)
        role = root / 'tree' / 'rehearsal' / 'fixture_roles'
        backup = root / 'tree' / 'backup'
        context = root / 'context'
        for path in (role, backup, context):
            path.mkdir(parents=True)
        for name in ('main.go', 'go.mod', 'go.sum'):
            shutil.copyfile(HERE / name, role / name)
        for name in ('backup.go', 'go.mod', 'go.sum'):
            shutil.copyfile(BACKUP / name, backup / name)
        shutil.copyfile(HERE / 'Dockerfile', context / 'Dockerfile')
        env = {key: os.environ[key] for key in ('PATH', 'HOME', 'GOCACHE', 'GOMODCACHE') if key in os.environ}
        env.update({'CGO_ENABLED': '0', 'GOPROXY': 'off', 'GOSUMDB': 'off',
                    'GOENV': 'off', 'GOWORK': 'off', 'GOTOOLCHAIN': 'local'})
        invoke(['go', 'build', '-mod=readonly', '-trimpath', '-o', str(context / 'role'), '.'], cwd=role, env=env)
        iid = root / 'iid'
        invoke(['docker', 'build', '--platform=linux/amd64', '--network=none', '--pull=false',
                '--build-arg', f'FIXTURE_ROLE={fixture_role}', '--iidfile', str(iid), str(context)])
        image = iid.read_text().strip()
        if not IMAGE.fullmatch(image):
            raise ValueError('invalid image ID')
        return image


def run_image(mode, image):
    if not IMAGE.fullmatch(image):
        raise ValueError('expected local image ID')
    # An ID addresses exact local content; never resolve a tag or pull.
    inspected = invoke(['docker', 'image', 'inspect', '--format',
                        '{{.Id}} {{index .Config.Labels "dev.linchpin.synthetic-role"}}', image]).stdout.decode().strip()
    if inspected != f'{image} {mode.removeprefix("--run-")}':
        raise ValueError('image ID or role mismatch')
    manifest = invoke(['docker', 'image', 'inspect', '--platform', 'linux/amd64', '--format', '{{.Id}}', image]).stdout.decode().strip()
    flag, expected = RESULTS[mode]
    container = invoke(['docker', 'create', '--platform=linux/amd64', '--pull=never', '--network=none',
                        '--read-only', '--tmpfs', '/tmp:rw,noexec,nosuid,nodev,size=16m',
                        '--cap-drop=ALL', '--security-opt=no-new-privileges',
                        '--pids-limit=32', '--memory=128m', image, flag]).stdout.decode().strip()
    try:
        (actual,) = json.loads(invoke(['docker', 'inspect', '--type=container', container]).stdout)
        host = actual['HostConfig']
        if (actual['Image'] != image or actual['ImageManifestDescriptor']['digest'] != manifest
                or host['NetworkMode'] != 'none' or host['PortBindings'] or host['Privileged']):
            raise ValueError('actual container does not match the synthetic role')
        result = invoke(['docker', 'start', '-a', container])
    finally:
        invoke(['docker', 'rm', '-f', container])
    if result.stdout != expected.encode() or result.stderr:
        raise ValueError('unexpected role output')
    return expected.strip()


def main(args):
    try:
        if len(args) == 2 and args[0] == '--build':
            print(build(args[1]))
        elif len(args) == 2 and args[0] in RESULTS:
            print(run_image(args[0], args[1]))
        else:
            raise ValueError('invalid contract')
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        print('SYNTHETIC_ROLE_FAILED')
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
