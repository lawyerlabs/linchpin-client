"""Exercise the isolated staff test server. Run with Playwright and the Draft browser test dependencies."""
import argparse
import os
from pathlib import Path
import runpy
import tempfile

from playwright.sync_api import expect, sync_playwright

draft = runpy.run_path(str(Path(__file__).with_name("test-draft-browser.py")))
origin = draft["ORIGIN"]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("port", type=int, help="Loopback CHAT_BROWSER_PORT of the draft_editor test")
parser.add_argument("evidence", type=Path)
parser.add_argument("--chromium")
parser.add_argument("--private-copies", action="store_true", help="Use only with an empty synthetic pilot database")
args = parser.parse_args()
args.evidence.mkdir(parents=True, exist_ok=True)


def capture(page, name):
    body = page.locator("body")
    text = body.aria_snapshot()
    (args.evidence / f"{name}.txt").write_text(text)
    page.screenshot(path=args.evidence / f"{name}.png", full_page=True)
    assert "textbox" in text or (name == "draft" and "Assistant" in text)
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")


def send(page, question, marker):
    field = page.get_by_role("textbox", name="Question")
    field.fill(question)
    field.press("Tab")
    button = page.get_by_role("button", name="Send", exact=True)
    expect(button).to_be_focused()
    button.press("Enter")
    for _ in range(10):
        check = page.get_by_role("button", name="Check answer")
        if not check.count():
            break
        check.click()
        if page.get_by_text(marker, exact=True).count():
            break
    expect(page.get_by_text(marker, exact=True)).to_be_visible()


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
        context.add_cookies([{"name": "__Host-auth-session", "value": draft["SESSION"], "url": origin + "/", "secure": True}])
        page = context.new_page()
        page.set_default_timeout(15000)
        page.goto(origin + "/app/chat")
        page.get_by_role("button", name="Clear chat").click()
        capture(page, f"empty-{width}")
        page.get_by_role("textbox", name="Question").fill("notice")
        page.get_by_role("button", name="Find in sample").click()
        expect(page.get_by_role("link", name="Open match [1]")).to_be_visible()
        send(page, "How much notice is required?", "30 days [1]")
        send(page, "Which clause says that?", "Clause 12 requires written notice [1].")
        page.locator('a[href="#passage-1"]').last.click()
        expect(page.locator("#passage-1 blockquote")).to_be_visible()
        capture(page, f"cited-{width}")
        if width == 1550:
            page.get_by_role("textbox", name="Question").fill("Review next")
            page.get_by_role("button", name="Keep question").click()
            page.evaluate("""id => {
                const form = document.createElement("form");
                form.action = "/app/draft/open";
                form.method = "post";
                const field = document.createElement("input");
                field.name = "id";
                field.value = id;
                form.append(field);
                document.body.append(form);
                form.submit();
            }""", os.environ["CHAT_DOCUMENT"])
            page.wait_for_url(origin + "/app/draft/open")
            draft["tool"](page, "Assistant")
            panel = page.frame_locator('iframe[title="Temporary chat"]')
            expect(panel.get_by_role("textbox", name="Question")).to_have_value("Review next")
            expect(panel.get_by_text("Clause 12 requires written notice [1].", exact=True)).to_be_visible()
            frame = page.frame(url=origin + "/app/chat/panel")
            (args.evidence / "draft-panel.txt").write_text(frame.locator("body").aria_snapshot())
            capture(page, "draft")
            draft["tool"](page, "Assistant")
            expect(page.locator(".tool-strip").get_by_role("button", name="Assistant", exact=True)).to_be_focused()
            page.goto(origin + "/app/chat")
            expect(page.get_by_role("textbox", name="Question")).to_have_value("Review next")
            page.get_by_label("Sample for new chat").select_option("versions-v1-v2-p2")
            page.get_by_role("button", name="Start new chat").click()
            send(page, "/compare", "30 days [1] versus 45 days [2]")
            expect(page.locator('a[href="#passage-2"]')).to_be_visible()
            expect(page.get_by_role("table", name="Compare original wording")).to_be_visible()
            page.get_by_text("Last answer · No feedback yet").click()
            page.get_by_role("button", name="Helpful", exact=True).click()
            expect(page.get_by_text("Last answer · Helpful")).to_be_visible()
            capture(page, "comparison")
        if args.private_copies:
            page.get_by_role("button", name="Save private copy", exact=True).click()
            expect(page.get_by_text("Private copy saved.", exact=False)).to_be_visible()
            page.get_by_role("button", name="Clear chat", exact=True).click()
            page.get_by_role("button", name="View private copies").click()
            row = page.locator("details").filter(has_text="expires ").filter(has_text="Delete private copy").last
            row.locator("summary").click()
            capture(page, f"saved-{width}")
            row.get_by_role("button", name="Delete private copy").click()
            page.get_by_role("button", name="View private copies").click()
            expect(page.get_by_text("No private copies.")).to_be_visible()
        context.close()
        print(f"Verified {width}px")
    browser.close()
