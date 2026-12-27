#!/usr/bin/env python3
"""Check that the staff shell keeps unfinished Share and Sign work from any start page (ADR 0027).

Runs the real shell.js against loopback pages with small stand-ins for the Share and Sign modules.
It does not test the modules, Auth or any network. Requires external Playwright and Chromium.
"""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import threading
from urllib.parse import parse_qs

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
PLACES = {
    "/app/": "Home", "/app/search": "Search", "/app/sign": "Sign", "/app/sign/drafts": "Drafts",
    "/app/share": "Share", "/app/share/sent": "Sent", "/app/settings": "Settings", "/app/profile": "Profile",
}
APPS = {"/app/share": "share", "/app/sign": "sign"}
# The policy that the app sends with every page. services/app/tests/it/main.rs checks the app's copy.
CSP = ("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; "
       "frame-ancestors 'none'; base-uri 'none'; form-action 'self'")


class State:
    session = "first"
    signed_in = True
    broken_boot = False
    plugin_requests = ()
    tools = False


# The real markup of the right strip is in router.rs; the shell needs these parts of it.
TOOLS = ("<section class='tool-panel' id='tool-record' aria-label='Record' hidden><div class='product-panel-heading'>"
         "<h2 tabindex='-1'>Record</h2></div><p data-status></p></section><aside class='tool-strip' hidden>"
         "<button type='button' class='strip-toggle'></button><ul class='strip-app-tools'><li><button type='button' "
         "class='strip-button' aria-controls='tool-record'><span>Record</span></button></li></ul><div class='strip-item-tools'></div></aside>")
ITEM = ("<div class='product-grid'><section class='product-preview'></section><section class='product-panel product-tools' "
        "data-product-tabs='item'><h2>Tools</h2><details open data-product-tab><summary>Fields</summary>Kind</details>"
        "<details data-product-tab><summary>Plugins</summary><p><a href='/app/plugins?app=sign' target='_blank' "
        "rel='noopener noreferrer'>Plugins for Sign (opens in a new tab)</a></p></details></section></div>")


def render(path, state, query=""):
    links = "".join(f"<li><a href='{href}'>{name}</a></li>" for href, name in PLACES.items())
    main = f"<h1>{PLACES[path]}</h1>"
    if path == "/app/":
        main += "<ul><li><a href='/app/sign'>Request signatures</a></li></ul>"
    if path in APPS:
        app = APPS[path]
        main += (f"<form data-guard><input id='{app}-note'></form><p id='{app}-booted'></p>"
                 f"<script type='module' src='{path}/boot.js'></script>")
    if state.tools and path == "/app/sign":
        main += ITEM
    if path == "/app/search":
        main += f"<form method='post' action='/app/search' class='list-filter'><input name='q'><button>Search</button></form><p id='found'>{query}</p>"
    if path == "/app/share/sent":
        main += "<time datetime='2026-12-17T23:30:00Z' data-local>2026-12-17 23:30 UTC</time>"
    if path == "/app/settings":
        main += "<form data-guard><input id='setting'></form>"
    return (f"<!doctype html><html lang='en'><head><title>{PLACES[path]}</title><script src='/app/shell.js' defer></script></head><body>"
            f"<p id='update' hidden><button id='update-now'></button></p><p id='net' role='status'></p>"
            f"<div class='staff-shell' data-session-tag='{state.session}'><nav class='app-rail' data-rail='open' data-rail-kind='list'>"
            f"<button type='button' class='rail-toggle' hidden><span class='rail-label'>Menu</span></button><ul>{links}"
            f"<li><nav aria-label='Places'><ul><li><a href='/app/sign'>New request</a></li></ul></nav></li></ul></nav>"
            f"<main id='main' tabindex='-1'>{main}</main>{TOOLS if state.tools else ''}</div></body></html>")


