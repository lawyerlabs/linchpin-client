"""Exercise the synthetic personal-AI fixture through real browser navigation."""
import argparse
import runpy
import tempfile
from pathlib import Path
from urllib.parse import parse_qs, urlparse

from playwright.sync_api import expect, sync_playwright

draft = runpy.run_path(str(Path(__file__).with_name("test-draft-browser.py")))
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("port", type=int)
parser.add_argument("evidence", type=Path)
parser.add_argument("--chromium")
args = parser.parse_args()
args.evidence.mkdir(parents=True, exist_ok=True)
origin = draft["ORIGIN"]

with tempfile.TemporaryDirectory() as folder, sync_playwright() as playwright:
    port = draft["free_port"]()
    key = draft["serve_tls"](port, args.port, Path(folder), lambda _: None)
    host = draft["HOST"]
    browser = playwright.chromium.launch(executable_path=args.chromium, args=[
        f"--ignore-certificate-errors-spki-list={key}",
        f"--host-resolver-rules=MAP {host}:443 127.0.0.1:{port}, MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
        "--no-proxy-server",
    ])
    for width in [1550, 900, 390]:
        context = browser.new_context(viewport={"width": width, "height": 920}, service_workers="block")
        context.add_cookies([{"name":"__Host-auth-session", "value":draft["SESSION"], "url":origin + "/", "secure":True, "sameSite":"Strict"}])
        page = context.new_page()
        page.set_default_timeout(10000)
        def provider(route):
            parsed = urlparse(route.request.url)
            state = parse_qs(parsed.query)["state"][0]
            route.fulfill(status=302, headers={"Location": f"{origin}/app/settings/ai/openrouter/callback?state={state}&code=synthetic-code"}, body="")
        page.route("https://openrouter.ai/auth*", provider)
        page.goto(origin + "/app/settings")
        page.get_by_role("link", name="AI connections", exact=True).click()
        expect(page.get_by_role("heading", name="AI connections", exact=True)).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth"), "collapsed connection table overflows"
        local = page.get_by_role("row").filter(has_text="Firm Local")
        shared = page.get_by_role("row").filter(has_text="Firm Shared")
        expect(shared.locator('input[type="password"]')).to_have_count(0)
        local.get_by_text("Configure", exact=True).click()
        assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth"), "expanded connection form overflows"
        local.get_by_label("Personal key").fill("synthetic-personal-key")
        local.get_by_role("button", name="Connect", exact=True).click()
        expect(page.get_by_role("row").filter(has_text="Firm Local").get_by_text("Saved", exact=False)).to_be_visible()
        assert "synthetic-personal-key" not in page.content()
        page.get_by_role("row").filter(has_text="Firm Local").get_by_role("button", name="Disconnect", exact=True).click()
        page.get_by_role("button", name="Sign in with OpenRouter", exact=True).click()
        expect(page.get_by_role("link", name="Continue to OpenRouter", exact=True)).to_be_visible()
        assert "openrouter.ai" not in page.content()
        page.get_by_role("link", name="Continue to OpenRouter", exact=True).click()
        page.wait_for_url(origin + "/app/settings/ai/openrouter/finish")
        assert "synthetic-code" not in page.url and "synthetic-code" not in page.content()
        page.get_by_role("button", name="Continue", exact=True).click()
        page.wait_for_url(origin + "/app/settings/ai")
        expect(page.get_by_role("row").filter(has_text="OpenRouter").get_by_text("Saved", exact=False)).to_be_visible()
        assert "synthetic-code" not in page.content()
        page.screenshot(path=args.evidence / f"personal-ai-{width}.png", full_page=True)
        page.get_by_role("row").filter(has_text="OpenRouter").get_by_role("button", name="Disconnect", exact=True).click()
        print(f"Verified {width}px", flush=True)
        context.close()
    browser.close()
