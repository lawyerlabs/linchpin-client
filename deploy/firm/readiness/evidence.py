"""Run fixed offline fixture checks. This is not a deployment readiness gate."""
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile

import readiness

ROOT = Path(__file__).resolve().parents[3]
CARGO = str(ROOT / 'scripts/cargo-local.sh')


def run(argv, cwd=ROOT, timeout=240):
    env = os.environ.copy()
    env.update(CARGO_NET_OFFLINE='true', GOPROXY='off', GOSUMDB='off', PYTHONDONTWRITEBYTECODE='1')
    try:
        proc = subprocess.Popen(argv, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)
        try:
            return proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
            return None
    except OSError:
        return None


def main():
    config = {
        'server_address': 'https://auth.example.invalid', 'rp_id': 'example.invalid',
        'allowed_origins': ['https://auth.example.invalid'], 'tls': 'reverse_proxy',
        'bind_address': '127.0.0.1:8080', 'data_directory': '/synthetic/auth',
        'email_delivery': {'executable': '/synthetic/sendmail'},
    }
    with tempfile.TemporaryDirectory(prefix='firm-readiness-') as temp:
        path = Path(temp) / 'config.json'
        path.write_text(json.dumps(config), encoding='utf-8')
        command = [CARGO, 'run', '--offline', '--locked', '-q', '-p', 'linchpin-auth-server', '--bin', 'auth-server', '--', 'check-config', '--config', str(path)]
        valid = run(command) == 0
        config['bind_address'] = '0.0.0.0:8080'
        path.write_text(json.dumps(config), encoding='utf-8')
        invalid_code = run(command)
        auth_config = valid and invalid_code is not None and invalid_code != 0
    checks = {
        'auth_local_config_only': auth_config,
        'staff_health_test': run([CARGO, 'test', '--offline', '--locked', '-q', '-p', 'linchpin-app', 'health_needs_no_host_or_session']) == 0,
        'share_recipient_test': run([CARGO, 'test', '--offline', '--locked', '-q', '-p', 'linchpin-share-server', 'separate_listener_exposes_only_recipient_routes_over_tcp']) == 0,
        'init_fake_fixture_tests': run(['python3', 'deploy/firm/init/test_role.py'], timeout=60) == 0,
        'age_fixed_fixture_tests': run(['go', 'test', '-count=1', './...'], cwd=ROOT / 'deploy/firm/backup') == 0,
    }
    http = readiness.synthetic_http_checks()
    outage = readiness.synthetic_http_checks(outage=True)
    checks['synthetic_http'] = http['synthetic_operation']
    checks['synthetic_dependency_outage_non_ready'] = outage['process_live'] and not outage['synthetic_operation']
    print(json.dumps({'fixture_checks': checks, 'authenticated_in_namespace': False,
                      'qualified_init': False, 'qualified_backup': False,
                      'deployment_ready': False}, sort_keys=True))
    return 0 if all(checks.values()) else 1


if __name__ == '__main__':
    raise SystemExit(main())