def serve(state):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def reply(self, code, body, kind="text/html; charset=utf-8"):
            body = body.encode()
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Security-Policy", CSP)
            if self.headers.get("X-Linchpin-Navigation") == "1":
                self.send_header("X-Linchpin-Session-Tag", state.session)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if self.path == "/app/shell.js":
                return self.reply(200, (ROOT / "services/app/assets/shell.js").read_text(), "text/javascript")
            if self.path == "/app/shell.css":
                return self.reply(200, (ROOT / "services/app/assets/shell.css").read_text(), "text/css")
            if self.path == "/app/capture/tool.js":
                return self.reply(200, "export const mountRecorder = (tool, shell) => { tool.querySelector('p').textContent = 'mounted'; "
                                  "shell.button.firstChild.textContent = 'Recording 0:01'; document.body.dataset.captureBusy = 'true'; "
                                  "return () => { delete document.body.dataset.captureBusy; }; };", "text/javascript")
            if self.path == "/app/sw.js":
                return self.reply(200, "// The worker's own behaviour is not under test.", "text/javascript")
            for path, app in APPS.items():
                if self.path == path + "/boot.js":
                    if state.broken_boot:
                        return self.reply(503, "", "text/javascript")
                    return self.reply(200, f"document.getElementById('{app}-booted').textContent += 'booted';", "text/javascript")
            if self.path.startswith("/app/plugins"):
                state.plugin_requests += ((self.path, self.headers.get("Referer")),)
                return self.reply(200, "<!doctype html><h1>Plugins for Sign</h1>")
            if self.path not in PLACES:
                return self.reply(404, "")
            if not state.signed_in:
                return self.reply(401, "<!doctype html><h1>Sign in to Linchpin</h1>")
            self.reply(200, render(self.path, state))

        def do_POST(self):
            form = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
            assert self.path == "/app/search", self.path
            self.reply(200, render(self.path, state, form["q"][0]))

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def go(page, name):
    page.get_by_role("link", name=name, exact=True).click()
    page.get_by_role("heading", level=1, name=name, exact=True).wait_for()


def note(page, app):
    return page.locator(f"#{app}-note").input_value()


def unfinished(page, origin, start="/app/"):
    """Unfinished Share and Sign work, reached from `start` without a page load."""
    page.goto(origin + start)
    page.evaluate("window.sameDocument = true")
    for name, app in (("Share", "share"), ("Sign", "sign")):
        if page.locator("h1").inner_text() != name:
            go(page, name)
        page.locator(f"#{app}-booted").get_by_text("booted", exact=True).wait_for()
        page.locator(f"#{app}-note").fill(f"{app} work")


def each_start_page(page, origin, _state):
    for start in PLACES:
        unfinished(page, origin, start)
        for name, app in (("Share", "share"), ("Sign", "sign"), ("Share", "share")):
            go(page, name)
            assert page.locator("#main").evaluate("e => e === document.activeElement"), f"focus after a switch from {start}"
            assert note(page, app) == f"{app} work", f"{app} from {start}"
            assert page.locator(f"#{app}-booted").inner_text() == "booted", "a module starts once"
        go(page, "Home")
        page.go_back()
        page.get_by_role("heading", level=1, name="Share", exact=True).wait_for()
        assert note(page, "share") == "share work" and page.evaluate("window.sameDocument")
        # A reload would lose the work, so the browser must ask.
        assert page.evaluate("!dispatchEvent(new Event('beforeunload', {cancelable: true}))")


def search_keeps_work(page, origin, _state):
    unfinished(page, origin)
    go(page, "Search")
    page.locator("[name=q]").fill("synthetic client")
    page.keyboard.press("Enter")
    page.locator("#found").get_by_text("synthetic client").wait_for()
    assert page.url == origin + "/app/search", "the search text must not be in the URL"
    go(page, "Sign")
    assert note(page, "sign") == "sign work"


def ended_session_discards_work(page, origin, state):
    for change in ("replaced", "signed out"):
        state.session, state.signed_in = "first", True
        unfinished(page, origin)
        if change == "replaced":
            state.session = "second"
        else:
            state.signed_in = False
        with page.expect_navigation(wait_until="load"):
            page.get_by_role("link", name="Share", exact=True).click()
        assert not page.evaluate("window.sameDocument"), "a new session needs a new document"
        assert page.locator("#share-note").count() == 0 or note(page, "share") == "", change


def lost_connection_shows_nothing(page, origin, _state):
    unfinished(page, origin)
    page.context.set_offline(True)
    page.get_by_role("link", name="Share", exact=True).click()
    page.locator("#net").get_by_text("Cannot open that workspace.", exact=False).wait_for()
    assert page.locator("h1").inner_text() == "Sign" and note(page, "sign") == "sign work"
    page.context.set_offline(False)
    go(page, "Share")
    assert note(page, "share") == "share work"


def other_forms_block_a_switch(page, origin, _state):
    page.goto(origin + "/app/settings")
    page.locator("#setting").fill("changed")
    page.get_by_role("link", name="Share", exact=True).click()
    page.locator("#net").get_by_text("Finish or discard the current form", exact=False).wait_for()
    assert page.locator("#setting").input_value() == "changed"


