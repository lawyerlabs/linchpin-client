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
        assert page.goto(origin + "/app/admin").status == 403
        page.goto(origin + "/app/settings#recordings")
        main = page.get_by_role("main")
        expect(main.locator("form")).to_have_count(0)
        recordings = main.get_by_role("link", name="My recordings", exact=True)
        expect(recordings).to_be_visible()
        main.screenshot(path=args.evidence / f"settings-{width}.png")
        (args.evidence / f"settings-{width}.txt").write_text(main.aria_snapshot())
        recordings.focus()
        page.keyboard.press("Enter")
        keep = page.get_by_label("Keep audio for")
        expect(keep).to_be_visible()
        page.wait_for_load_state("load")
        page.evaluate("document.fonts.ready")
        expect(main.get_by_text("A shorter time deletes older audio", exact=False)).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
        save = main.get_by_role("button", name="Save", exact=True)
        assert keep.evaluate("""select => {
            const field = select.getBoundingClientRect();
            const button = select.form.querySelector('button').getBoundingClientRect();
            return field.right <= button.left && field.top < button.bottom && field.bottom > button.top;
        }"""), "Save must align with the retention selector"
        main.screenshot(path=args.evidence / f"recordings-{width}.png")
        (args.evidence / f"recordings-{width}.txt").write_text(main.aria_snapshot())
        page.go_back()
        expect(recordings).to_be_focused()
        recordings.click()
        days = "30" if keep.input_value() != "30" else "90"
        keep.select_option(days)
        with page.expect_navigation():
            save.click()
        expect(keep).to_have_value(days)
        main.get_by_role("link", name="Back to Settings").click()
        page.get_by_role("link", name="My AI connections", exact=True).click()
        expect(page.get_by_role("heading", name="My AI connections", exact=True)).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth"), "collapsed connection table overflows"
        local = page.get_by_text("Custom endpoint · Firm Local", exact=True).locator("..")
        shared = page.get_by_text("Custom endpoint · Firm Shared", exact=True).locator("..")
        expect(shared.locator('input[type="password"]')).to_have_count(0)
        local.locator("summary").click()
        assert page.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth"), "expanded connection form overflows"
        local.get_by_label("Personal key").fill("synthetic-personal-key")
        with page.expect_request(lambda req: req.url.endswith("/app/settings/ai") and req.method == "POST") as sent:
            local.get_by_role("button", name="Refresh models for Firm Local", exact=True).click()
        assert parse_qs(sent.value.post_data) == {"action": ["discover_models"], "endpoint_id": ["firm_a"]}
        expect(page.get_by_text("Approved models: model-a", exact=True)).to_be_visible()
        local = page.get_by_text("Custom endpoint · Firm Local", exact=True).locator("..")
        local.locator("summary").click()
        local.get_by_label("Personal key").fill("synthetic-personal-key")
        local.get_by_role("button", name="Add connection", exact=True).click()
        expect(page.get_by_role("row").filter(has_text="Firm Local").get_by_text("Selected", exact=True)).to_be_visible()
        assert "synthetic-personal-key" not in page.content()
        page.get_by_label("Personal spending limit (USD)").fill("1.25")
        page.get_by_role("button", name="Save limit", exact=True).click()
        expect(page.get_by_text("USD 1.25", exact=True)).to_be_visible()
        page.wait_for_load_state("load")
        page.evaluate("document.fonts.ready")
        rows = page.locator('table[aria-labelledby="usage"] tbody tr')
        assert rows.count() == 6
        for row in rows.all():
            assert row.evaluate("""row => {
                const [label, value] = Array.from(row.cells, cell => cell.getBoundingClientRect());
                return label.width > 0 && value.width > 0 && label.right <= value.left;
            }"""), "usage value stacked below label"
        page.get_by_role("button", name="Sign in with OpenRouter", exact=True).click()
        expect(page.get_by_role("link", name="Continue to OpenRouter", exact=True)).to_be_visible()
        assert "openrouter.ai" not in page.content()
        page.get_by_role("link", name="Continue to OpenRouter", exact=True).click()
        page.wait_for_url(origin + "/app/settings/ai/openrouter/finish")
        assert "synthetic-code" not in page.url and "synthetic-code" not in page.content()
        page.get_by_role("button", name="Continue", exact=True).click()
        page.wait_for_url(origin + "/app/settings/ai")
        expect(page.get_by_role("row").filter(has_text="OpenRouter").get_by_text("Selected", exact=True)).to_be_visible()
        expect(page.get_by_role("row").filter(has_text="Firm Local").get_by_text("Saved", exact=True)).to_be_visible()
        assert "synthetic-code" not in page.content()
        expect(page.get_by_role("button", name="Sign in with OpenRouter")).to_have_count(0)
        page.locator('summary[aria-label^="Edit OpenRouter"]').click()
        page.get_by_label("New OpenRouter model").select_option("vendor/model-b")
        page.get_by_role("button", name="Change model", exact=True).click()
        selected = page.get_by_role("row").filter(has_text="OpenRouter").filter(has_text="vendor/model-b")
        expect(selected.get_by_text("Selected", exact=True)).to_be_visible()
        expect(page.get_by_role("row").filter(has_text="OpenRouter")).to_have_count(1)
        page.screenshot(path=args.evidence / f"personal-ai-{width}.png", full_page=True)
        page.locator("#usage").evaluate("el => el.scrollIntoView()")
        page.screenshot(path=args.evidence / f"usage-{width}.png")
        page.goto(origin + "/app/")
        tool = page.locator(".tool-strip").get_by_role("button", name="Assistant", exact=True)
        if tool.is_visible():
            tool.click()
        else:
            page.get_by_role("button", name="More", exact=True).click()
            page.get_by_role("button", name="Assistant", exact=True).filter(visible=True).first.click()
        panel = page.frame_locator('iframe[title="Assistant chat"]')
        expect(panel.get_by_label("Connection and model")).to_have_count(0)
        panel.get_by_text("Change task and model", exact=True).click()
        picker = panel.get_by_role("radio", name="Writer", exact=False)
        expect(picker).to_be_visible()
        picker.check()
        panel.get_by_role("button", name="Switch task", exact=True).click()
        expect(panel.get_by_text("Writer · External · OpenRouter · vendor/model-b", exact=True).first).to_be_visible()
        expect(panel.get_by_role("radio", name="Writer")).to_have_count(0)
        page.screenshot(path=args.evidence / f"task-picker-{width}.png")
        page.goto(origin + "/app/settings/ai")
        expect(page.get_by_role("row").filter(has_text="OpenRouter").get_by_text("Selected", exact=True)).to_be_visible()
        page.get_by_role("row").filter(has_text="Firm Local").get_by_role("button", name="Use Firm Local").click()
        expect(page.get_by_role("row").filter(has_text="Firm Local").get_by_text("Selected", exact=True)).to_be_visible()
        for provider in ["Firm Local", "OpenRouter"]:
            row = page.get_by_role("row").filter(has_text=provider)
            row.get_by_role("button", name=f"Remove {provider}").click()
            expect(page.get_by_role("heading", name="Remove connection?")).to_be_visible()
            page.get_by_role("link", name="Cancel").click()
            expect(row).to_be_visible()
            row.get_by_role("button", name=f"Remove {provider}").click()
            page.get_by_role("button", name="Remove connection", exact=True).click()
            expect(row).to_have_count(0)
        print(f"Verified {width}px", flush=True)
        context.close()
    browser.close()
