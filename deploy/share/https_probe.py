#!/usr/bin/env python3
"""Browser proof inside the disposable QA container; system and NSS trust are real."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

stage = "setup"
sys.excepthook = lambda kind, value, trace: print("HTTPS probe failed during " + stage + ": " + kind.__name__, file=sys.stderr)
from playwright.sync_api import sync_playwright

root = Path('/qa')
origin = 'https://share.test'
env = dict(os.environ, LINCHPIN_SHARE_CREDENTIALS='/qa/device.json')
def cli(*args, input=None):
    result = subprocess.run(['/opt/share/bin/share-cli', *args], input=input, text=True, env=env,
                            capture_output=True, timeout=90)
    if result.returncode:
        raise AssertionError('CLI failed: ' + result.stderr.strip())
    return result.stdout

fixture = (b'Original synthetic stage 7 attachment.\n' * 270000)[:9 * 1024 * 1024]
(root / 'attachment.txt').write_bytes(fixture)
note = '<img src=x onerror="document.body.dataset.injected=1"> Original synthetic HTTPS note.'
stage = 'reviewed multipart upload'
created = cli('create', '--note', note, '--file', '/qa/attachment.txt', '--read-once', '--yes')
link = next(x.removeprefix('Link: ') for x in created.splitlines() if x.startswith('Link: '))
password = next(x.removeprefix('Password: ') for x in created.splitlines() if x.startswith('Password: '))
(root / 'secrets.json').write_text(json.dumps({'link': link, 'password': password}))
(root / 'secrets.json').chmod(0o600)
stage = 'browser TLS and opening'
with sync_playwright() as pw:
    browser = pw.chromium.launch(executable_path='/ms-playwright/chromium-1255/chrome-linux64/chrome',
                                args=['--no-sandbox'])
    context = browser.new_context(ignore_https_errors=False, accept_downloads=True,
                                  extra_http_headers={"X-Forwarded-For": "198.51.100.99"})
    page = context.new_page()
    requests = []
    page.on('request', lambda r: requests.append((r.url, r.post_data or '')))
    page.goto(link)
    page.locator('#open').click()
    page.locator('#password').wait_for(state='visible')
    page.locator('#password').fill('incorrect synthetic password')
    page.locator('#password-submit').click()
    page.get_by_role('status').filter(has_text='Wrong password').wait_for()
    page.locator('#password').fill(password)
    with page.expect_response(lambda r: '/claim' in r.url) as claimed:
        page.locator('#password-submit').click()
    assert claimed.value.ok
    page.locator('#message').wait_for(state='visible', timeout=60000)
    assert not page.evaluate('location.hash')
    assert page.locator('#note').inner_text() == note
    assert page.locator('#note img').count() == 0
    stage = 'verified download'
    with page.expect_download() as downloaded:
        page.locator('a[download]').click()
    target = root / 'received.txt'
    downloaded.value.save_as(target)
    assert hashlib.sha256(target.read_bytes()).digest() == hashlib.sha256(fixture).digest()
    key = link.split('#', 1)[1].split('.', 1)[1]
    assert all(key not in url and key not in body for url, body in requests)
    (root / 'https-browser.a11y.txt').write_text(page.locator('body').aria_snapshot())
    page.screenshot(path=str(root / 'https-browser.png'), full_page=True)
    stage = 'read-once replay refusal'
    page = context.new_page()
    page.goto(link)
    page.locator('#open').click()
    page.get_by_role('status').filter(has_text='no longer available').wait_for(timeout=60000)
    browser.close()
stage = 'sender receipt'
receipts = cli('list')
assert 'Opened at' in receipts and 'completed=true' in receipts
(root / 'browser-result.json').write_text(json.dumps({
    'verified_https': True, 'download_sha256': hashlib.sha256(fixture).hexdigest(),
    'read_once_consumed': True, 'fragment_absent_from_requests': True,
    'text_only_note': True, 'sender_receipt': True,
}, indent=2))
print('Verified HTTPS browser, multipart upload, exact download, read-once and receipt passed.')