def failed_start_offers_a_new_tab(page, origin, state):
    state.broken_boot = True
    page.goto(origin + "/app/")
    page.get_by_role("link", name="Share", exact=True).click()
    link = page.get_by_role("link", name="Open Share in a new tab")
    link.wait_for()
    assert link.get_attribute("href") == "/app/share"


def unfinished_work_is_visible(page, origin, _state):
    unfinished(page, origin)
    share = page.get_by_role("link", name="Share", exact=True)
    sign = page.get_by_role("link", name="Sign", exact=True)
    assert share.get_attribute("title") == "Unfinished work" and sign.get_attribute("title") is None, "only work out of view is marked"
    go(page, "Home")
    assert sign.get_attribute("title") == "Unfinished work"
    kept = page.get_by_role("region", name="Continue").get_by_role("link")
    assert kept.count() == 2
    kept.filter(has_text="Untitled share").click()
    page.get_by_role("heading", level=1, name="Share", exact=True).wait_for()
    assert note(page, "share") == "share work" and page.evaluate("window.sameDocument")
    page.goto(origin + "/app/")
    assert page.get_by_role("region", name="Continue").count() == 0, "nothing is kept after a page load"


def new_work_asks_first(page, origin, _state):
    asked = []
    page.on("dialog", lambda dialog: asked.append(dialog.type))
    dialog = page.get_by_role("dialog", name="Continue or start new?")
    # Both ways to start a request, with old work kept, and once more from the open request.
    for start, label in (("Home", "Request signatures"), ("Search", "New request"), (None, "New request")):
        unfinished(page, origin)
        if start:
            go(page, start)
        page.get_by_role("link", name=label, exact=True).click()
        text = dialog.inner_text()
        assert "signature request \u201cUntitled request\u201d" in text and "share \u201cUntitled share\u201d" in text, "name all that is lost"
        page.keyboard.press("Escape")
        assert dialog.count() == 0 and page.locator("h1").inner_text() == (start or "Sign")
        page.get_by_role("link", name=label, exact=True).click()
        dialog.get_by_role("button", name="Continue", exact=False).click()
        page.get_by_role("heading", level=1, name="Sign", exact=True).wait_for()
        assert note(page, "sign") == "sign work" and page.evaluate("window.sameDocument")
        if start:
            go(page, start)
        page.get_by_role("link", name=label, exact=True).click()
        with page.expect_navigation(wait_until="load"):
            dialog.get_by_role("button", name="Start new").click()
        assert page.url == origin + "/app/sign" and note(page, "sign") == "" and not page.evaluate("window.sameDocument")
        assert not asked, "the browser must not ask a second time"
    # With nothing to lose, a new request opens at once.
    page.get_by_role("link", name="New request").click()
    page.locator("#sign-booted").get_by_text("booted", exact=True).wait_for()
    assert dialog.count() == 0 and not asked


def times_are_local(page, origin, _state):
    # The test browser is in Tokyo, where this time is already the next day.
    page.goto(origin + "/app/share/sent")
    shown = page.locator("time").inner_text()
    assert "18" in shown and "8:30" in shown and page.locator("time").get_attribute("title") == "2026-12-17 23:30 UTC", shown
    go(page, "Home")
    go(page, "Sent")
    assert page.locator("time").inner_text() == shown, "a switch in memory shows the same time"


def closed_rail_has_places(page, origin, _state):
    page.set_viewport_size({"width": 1366, "height": 768})
    page.goto(origin + "/app/sign")
    page.add_style_tag(url="/app/shell.css")
    page.locator(".rail-toggle").click()
    page.locator(".app-rail[data-rail=closed]").wait_for()
    place = page.locator(".app-rail li nav a")
    assert place.is_visible(), "an app's places are one click away"
    # The label that the server gives the Settings places. There are too many for the closed rail.
    label = "(nav, label) => nav.setAttribute('aria-label', label)"
    page.locator(".app-rail li nav").evaluate(label, "Admin sections")
    place.wait_for(state="hidden")
    page.locator(".app-rail li nav").evaluate(label, "Sign")
    place.wait_for()
    page.set_viewport_size({"width": 390, "height": 844})
    place.wait_for(state="hidden")
    # The rail choice is not work. Remove it, so that the storage check after each case stays strict.
    page.evaluate("sessionStorage.removeItem('linchpin-rail-list')")


