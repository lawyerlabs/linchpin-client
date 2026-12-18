#!/usr/bin/env python3
"""Test the shared staff shell with real local Auth and matched ARIA/screenshot evidence."""

import argparse
import base64
import hashlib
import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.request

from playwright.sync_api import sync_playwright

spec = importlib.util.spec_from_file_location('staff_auth_https', Path(__file__).with_name('test-staff-auth-https.py'))
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


def check(args, client, origin, ca):
    with tempfile.TemporaryDirectory(prefix='staff-shell-browser-') as home, sync_playwright() as playwright:
        db = Path(home) / '.pki' / 'nssdb'
        db.mkdir(parents=True)
        subprocess.run([args.certutil, '-N', '--empty-password', '-d', f'sql:{db}'], check=True, capture_output=True)
        subprocess.run([args.certutil, '-A', '-d', f'sql:{db}', '-n', 'synthetic shell CA', '-t', 'C,,', '-i', ca],
                       check=True, capture_output=True)
        jar = next(handler.cookiejar for handler in client.handlers if isinstance(handler, urllib.request.HTTPCookieProcessor))
        session = next(cookie for cookie in jar if cookie.name == '__Host-auth-session')
        browser = playwright.chromium.launch(executable_path=args.chromium, headless=True, args=['--no-sandbox'],
                                            env=dict(os.environ, HOME=home))
        try:
            context = browser.new_context(service_workers='block')
            context.add_cookies([{'name': session.name, 'value': session.value, 'url': origin + '/',
                                  'secure': True, 'httpOnly': True}])
            no_js = browser.new_context(java_script_enabled=False)
            no_js.add_cookies([{'name': session.name, 'value': session.value, 'url': origin + '/',
                                'secure': True, 'httpOnly': True}])
            plain = no_js.new_page()
            if args.share_module:
                plain.goto(origin + '/app/share')
                assert plain.locator('#share-needs-js').is_visible()
                assert plain.locator('#share-compose').is_hidden()
            no_js.close()
            page = context.new_page()
            page.goto(origin + '/app/')
            page.keyboard.press('Tab')
            assert page.locator(':focus').inner_text() == 'Skip to content'
            page.keyboard.press('Enter')
            assert page.locator(':focus').get_attribute('id') == 'main'
            workspace = page.get_by_text('Workspace', exact=True)
            workspace.focus()
            page.keyboard.press('Space')
            assert not page.locator('.workspace-panel').evaluate('(el) => el.open')
            page.keyboard.press('Space')
            assert page.locator('.workspace-panel').evaluate('(el) => el.open')
            rail = page.get_by_role('navigation', name='Linchpin apps')
            assert rail.get_by_role('link').all_text_contents() == ['Home', 'Sign', 'Share', 'Settings', 'Profile']
            for app in ('Sign', 'Share', 'Profile'):
                rail.get_by_role('link', name=app, exact=True).click()
                page.wait_for_url(origin + '/app/' + app.lower())
                assert rail.get_by_role('link', name=app, exact=True).get_attribute('aria-current') == 'page'
            page.get_by_role('link', name='Plan & usage', exact=True).click()
            page.wait_for_url(origin + '/app/admin')
            page.get_by_text('Ask Assistant', exact=True).click()
            assert page.get_by_text('Assistant is currently unavailable.', exact=True).is_visible()
            for width in (1440, 850, 390):
                page.set_viewport_size({'width': width, 'height': 920})
                scroll, viewport = page.evaluate('[document.documentElement.scrollWidth, innerWidth]')
                assert scroll <= viewport, (width, scroll, viewport)
                tree = page.locator('body').aria_snapshot()
                assert 'navigation "Linchpin apps"' in tree and 'main' in tree
                (args.evidence / f'staff-{width}.aria.txt').write_text(tree)
                page.screenshot(path=args.evidence / f'staff-{width}.png')
            if args.share_module:
                page.set_viewport_size({'width': 1440, 'height': 920})
                page.goto(origin + '/app/share')
                page.locator('#share-compose').wait_for()
                assert page.get_by_role('heading', level=1).all_inner_texts() == ['New share']
                assert page.get_by_text('Signed in', exact=True).is_visible()
                assert page.get_by_text('People with the link', exact=True).is_visible()
                assert page.get_by_label('Message to recipients (optional)').count() == 1
                assert page.get_by_role('heading', name='Add files to preview', level=2).is_visible()
                assert page.get_by_role('tab', name='Share setup').locator('svg').count() == 1
                (args.evidence / 'share-initial-1440.aria.txt').write_text(page.locator('body').aria_snapshot())
                page.screenshot(path=args.evidence / 'share-initial-1440.png')
                assert page.get_by_role('button', name='Expand Tools').is_visible()
                page.get_by_role('button', name='Review share').click()
                assert page.get_by_role('tab', name='Review').get_attribute('aria-selected') == 'true'
                assert page.locator('#share-review').is_visible()
                assert page.locator('#share-reviewed').is_hidden()
                assert page.locator(':focus').get_attribute('id') == 'share-review'
                page.get_by_role('button', name='Collapse Tools').click()
                assert page.locator(':focus').get_attribute('aria-label') == 'Open Review'
                page.get_by_role('button', name='Open Link settings').click()
                page.get_by_role('button', name='Collapse Tools').click()
                assert page.locator(':focus').get_attribute('aria-label') == 'Open Link settings'
                page.get_by_role('button', name='Collapse Workspace').click()
                assert page.locator(':focus').get_attribute('aria-label') == 'Open Share setup'
                workspace_shortcut = page.get_by_role('button', name='Open Share setup').bounding_box()
                tools_shortcut = page.get_by_role('button', name='Open Link settings').bounding_box()
                assert abs(workspace_shortcut['y'] - tools_shortcut['y']) <= 1
                preview = page.get_by_role('region', name='File preview')
                assert workspace_shortcut['x'] < preview.bounding_box()['x'] < tools_shortcut['x']
                info = page.get_by_role('button', name='Tools context')
                info.hover()
                context_tip = page.get_by_role('tooltip').filter(has_text='Expires after 7 days')
                context_tip.wait_for()
                info.focus()
                page.locator('#main').focus()
                assert context_tip.is_visible()  # Pointer still hovers after keyboard focus leaves.
                page.mouse.move(0, 0)
                assert not context_tip.is_visible()
                info.focus()
                context_tip = page.get_by_role('tooltip').filter(has_text='Expires after 7 days')
                context_tip.wait_for()
                (args.evidence / 'share-rails-1440.aria.txt').write_text(page.locator('body').aria_snapshot())
                page.screenshot(path=args.evidence / 'share-rails-1440.png')
                page.keyboard.press('Escape')
                assert not context_tip.is_visible() and page.locator(':focus').get_attribute('aria-label') == 'Tools context'
                page.get_by_role('button', name='Open Ask Assistant').click()
                assert page.locator(':focus').inner_text() == 'Ask Assistant'
                assert page.get_by_text('Assistant is currently unavailable.', exact=True).is_visible()
                page.get_by_role('button', name='Collapse Tools').click()
                assert page.locator(':focus').get_attribute('aria-label') == 'Open Ask Assistant'
                page.get_by_role('button', name='Expand Tools').click()
                assert page.locator(':focus').inner_text() == 'Ask Assistant'

                # Opening a panel while its collapsed context has focus must not hide focus.
                page.get_by_role('button', name='Collapse Tools').click()
                info.focus()
                page.evaluate('document.querySelector(".product-tools button[aria-expanded]").click()')
                assert page.locator(':focus').inner_text() == 'Ask Assistant'
                # Responsive arbitration must likewise move focus out of a closing body.
                page.set_viewport_size({'width': 850, 'height': 920})
                page.wait_for_function('() => document.activeElement.getAttribute("aria-label") === "Open Ask Assistant"')
                page.get_by_role('button', name='Expand Workspace').click()
                assert page.get_by_role('button', name='Expand Tools').is_visible()
                workspace_box = page.get_by_role('region', name='Workspace', exact=True).bounding_box()
                preview_box = preview.bounding_box()
                tools_box = page.get_by_role('region', name='Tools', exact=True).bounding_box()
                assert workspace_box['x'] < preview_box['x'] < tools_box['x']
                assert page.evaluate('document.documentElement.scrollWidth <= innerWidth')
                (args.evidence / 'share-rails-850.aria.txt').write_text(page.locator('body').aria_snapshot())
                page.screenshot(path=args.evidence / 'share-rails-850.png')
                page.set_viewport_size({'width': 390, 'height': 920})
                page.get_by_role('button', name='Expand Workspace').wait_for()
                page.get_by_role('button', name='Expand Tools').wait_for()
                preview = page.get_by_role('region', name='File preview')
                for region in ('Workspace', 'Tools'):
                    panel = page.get_by_role('region', name=region, exact=True)
                    assert panel.evaluate('(panel) => panel.compareDocumentPosition(document.querySelector(".product-preview")) & Node.DOCUMENT_POSITION_FOLLOWING')
                    assert panel.bounding_box()['y'] < preview.bounding_box()['y']
                info.click()
                context_tip.wait_for()
                bounds = context_tip.bounding_box()
                assert bounds['x'] >= 0 and bounds['x'] + bounds['width'] <= 390
                page.keyboard.press('Escape')
                assert not context_tip.is_visible()
                (args.evidence / 'share-rails-390.aria.txt').write_text(page.locator('body').aria_snapshot())
                page.screenshot(path=args.evidence / 'share-rails-390.png')
                # The empty preview must invoke the append picker directly, and
                # selecting a file from the phone panel must return focus to preview.
                with page.expect_file_chooser() as chooser:
                    page.get_by_role('button', name='Add files', exact=True).click()
                assert chooser.value.element.get_attribute('id') == 'share-add-files'
                chooser.value.set_files({'name': 'empty-add.txt', 'mimeType': 'text/plain', 'buffer': b'synthetic'})
                page.get_by_role('button', name='Open Files').click()
                page.get_by_role('button', name='empty-add.txt').focus()
                page.keyboard.press('Enter')
                assert page.locator(':focus').get_attribute('id') == 'share-file-description'
                assert page.locator('#share-file-description').is_visible()
                # Account navigation must remain available throughout a long workspace.
                account = page.get_by_role('link', name='Profile', exact=True)
                assert account.evaluate('(link) => link.getBoundingClientRect().bottom <= innerHeight')
                page.evaluate('window.scrollTo(0, document.documentElement.scrollHeight)')
                assert account.evaluate('(link) => link.getBoundingClientRect().top >= 0 && link.getBoundingClientRect().bottom <= innerHeight')
                page.get_by_role('button', name='Open Share setup').click()
                assert page.locator(':focus').inner_text() == 'Share setup'
                page.get_by_role('tab', name='Share setup').focus()
                page.keyboard.press('ArrowRight')
                assert page.locator(':focus').inner_text() == 'Files'
                page.set_viewport_size({'width': 1440, 'height': 920})
                pixel = base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jL1sAAAAASUVORK5CYII=')
                page.locator('#share-files').set_input_files({'name': 'first.png', 'mimeType': 'image/png', 'buffer': pixel})
                page.wait_for_function('() => document.querySelector("#share-file-preview").naturalWidth === 1')
                long_name = 'synthetic' * 24 + '.txt'
                page.locator('#share-add-files').evaluate('''(input, longName) => {
                    const files = new DataTransfer();
                    files.items.add(new File(['second synthetic file'], 'second.txt', {type: 'text/plain'}));
                    files.items.add(new File(['synthetic unknown'], '<unknown>.bin', {type: ''}));
                    files.items.add(new File(['synthetic long name'], longName, {type: 'text/plain'}));
                    input.files = files.files;
                    input.dispatchEvent(new Event('change', {bubbles: true}));
                }''', long_name)
                file_list = page.locator('#share-file-list')
                assert file_list.get_by_role('button', name='first.png image/png').is_visible()
                assert file_list.get_by_role('button', name='second.txt text/plain').is_visible()
                unknown = file_list.get_by_role('button', name='<unknown>.bin Unknown type')
                assert unknown.is_visible() and unknown.locator('small').inner_text() == 'Unknown type'
                assert unknown.locator('.share-file-icon').get_attribute('aria-hidden') == 'true'
                long_button = file_list.get_by_role('button', name=long_name + ' text/plain', exact=True)
                assert long_button.is_visible()
                def assert_selection(expected):
                    selected = file_list.locator('button[aria-pressed="true"]')
                    assert selected.count() == 1
                    assert selected.locator('span:last-child > span').inner_text() == expected
                def assert_no_overflow():
                    scroll, viewport = page.evaluate('[document.documentElement.scrollWidth, innerWidth]')
                    assert scroll <= viewport, (scroll, viewport)
                    scroll, width = file_list.evaluate('(el) => [el.scrollWidth, el.clientWidth]')
                    assert scroll <= width, (scroll, width)
                assert_selection('second.txt')
                assert_no_overflow()
                first_button = file_list.get_by_role('button', name='first.png image/png')
                first_button.focus()
                page.keyboard.press('ArrowDown')
                assert page.locator(':focus').get_attribute('aria-pressed') == 'true'
                assert_selection('second.txt')  # Moving focus does not change the preview.
                page.keyboard.press('End')
                assert page.locator(':focus span:last-child > span').inner_text() == long_name
                page.keyboard.press('Enter')
                assert_selection(long_name)
                file_list.get_by_role('button', name='second.txt text/plain').click()
                page.locator('#share-file-next').click()
                assert_selection('<unknown>.bin')
                page.locator('#share-file-prev').click()
                assert_selection('second.txt')
                long_button.click()
                assert_selection(long_name)
                assert_no_overflow()
                file_list.get_by_role('button', name='second.txt text/plain').click()
                assert_selection('second.txt')
                assert page.locator('#share-file-description').get_by_text('second.txt', exact=False).is_visible()
                assert page.get_by_role('heading', name='File preview', level=2).is_visible()
                page.get_by_role('tab', name='Share setup').click()
                page.locator('#share-note').fill('Synthetic retained note')
                # The following assertion exercises the one-panel mobile layout.
                page.set_viewport_size({'width': 390, 'height': 920})
                page.get_by_role('button', name='Expand Tools').click()
                assert page.get_by_role('button', name='Expand Workspace').is_visible()
                page.get_by_role('tab', name='Review').click()
                page.locator('#share-review').click()
                page.locator('#share-reviewed').wait_for()
                rail.get_by_role('link', name='Home', exact=True).click()
                page.wait_for_url(origin + '/app/')
                # A failed Sign boot needs a way forward that does not reload
                # this document and discard the retained Share review.
                tag = hashlib.sha256(session.value.encode()).hexdigest()
                page.route(origin + '/app/sign', lambda route: route.fulfill(
                    content_type='text/html', headers={'x-linchpin-session-tag': tag},
                    body='<div class="staff-shell"><nav class="app-rail"></nav>'
                         '<main id="main" tabindex="-1"><script src="/app/sign/boot.js"></script></main></div>',
                ), times=1)
                page.route(origin + '/app/sign/boot.js', lambda route: route.abort(), times=1)
                rail.get_by_role('link', name='Sign', exact=True).click()
                page.wait_for_url(origin + '/app/sign')
                recovery = page.get_by_role('link', name='Open Sign in a new tab')
                recovery.wait_for()
                assert recovery.get_attribute('target') == '_blank'
                rail.get_by_role('link', name='Share', exact=True).click()
                page.wait_for_url(origin + '/app/share')
                assert page.locator('#share-reviewed').is_visible()
                page.locator('#share-back').click()
                assert page.locator('#share-note').input_value() == 'Synthetic retained note'
                assert page.locator('#share-files').evaluate('(input) => [...input.files].map(file => file.name)') == ['first.png', 'second.txt', '<unknown>.bin', long_name]
                assert page.locator('#share-file-description').get_by_text('second.txt', exact=False).is_visible()
                assert page.get_by_role('heading', name='File preview', level=2).is_visible()
                (args.evidence / 'share-390.aria.txt').write_text(page.locator('body').aria_snapshot())
                page.screenshot(path=args.evidence / 'share-390.png')
                rail.get_by_role('link', name='Home', exact=True).click()
                page.wait_for_url(origin + '/app/')
                def simulate_new_session(route):
                    route.fulfill(status=200, headers={'x-linchpin-session-tag': 'different-session'}, body='')
                page.route(origin + '/app/share', simulate_new_session, times=1)
                rail.get_by_role('link', name='Share', exact=True).click()
                page.wait_for_url(origin + '/app/share')
                page.locator('#share-compose').wait_for()
                assert page.locator('#share-note').input_value() == ''
                assert page.locator('#share-files').evaluate('(input) => input.files.length') == 0
                rail.get_by_role('link', name='Home', exact=True).click()
                page.wait_for_url(origin + '/app/')
                context.clear_cookies()
                rail.get_by_role('link', name='Share', exact=True).click()
                page.wait_for_url(origin + '/login?next=/app/')
                assert page.locator('#share-note').count() == 0
                print('PASS: same-tab Share review, files, preview selection and note retained; missing session discarded the view')

            # A synthetic guarded form exercises the real shell script without
            # relying on browser-specific confirmation-dialog policy.
            page.route(origin + '/app/guard-fixture', lambda route: route.fulfill(
                content_type='text/html',
                body='<p id=net></p><p id=update hidden><button id=update-now></button></p>'
                     '<form data-guard data-review-form><textarea></textarea></form>'
                     '<script src="/app/shell.js"></script>',
            ))
            page.goto(origin + '/app/guard-fixture')
            no_unload = 'window.dispatchEvent(new Event("beforeunload", {cancelable: true}))'
            assert page.evaluate(no_unload)
            page.locator('textarea').fill('Synthetic draft')
            page.locator('form').dispatch_event('submit')
            assert not page.evaluate(no_unload), 'Review must not clear the unsaved-work guard'
            page.locator('form').evaluate('(form) => form.reset()')
            assert page.evaluate(no_unload)
            page.evaluate("document.body.dataset.shareBusy = '1'; document.body.dataset.signBusy = '1'")
            page.evaluate('delete document.body.dataset.signBusy')
            assert not page.evaluate(no_unload), 'idle Sign must not release the Share result guard'
            page.evaluate('delete document.body.dataset.shareBusy')
            assert page.evaluate(no_unload)
            print('PASS: route shell, keyboard navigation, responsive captures, and independent work guards')
        finally:
            browser.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('auth', 'linchpin-web', 'chromium', 'certutil', 'evidence'):
        parser.add_argument(f'--{arg}', type=lambda name: Path(name).resolve(), required=True)
    parser.add_argument('--share-module', type=lambda name: Path(name).resolve())
    args = parser.parse_args()
    args.evidence.mkdir(parents=True, exist_ok=True)
    probe.rehearse(args.auth, args.linchpin_web, signed_in_check=lambda client, origin, ca: check(args, client, origin, ca),
                   share_module=args.share_module)
