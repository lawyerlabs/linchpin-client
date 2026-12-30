"""Run against the synthetic ASSISTANT_BROWSER_PORT fixture with the real service."""
import argparse
import os
import runpy
import tempfile
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

draft = runpy.run_path(str(Path(__file__).with_name("test-draft-browser.py")))
origin = draft["ORIGIN"]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("port", type=int)
parser.add_argument("evidence", type=Path)
parser.add_argument("--chromium")
parser.add_argument("--document", required=True, help="Synthetic Draft ID from the fixture")
args = parser.parse_args()
args.evidence.mkdir(parents=True, exist_ok=True)


def open_panel(page):
    tool = page.locator(".tool-strip").get_by_role("button", name="Assistant", exact=True)
    if not page.locator("#tool-assistant").is_visible():
        if tool.is_visible():
            tool.click()
        else:
            page.get_by_role("button", name="More", exact=True).click()
            page.get_by_role("button", name="Assistant", exact=True).filter(visible=True).first.click()
    expect(page.locator("#tool-assistant")).to_be_visible()
    expect(page.locator('a[href="/app/chat"]')).to_have_count(0)
    panel = page.frame_locator('iframe[title="Assistant chat"]')
    expect(panel.get_by_role("textbox", name="Question")).to_be_visible()
    return panel


def check(page, width):
    page.goto(origin + "/app/")
    panel = open_panel(page)
    panel.get_by_role("button", name="Start new chat", exact=True).click()
    question = panel.get_by_role("textbox", name="Question")
    question.fill("How many days of notice?")
    question.press("Tab")
    send = panel.get_by_role("button", name="Send", exact=True)
    expect(send).to_be_focused()
    send.press("Enter")
    expect(panel.get_by_text("The notice is 30 days [1]", exact=True)).to_be_visible()
    if width == 1550:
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
        }""", args.document)
        page.wait_for_url(origin + "/app/draft/open")
        expect(page.locator("#draft-editor")).to_have_count(1)
        expect(page.locator("#tool-assistant")).to_have_count(1)
        panel = open_panel(page)
        expect(panel.get_by_text("The notice is 30 days [1]", exact=True)).to_be_visible()
    panel.get_by_text("Review sample excerpts", exact=True).click()
    expect(panel.get_by_text("Clause 12 requires 30 days’ written notice.", exact=True)).to_be_visible()
    frame = page.locator('iframe[title="Assistant chat"]').element_handle().content_frame()
    for view in [page, frame]:
        assert view.evaluate("document.documentElement.scrollWidth <= innerWidth")
    snapshot = page.locator("body").aria_snapshot() + "\n" + frame.locator("body").aria_snapshot()
    assert "Question" in snapshot and "30 days" in snapshot
    (args.evidence / f"assistant-{width}.txt").write_text(snapshot)
    page.screenshot(path=args.evidence / f"assistant-{width}.png", full_page=True)

    def click(label):
        panel.get_by_role("button", name=label, exact=True).click()

    def copies():
        panel.get_by_role("link", name="View private copies").click()
        expect(panel.get_by_role("heading", name="Private copies")).to_be_visible()

    if not os.environ.get("LINCHPIN_TEST_ASSISTANT_PROTECTED_EXECUTABLE"):
        expect(panel.get_by_role("link", name="View private copies")).to_have_count(0)
        click("Start new chat")
        expect(panel.get_by_text("The notice is 30 days [1]", exact=True)).to_have_count(0)
        return

    click("Save private copy")
    expect(panel.get_by_text("Saved a private copy.")).to_be_visible()
    click("Start new chat")
    copies()
    query = panel.get_by_role("searchbox")
    query.fill("nonmatchingfixture")
    click("Search private copies")
    expect(panel.get_by_text("No matching private copies.")).to_be_visible()
    query.fill("notice")
    click("Search private copies")
    click("Resume")
    expect(panel.get_by_text("The notice is 30 days [1]", exact=True)).to_be_visible()
    copies()
    panel.get_by_text("Branch or regenerate", exact=True).click()
    panel.get_by_role("spinbutton").fill("1")
    click("Prepare regeneration")
    expect(question).to_have_value("How many days of notice?")
    expect(panel.get_by_text("The notice is 30 days [1]", exact=True)).to_have_count(0)
    copies()
    click("Delete…")
    click("Delete private copy")
    expect(panel.get_by_text("No private copies for this sample.")).to_be_visible()
    panel.get_by_role("link", name="Back to Assistant chat").click()
    click("Start new chat")
    expect(panel.get_by_text("The notice is 30 days [1]", exact=True)).to_have_count(0)

    if width == 1550 and os.environ.get("LINCHPIN_CHAT_DRAFT_CONTEXT") == "1":
        picker = page.locator('select[form="draft-assistant-field"]')
        expect(picker).to_have_count(1)
        draft["tool"](page, "To finish")
        page.get_by_text("Assistant context", exact=True).click()
        picker.select_option("deponent_name")
        page.get_by_role("button", name="Review saved field in Assistant").click()
        panel = open_panel(page)
        expect(panel.get_by_text("Synthetic Deponent", exact=True)).to_be_visible()
        expect(panel.get_by_role("link", name="View private copies")).to_have_count(0)
        question.fill("What is the selected name?")
        click("Send")
        panel.get_by_text("Use the latest answer in Draft", exact=True).click()
        panel.get_by_label("Proposed wording").fill("Reviewed synthetic wording")
        click("Review proposal")
        expect(panel.get_by_label("Wording to append")).to_have_value("Reviewed synthetic wording")
        click("Append to saved Draft")
        expect(panel.get_by_role("status")).to_contain_text("appended to the saved Draft")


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
        page.set_default_timeout(10000)
        check(page, width)
        print(f"Verified {width}px", flush=True)
        context.close()
    browser.close()
