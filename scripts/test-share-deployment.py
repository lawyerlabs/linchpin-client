#!/usr/bin/env python3
"""Deploy an isolated synthetic Share instance; never uses an operator's credentials.

Requires Docker Compose, existing Linux binaries/viewer, and internet package
access for disposable browser QA tools. Runtime files and credentials stay out
of Git. Refuses existing runtime directories. The proxy binds only to loopback.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import uuid

parser = argparse.ArgumentParser()
parser.add_argument('--bin-dir', type=Path, required=True)
parser.add_argument('--viewer-dir', type=Path, required=True)
parser.add_argument('--runtime-dir', type=Path, required=True)
parser.add_argument('--rollback-server', type=Path, required=True)
a = parser.parse_args()
repo = Path(__file__).resolve().parents[1]
root = a.runtime_dir.resolve()
root.mkdir(mode=0o700, parents=True, exist_ok=False)
(root / '.share-stage7-synthetic').touch()
project = 'share-stage7-' + str(os.getpid())
qa_name = project + '-qa'
base_image = 'debian@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e'
qa_image = 'linchpin-share-synthetic-qa:stage7'
bundle = root / 'bundle'
(bundle / 'bin').mkdir(parents=True)
(bundle / 'viewer').mkdir()
for name in ['share-cli', 'share-server']:
    shutil.copy2(a.bin_dir / name, bundle / 'bin' / name)
for name in ['viewer.js', 'viewer_bg.wasm']:
    shutil.copy2(a.viewer_dir / name, bundle / 'viewer' / name)
old_bundle = root / 'rollback-bundle'
shutil.copytree(bundle, old_bundle)
shutil.copy2(a.rollback_server, old_bundle / 'bin/share-server')
for release in [bundle, old_bundle]:
    manifest = ''.join(hashlib.sha256(path.read_bytes()).hexdigest() + '  ' + str(path.relative_to(release)) + '\n' for path in sorted(release.rglob('*')) if path.is_file())
    (release / 'manifest.sha256').write_text(manifest)
(root / 'qa').mkdir()
(root / 'backups').mkdir(mode=0o700)
for name in ['state', 'proxy/data', 'proxy/config']:
    (root / name).mkdir(parents=True, exist_ok=True)
config = {
    'SHARE_PUBLIC_URL': 'https://share.test', 'SHARE_HOST': 'share.test',
    'SHARE_BIND': '127.0.0.1', 'SHARE_HTTP_PORT': '18080', 'SHARE_HTTPS_PORT': '18443',
    'SHARE_PRIVATE_SUBNET': '10.197.0.0/28', 'SHARE_PROXY_IP': '10.197.0.2',
    'SHARE_SERVER_IP': '10.197.0.3', 'SHARE_BUNDLE_DIR': str(bundle),
    'SHARE_STATE_DIR': str(root / 'state'), 'SHARE_PROXY_STATE_DIR': str(root / 'proxy'),
    'SHARE_CADDYFILE': str(repo / 'deploy/share/Caddyfile.test'),
}
envfile = root / 'runtime.env'
def write_env():
    envfile.write_text(''.join(k + '=' + v + '\n' for k, v in config.items()))
    envfile.chmod(0o600)
write_env()
compose = ['docker', 'compose', '-p', project, '--env-file', str(envfile), '-f', str(repo / 'deploy/share/compose.yaml')]
def run(args, input=None, check=True, timeout=180):
    result = subprocess.run(list(map(str, args)), input=input, text=True, capture_output=True, timeout=timeout)
    if check and result.returncode:
        raise RuntimeError('Command failed: ' + str(args[0]) + ': ' + result.stderr[-2500:])
    return result

def dc(*args, **kwargs):
    return run(compose + list(args), **kwargs)

def admin(*args):
    return dc('exec', '-T', 'server', '/opt/share/bin/share-server', 'admin', '--db', '/state/share.sqlite', *args).stdout

def qa(script, input=None, check=True, user=None, timeout=180):
    command = ['docker', 'exec', '-i']
    if user:
        command += ['--user', user]
    return run(command + [qa_name, 'bash', '-lc', script], input=input, check=check, timeout=timeout)

def wait_for(check, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(1)
    raise TimeoutError('Deployment condition did not become ready')

deployment_id = str(uuid.uuid4())
(root / 'state/synthetic-plan.json').write_text(json.dumps({'deployment_id': deployment_id, 'keys': {}}))
run(['docker', 'run', '--rm', '-v', str(root) + ':/runtime', base_image, 'sh', '-c',
     'chown 10001:10001 /runtime/state; chmod 700 /runtime/state; chown -R 10002:10002 /runtime/proxy; chmod 700 /runtime/proxy /runtime/proxy/data /runtime/proxy/config'])
run(['docker', 'build', '-t', qa_image, '-f', str(repo / 'deploy/share/Dockerfile.qa'), str(repo / 'deploy/share')], timeout=600)
dc('config', '--quiet')
try:
    # Seed a real schema-2 database with the historical binary before upgrading.
    config['SHARE_BUNDLE_DIR'] = str(old_bundle)
    write_env()
    dc('up', '-d')
    wait_for(lambda: 'listening on ' in dc('logs', '--no-color', 'server').stdout)
    admin('sender', 'add', '--name', 'Synthetic schema migration sender', '--email', 'migration@example.test')
    dc('stop', 'server')
    config['SHARE_BUNDLE_DIR'] = str(bundle)
    config['SHARE_PLAN_CONFIG'] = '/state/synthetic-plan.json'
    write_env()
    dc('up', '-d', '--force-recreate', 'server')
    wait_for(lambda: 'listening on ' in dc('logs', '--no-color', 'server').stdout)
    assert 'Synthetic schema migration sender' in admin('sender', 'list')
    admin('plan', 'provision', deployment_id)
    results['historical_schema2_current_upgrade'] = True
    proxy = dc('ps', '-q', 'proxy').stdout.strip()
    wait_for(lambda: run(['docker', 'cp', proxy + ':/data/caddy/pki/authorities/local/root.crt', str(root / 'qa/ca.crt')], check=False).returncode == 0)
    run(['docker', 'run', '-d', '--name', qa_name, '--network', project + '_frontend',
         '-v', str(root / 'qa') + ':/qa', '-v', str(bundle) + ':/opt/share:ro',
         '-v', str(root / 'state') + ':/synthetic-state',
         '-v', str(repo / 'deploy/share/https_probe.py') + ':/probe.py:ro',
         qa_image, 'sleep', 'infinity'])
    # Before trusting the private CA, the actual Rust CLI must reject its chain.
    qa('python3 - <<\'PY\'\nimport ssl,urllib.request,urllib.error\ntry:\n urllib.request.urlopen("https://share.test/assets/viewer.js",timeout=5)\nexcept urllib.error.URLError as e:\n assert isinstance(e.reason,ssl.SSLCertVerificationError)\nelse:\n raise AssertionError("untrusted CA was accepted")\nPY')
    sender = admin('sender', 'add', '--name', 'Synthetic stage 7 sender', '--email', 'sender@example.test').strip()
    code = admin('enrol', '--sender', sender).splitlines()[0]
    untrusted = qa('LINCHPIN_SHARE_CREDENTIALS=/qa/untrusted.json /opt/share/bin/share-cli enrol --server https://share.test --code -', input=code + '\n', check=False)
    assert untrusted.returncode != 0, 'untrusted TLS must fail'
    assert not (root / 'qa/untrusted.json').exists()
    qa('cp /qa/ca.crt /usr/local/share/ca-certificates/share-synthetic.crt && update-ca-certificates >/dev/null && mkdir -p /root/.pki/nssdb && certutil -N -d sql:/root/.pki/nssdb --empty-password && certutil -A -d sql:/root/.pki/nssdb -n ShareSynthetic -t "C,," -i /qa/ca.crt')
    wait_for(lambda: qa('python3 -c "import urllib.request; urllib.request.urlopen(\'https://share.test/assets/viewer.js\', timeout=3).close()"', check=False).returncode == 0)
    qa('LINCHPIN_SHARE_CREDENTIALS=/qa/device.json /opt/share/bin/share-cli enrol --server https://share.test --code - --name "Synthetic HTTPS device"', input=code + '\n')
    qa('PYTHONPATH=/qa-tools python3 /probe.py', timeout=180)
    print('HTTPS browser acceptance passed.')
    results = json.loads((root / 'qa/browser-result.json').read_text())
    results['untrusted_certificate_rejected'] = True
    # HTTP redirects and HSTS are checked using normal TLS validation.
    headers = qa('python3 - <<\'PY\'\nimport urllib.request,json\nr=urllib.request.urlopen("https://share.test/assets/viewer.js")\nassert "max-age=31536000" in r.headers["Strict-Transport-Security"]\nprint(json.dumps(dict(r.headers)))\nPY').stdout
    results['hsts'] = True
    qa('python3 - <<\'PY\'\nimport urllib.request,urllib.error\nclass NoRedirect(urllib.request.HTTPRedirectHandler):\n def redirect_request(self,*args): return None\ntry: urllib.request.build_opener(NoRedirect).open("http://share.test/assets/viewer.js")\nexcept urllib.error.HTTPError as e:\n assert e.code==308 and e.headers["Location"]=="https://share.test/assets/viewer.js"\nelse: raise AssertionError("HTTP did not redirect")\ntry: urllib.request.urlopen("https://share.test/api/v1/shares")\nexcept urllib.error.HTTPError as e: assert e.code==401\nelse: raise AssertionError("unauthenticated sender API accepted")\nPY')
    results['http_redirect_and_sender_auth'] = True
    def sql(code, input=None):
        return run(['docker', 'exec', '-i', '--user', '10001:10001', qa_name, 'python3', '-c', code], input=input).stdout
    qa_ip = json.loads(run(['docker', 'inspect', '--format', '{{json .NetworkSettings.Networks}}', qa_name]).stdout)[project + '_frontend']['IPAddress']
    receipt_ip = sql('import sqlite3; c=sqlite3.connect("/synthetic-state/share.sqlite"); print(c.execute("SELECT client_ip FROM events WHERE kind=\'share_completed\' ORDER BY id DESC LIMIT 1").fetchone()[0])').strip()
    assert receipt_ip == qa_ip, 'proxy must replace forged forwarding values'
    results['proxy_overwrites_forged_ip'] = True
    uid = dc('exec', '-T', 'server', 'id', '-u').stdout.strip()
    assert uid == '10001'
    qa('python3 - <<\'PY\'\nimport stat\nfrom pathlib import Path\nfor p in [Path("/synthetic-state"),Path("/synthetic-state/share.sqlite")]:\n assert stat.S_IMODE(p.stat().st_mode)&0o077==0\nPY')
    results['private_storage_and_nonroot'] = True
    devices = [json.loads(line) for line in admin('devices', '--sender', sender).splitlines() if line.strip()]
    device = next(d for d in devices if d.get('revoked_at') is None)
    admin('revoke-device', device.get('id', device.get('device_id')))
    revoked = qa('LINCHPIN_SHARE_CREDENTIALS=/qa/device.json /opt/share/bin/share-cli list', check=False)
    assert revoked.returncode != 0
    results['device_revocation'] = True
    qa('cp /qa/device.json /qa/revoked-device.json && chmod 600 /qa/revoked-device.json; LINCHPIN_SHARE_CREDENTIALS=/qa/device.json /opt/share/bin/share-cli forget')
    new_code = admin('enrol', '--sender', sender).splitlines()[0]
    qa('LINCHPIN_SHARE_CREDENTIALS=/qa/device.json /opt/share/bin/share-cli enrol --server https://share.test --code - --name "Synthetic recovery device"', input=new_code + '\n')

    def client(words, input=None, check=True):
        # Arguments here are fixed QA commands; secret links/codes use standard input.
        return qa('LINCHPIN_SHARE_CREDENTIALS=/qa/device.json /opt/share/bin/share-cli ' + words, input=input, check=check)

    def created_link(output):
        return next(line.removeprefix('Link: ') for line in output.splitlines() if line.startswith('Link: '))

    canary = created_link(client('create --note "Original synthetic recovery canary" --reusable --no-password --expires 1h --yes').stdout)
    expired_link = created_link(client('create --note "Original synthetic sweeper fixture" --read-once --no-password --expires 1h --yes').stdout)
    expired_id = expired_link.split('/s/', 1)[1].split('#', 1)[0]
    # Consume a read-once link before the snapshot; it must stay consumed after restore.
    consumed_link = created_link(client('create --note "Original synthetic consumed fixture" --read-once --no-password --expires 1h --yes').stdout)
    (root / 'qa/consumed-open').mkdir()
    assert 'Original synthetic consumed fixture' in client('open - --out /qa/consumed-open', input=consumed_link + '\n').stdout
    admin('retention', 'set', '1')
    assert admin('retention', 'show').split()[1] == '1'
    admin('limits', 'set', 'max_expiry_secs', '86400')
    admin('limits', 'set', 'public_requests_per_minute', '1')

    event_id = sql('import sqlite3,sys,time; db=sqlite3.connect("/synthetic-state/share.sqlite"); share=sys.stdin.read().strip(); db.execute("UPDATE shares SET expires_at=? WHERE id=?",(int(time.time())-1,share)); event=db.execute("SELECT id FROM events WHERE share_id IS NULL ORDER BY id LIMIT 1").fetchone()[0]; db.execute("UPDATE events SET at=? WHERE id=?",(int(time.time())-172800,event)); db.commit(); print(event)', input=expired_id).strip()
    probe = 'import sqlite3,json,sys; db=sqlite3.connect("/synthetic-state/share.sqlite"); sid,event=sys.stdin.read().split(); print(json.dumps({"expired":db.execute("SELECT state FROM shares WHERE id=?",(sid,)).fetchone()[0]=="expired", "audit_purged":db.execute("SELECT count(*) FROM events WHERE id=?",(int(event),)).fetchone()[0]==0, "tombstone":db.execute("SELECT count(*) FROM tombstones WHERE share_id=?",(sid,)).fetchone()[0]>0}))'
    def swept():
        data = json.loads(sql(probe, input=expired_id + ' ' + event_id))
        return all(data.values())
    wait_for(swept, timeout=130)
    assert client('create --note "Synthetic rejected expiry" --expires 7d --no-password --yes', check=False).returncode != 0
    results['live_sweeper_retention_tombstone_and_limit_reload'] = True
    run(['docker','network','connect','--ip','10.197.0.4',project + '_private',qa_name])
    qa('python3 - <<\'PY\'\nimport urllib.request,urllib.error\ncodes=[]\nfor n in range(6):\n r=urllib.request.Request("http://server:8080/s/AAAAAAAAAAAAAAAAAAAAAA",headers={"X-Forwarded-For":"198.51.100."+str(n+1)})\n try: codes.append(urllib.request.urlopen(r).status)\n except urllib.error.HTTPError as e: codes.append(e.code)\nassert 429 in codes and 200 in codes\nPY')
    results['untrusted_direct_forwarding_ignored'] = True
    admin('limits','set','public_requests_per_minute','120')
    print('Real sweeper tick, audit retention, tombstone and live limit reload passed.')

    # A consistent snapshot: block edge traffic, stop backend, then copy all state.
    # There are no post-snapshot operations before restore: stale DR is not safe.
    dc('stop', 'proxy', 'server')
    run(['docker', 'run', '--rm', '-v', config['SHARE_STATE_DIR'] + ':/state:ro', '-v', str(root / 'backups') + ':/backups', base_image,
         'sh', '-c', 'umask 077; tar --numeric-owner -C /state -cpf /backups/quiescent.tar .'])
    restored = root / 'restored-state'
    restored.mkdir(mode=0o700)
    run(['docker', 'run', '--rm', '-v', str(restored) + ':/restored', '-v', str(root / 'backups') + ':/backups:ro', base_image,
         'sh', '-c', 'tar --numeric-owner -C /restored -xpf /backups/quiescent.tar; chown 10001:10001 /restored; chmod 700 /restored'])
    # Recover/checkpoint WAL on the offline RESTORE WORKING COPY. The original
    # archive stays immutable; checking a WAL database may need writable sidecars.
    integrity = run(['docker', 'run', '--rm', '--user', '10001:10001', '-v', str(restored) + ':/restored', qa_image, 'python3', '-c',
                     'import sqlite3; c=sqlite3.connect("/restored/share.sqlite"); print(c.execute("PRAGMA integrity_check").fetchone()[0]); print(c.execute("PRAGMA user_version").fetchone()[0]); c.close()']).stdout.splitlines()
    assert integrity == ['ok', '5']
    config['SHARE_STATE_DIR'] = str(restored)
    write_env()
    dc('up', '-d', '--force-recreate', 'server', 'proxy')
    wait_for(lambda: qa('python3 -c "import urllib.request; urllib.request.urlopen(\'https://share.test/assets/viewer.js\',timeout=3).close()"', check=False).returncode == 0)
    (root / 'qa/restored-open').mkdir(exist_ok=True)
    assert 'Original synthetic recovery canary' in client('open - --out /qa/restored-open', input=canary + '\n').stdout
    # Consumed read-once link must be rejected after restore from the same snapshot.
    (root / 'qa/consumed-reopen').mkdir()
    consumed = client('open - --out /qa/consumed-reopen', input=consumed_link + '\n', check=False)
    assert consumed.returncode != 0, 'consumed read-once share must stay consumed after restore'
    assert qa('LINCHPIN_SHARE_CREDENTIALS=/qa/revoked-device.json /opt/share/bin/share-cli list', check=False).returncode != 0
    results['quiescent_backup_restore_integrity_and_revocation'] = True
    results['consumed_share_preserved_after_restore'] = True
    # Disabled sender must be rejected; use a throwaway sender so the main one stays active.
    throwaway = admin('sender', 'add', '--name', 'Synthetic throwaway', '--email', 'throwaway@example.test').strip()
    throwaway_code = admin('enrol', '--sender', throwaway).splitlines()[0]
    qa('LINCHPIN_SHARE_CREDENTIALS=/qa/throwaway.json /opt/share/bin/share-cli enrol --server https://share.test --code - --name "Throwaway device"', input=throwaway_code + '\n')
    admin('sender', 'disable', throwaway)
    disabled = qa('LINCHPIN_SHARE_CREDENTIALS=/qa/throwaway.json /opt/share/bin/share-cli list', check=False)
    assert disabled.returncode != 0, 'disabled sender must be rejected'
    results['sender_disable'] = True

    # The historical binary cannot safely open the migrated working copy.
    dc('stop', 'proxy', 'server')
    refused_rollback = run(['docker','run','--rm','--network','none','--user','10001:10001','-v',str(restored)+':/state',
                   '-v',str(old_bundle)+':/opt/share:ro',base_image,'/opt/share/bin/share-server','serve',
                   '--db','/state/share.sqlite','--blobs','/state/blobs','--listen','0.0.0.0:8080',
                   '--public-url','https://share.test','--viewer-dir','/opt/share/viewer'],check=False)
    assert refused_rollback.returncode != 0 and 'newer than this service' in refused_rollback.stderr
    results['historical_schema2_refuses_current_state'] = True
    # A synthetic future-schema copy must fail closed before binding a listener.
    dc('stop', 'proxy', 'server')
    future = root / 'future-schema'
    future.mkdir(mode=0o700)
    run(['docker','run','--rm','-v',config['SHARE_STATE_DIR']+':/state:ro','-v',str(future)+':/future',base_image,'sh','-c',
         'cp -a /state/. /future/; chown 10001:10001 /future; chmod 700 /future'])
    run(['docker','run','--rm','-v',str(future)+':/future',qa_image,'python3','-c',
         'import sqlite3; c=sqlite3.connect("/future/share.sqlite"); c.execute("PRAGMA user_version=6"); c.close()'])
    refused = run(['docker','run','--rm','--network','none','--user','10001:10001','-v',str(future)+':/state',
                   '-v',str(bundle)+':/opt/share:ro',base_image,'/opt/share/bin/share-server','serve',
                   '--db','/state/share.sqlite','--blobs','/state/blobs','--listen','0.0.0.0:8080',
                   '--public-url','https://share.test','--viewer-dir','/opt/share/viewer'],check=False)
    assert refused.returncode != 0 and 'newer than this service' in refused.stderr
    results['future_schema_refused'] = True
    dc('up','-d','server','proxy')
    wait_for(lambda: qa('python3 -c "import urllib.request; urllib.request.urlopen(\'https://share.test/assets/viewer.js\',timeout=3).close()"',check=False).returncode==0)
    # Privacy audit occurs only in the disposable QA container; raw secrets never
    # become host command arguments, source, console output or evidence files.
    logs = dc('logs','--no-color','server','proxy').stdout
    audit = r"""