def right_strip(page, origin, state):
    state.tools = True
    page.goto(origin + "/app/")
    page.evaluate("window.sameDocument = true")
    record = page.locator(".strip-app-tools button")
    record.get_by_text("Recording 0:01").wait_for()
    # A recording keeps its tool and its state while the person uses other apps.
    for name in ("Sign", "Settings", "Sign"):
        go(page, name)
        assert record.inner_text() == "Recording 0:01" and page.evaluate("window.sameDocument")
        # The open item's tools are below the separator, and leave with their page.
        fields = page.locator(".strip-item-tools").get_by_role("button", name="Fields")
        assert fields.count() == (1 if name == "Sign" else 0), name
    # One tool is open at a time.
    record.click()
    assert page.locator("#tool-record").is_visible() and page.locator(".product-tools").is_hidden()
    fields.click()
    assert page.locator("#tool-record").is_hidden() and page.locator(".product-tools").is_visible()
    assert page.evaluate("!dispatchEvent(new Event('beforeunload', {cancelable: true}))"), "leaving asks first"
    # New work needs a page load, which would end the recording.
    page.get_by_role("link", name="New request").click()
    page.locator("#net").get_by_text("Finish the recording before you start new work.").wait_for()
    assert page.evaluate("window.sameDocument")
    # Another session ends the recording.
    state.session = "second"
    with page.expect_navigation(wait_until="load"):
        page.get_by_role("link", name="Share", exact=True).click()
    assert not page.evaluate("window.sameDocument")


def plugins_learn_nothing(page, origin, state):
    state.tools = True
    page.goto(origin + "/app/sign")
    page.locator("#sign-note").fill("synthetic private note")
    page.locator(".strip-item-tools").get_by_role("button", name="Plugins").press("Enter")
    with page.expect_popup() as opened:
        page.get_by_role("link", name="Plugins for Sign").press("Enter")
    plugins = opened.value
    plugins.get_by_role("heading", name="Plugins for Sign").wait_for()
    # The plugin page gets no address and no window of the open item.
    assert state.plugin_requests == (("/app/plugins?app=sign", None),), state.plugin_requests
    assert plugins.evaluate("[document.referrer, window.opener, sessionStorage.length]") == ["", None, 0]
    plugins.close()
    assert page.locator("#sign-note").input_value() == "synthetic private note"


def a_published_share_keeps_its_tools(page, origin, state):
    state.tools = True
    page.set_viewport_size({"width": 390, "height": 800})
    page.goto(origin + "/app/sign")
    page.add_style_tag(url="/app/shell.css")
    # The real script makes the openers. The page then gets the state of a published share.
    page.evaluate("""() => {
        const grid = document.querySelector('.product-grid'), tools = grid.querySelector('.product-panel-open');
        const setup = tools.cloneNode(true);
        setup.id = 'setup-opener';
        setup.setAttribute('aria-controls', 'share-workspace-body');
        tools.before(setup);
        const share = document.createElement('div');
        share.id = 'share-compose';
        share.dataset.step = 'result';
        grid.replaceWith(share);
        share.append(grid);
    }""")
    assert page.locator("#setup-opener").is_hidden()
    page.locator(".product-panel-open:not(#setup-opener)").click()
    page.get_by_role("tab", name="Plugins").click()
    assert page.get_by_role("link", name="Plugins for Sign").is_visible()


CASES = [unfinished_work_is_visible, new_work_asks_first, each_start_page, search_keeps_work, ended_session_discards_work, lost_connection_shows_nothing,
         other_forms_block_a_switch, failed_start_offers_a_new_tab, times_are_local, closed_rail_has_places, right_strip,
         plugins_learn_nothing, a_published_share_keeps_its_tools]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chromium", required=True)
    args = parser.parse_args()
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=args.chromium)
        for case in CASES:
            state = State()
            server = serve(state)
            context = browser.new_context(timezone_id="Asia/Tokyo", locale="en-CA")
            page = context.new_page()
            page.set_default_timeout(30000)
            errors = []
            page.on("pageerror", lambda error: errors.append(str(error)))
            page.on("dialog", lambda dialog: dialog.accept())
            case(page, f"http://127.0.0.1:{server.server_port}", state)
            assert not errors, errors
            stored = page.evaluate("async () => localStorage.length + sessionStorage.length + (await caches.keys()).length")
            assert stored == 0, "work must not reach browser storage"
            context.close()
            server.shutdown()
            print(f"ok {case.__name__}")
        browser.close()


if __name__ == "__main__":
    main()