import json,sqlite3,sys
from pathlib import Path
payload=json.load(sys.stdin)
logs=payload['logs']
values=payload['secrets']
for name in ['device.json','revoked-device.json','throwaway.json','secrets.json']:
 data=json.loads(Path('/qa',name).read_text())
 values += [str(v) for k,v in data.items() if k in ('access_token','refresh_token','link','password')]
 link=data.get('link','')
 if '#' in link: values.append(link.split('#',1)[1].split('.',1)[-1])
values += [row[0] for row in sqlite3.connect('/active/share.sqlite').execute('SELECT id FROM shares')]
assert all(value not in logs for value in values if value), 'secret found in logs'
"""
    secrets = [code,new_code,throwaway_code,canary,expired_link,consumed_link]
    secrets += [link.split('#',1)[1].split('.',1)[-1] for link in [canary,expired_link,consumed_link]]
    run(['docker','run','--rm','-i',
         '-v',str(root / 'qa')+':/qa:ro','-v',config['SHARE_STATE_DIR']+':/active',
         qa_image,'python3','-c',audit],input=json.dumps({'logs':logs,'secrets':secrets}))
    results['sanitized_app_and_proxy_logs'] = True
    qa('rm -f /qa/device.json /qa/revoked-device.json /qa/throwaway.json /qa/secrets.json /qa/fragments.txt')
    results['bundle_hashes'] = {name: hashlib.sha256((path / 'bin/share-server').read_bytes()).hexdigest() for name, path in [('current', bundle), ('historical', old_bundle)]}
    print('Quiescent snapshot/restore, schema-2 upgrade and incompatible rollback refusal passed.')
    (root / 'results.json').write_text(json.dumps(results, indent=2) + '\n')
    print('TLS validation, HSTS and device revocation passed.')
finally:
    # Cleanup failures must not prevent the remaining owned resources being stopped.
    for command in [compose + ['stop'], ['docker','rm','-f',qa_name], compose + ['down']]:
        try:
            run(command, check=False)
        except (OSError, subprocess.TimeoutExpired):
            print('Cleanup command failed; inspect project ' + project)
