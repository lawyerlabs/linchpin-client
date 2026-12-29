"""Exercise the isolated staff test server. Run with Playwright and the Draft browser test dependencies."""
import argparse
import os
import runpy
import tempfile
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

draft = runpy.run_path(str(Path(__file__).with_name("test-draft-browser.py")))
origin = draft["ORIGIN"]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("port", type=int, help="Loopback CHAT_BROWSER_PORT of the draft_editor test")
parser.add_argument("evidence", type=Path)
parser.add_argument("--chromium")
parser.add_argument("--model-switch", action="store_true", help="Require an alternate synthetic loopback model named alternate")
parser.add_argument("--private-copies", action="store_true", help="Use only with an empty synthetic pilot database")
args = parser.parse_args()
args.evidence.mkdir(parents=True, exist_ok=True)


def capture(page, name):
    text = page.locator("body").aria_snapshot()
    frame = page.locator('iframe[title="Temporary chat"]').element_handle().content_frame()
    assert frame is not None
    panel_text = frame.locator("body").aria_snapshot()
    (args.evidence / f"{name}.txt").write_text(text + "\n\nAssistant panel\n" + panel_text)
    page.screenshot(path=args.evidence / f"{name}.png", full_page=True)
    assert "textbox" in panel_text
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert frame.evaluate("document.documentElement.scrollWidth <= innerWidth")


def assistant(page):
    panel = page.locator("#tool-assistant")
    if not panel.is_visible():
        fallback = page.get_by_role("button", name="Open Assistant", exact=True)
        if fallback.is_visible():
            fallback.click()
        else:
            rail = page.locator(".rail-tools").get_by_role("button", name="Assistant", exact=True)
            if not rail.is_visible() and not page.locator(".tool-strip").get_by_role("button", name="Assistant", exact=True).is_visible():
                page.get_by_role("button", name="More", exact=True).click()
            if rail.is_visible():
                rail.click()
            else:
                draft["tool"](page, "Assistant")
    expect(panel).to_be_visible()
    expect(page.locator("main").get_by_role("textbox", name="Question")).to_have_count(0)
    return page.frame_locator('iframe[title="Temporary chat"]')


def send(page, question, marker):
    field = page.get_by_role("textbox", name="Question")
    field.fill(question)
    field.press("Tab")
    button = page.get_by_role("button", name="Send", exact=True)
    expect(button).to_be_focused()
    button.press("Enter")
    expect(page.get_by_role("button", name="Check answer")).to_be_visible()
    expect(page.get_by_role("progressbar", name="Generating answer")).to_be_visible()
    for _ in range(100):
        check = page.get_by_role("button", name="Check answer")
        if not check.count():
            break
        check.click()
        if page.get_by_text(marker, exact=True).count():
            break
        field.page.wait_for_timeout(100)
    expect(page.get_by_text(marker, exact=True)).to_be_visible()
    expect(page.get_by_role("progressbar", name="Generating answer")).to_have_count(0)


def open_source(page, panel):
    field = panel.get_by_role("textbox", name="Question")
    field.fill("Return to this question")
    with page.expect_popup() as opened:
        panel.get_by_role("button", name="Open source 1 in new tab").click()
    source = opened.value
    expect(source.get_by_role("heading", name="Agreement v1 · Page 2")).to_be_visible()
    expect(source.locator("main").get_by_role("textbox", name="Question")).to_have_count(0)
    source.close()
    expect(field).to_have_value("Return to this question")


def manage_private_copy(page, panel, width):
    def click(label):
        panel.get_by_role("button", name=label, exact=True).click()

    def notice(text):
        expect(panel.get_by_text(text, exact=True)).to_be_visible()

    def open_copy(text):
        row = panel.locator("details").filter(has_text="expires ").filter(has_text="Delete private copy").filter(has_text=text)
        row.locator("summary").click()
        return row

    click("Save private copy")
    notice("Private copy saved. Updates keep the original expiry.")
    click("Clear chat")
    click("View private copies")
    original = "Documents · Two versions" if width == 1550 else "Agreement v1 · Page 2"
    row = open_copy(original)
    title = f"Notice & review {width}"
    row.get_by_label("New title", exact=True).fill(title)
    row.get_by_role("button", name="Rename", exact=True).click()
    notice("Private copy renamed.")

    click("View private copies")
    row = open_copy(title)
    project = f"Case & <Evidence> {width}"
    row.get_by_label("Private project name", exact=True).fill(project)
    row.get_by_role("button", name="Set project", exact=True).click()
    notice("Private copy added to project.")

    click("View private copies")
    click(f"Open project {project}")
    expect(panel.get_by_role("heading", name=f"Private project · {project}")).to_be_visible()
    row = open_copy(title)
    capture(page, f"project-{width}")
    row.get_by_role("button", name="Remove from project", exact=True).click()
    notice("Private copy removed from project.")
    click("View private copies")
    expect(panel.get_by_role("button", name=f"Open project {project}")).to_have_count(0)

    row = open_copy(title)
    row.get_by_role("button", name="Open fresh chat with this sample", exact=True).click()
    notice("Fresh chat opened with the original sample. Saved messages stay out of new requests.")
    expect(panel.get_by_text("Read-only saved transcript", exact=True)).to_be_visible()
    expect(panel.get_by_text("0 completed", exact=False)).to_be_visible()
    expect(panel.get_by_role("textbox", name="Question")).to_have_value("")
    expected_sample = "versions-v1-v2-p2" if width == 1550 else "agreement-v1-p2"
    expect(panel.get_by_label("Sample for new chat")).to_have_value(expected_sample)
    panel.get_by_text("Temporary usage", exact=True).click()
    expect(panel.get_by_text("0 of 32 sends reserved", exact=False)).to_be_visible()
    capture(page, f"resumed-{width}")

    click("View private copies")
    row = open_copy(title)
    row.get_by_role("button", name="Pin", exact=True).click()
    notice("Private copy pinned.")
    click("View private copies")
    row = open_copy(f"{title} · Pinned")
    capture(page, f"saved-{width}")
    row.get_by_role("button", name="Archive", exact=True).click()
    notice("Private copy archived.")

    click("View private copies")
    notice("No private copies.")
    click("Archived copies")
    expect(panel.get_by_role("heading", name="Archived private copies")).to_be_visible()
    search = panel.get_by_label("Search all private copies", exact=True)
    search.fill("missing synthetic copy")
    click("Search private copies")
    notice("No matching private copies.")
    search.fill(title.upper())
    click("Search private copies")
    row = open_copy(f"{title} · Archived")
    row.get_by_role("button", name="Unarchive", exact=True).click()
    notice("Private copy restored to active copies.")

    click("View private copies")
    row = open_copy(f"{title} · Pinned")
    row.get_by_role("button", name="Unpin", exact=True).click()
    notice("Private copy unpinned.")
    click("View private copies")
    row = open_copy(f"{title} · expires")
    row.get_by_role("button", name="Delete private copy", exact=True).click()
    notice("Private copy removed.")
    click("View private copies")
    notice("No private copies.")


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
        panel = assistant(page)
        panel.get_by_role("button", name="Clear chat").click()
        capture(page, f"empty-{width}")
        panel.get_by_role("textbox", name="Question").fill("notice")
        panel.get_by_role("button", name="Find in sample").click()
        expect(panel.get_by_role("link", name="Open match [1]")).to_be_visible()
        send(panel, "How much notice is required?", "30 days [1]")
        open_source(page, panel)
        with page.expect_popup() as popup:
            panel.get_by_role("button", name="Review answer 1 in new tab").click()
        review = popup.value
        expect(review.get_by_label("Answer to copy")).to_have_value("30 days [1]")
        expect(review.get_by_role("heading", name="Synthetic evidence")).to_be_visible()
        review.screenshot(path=args.evidence / f"review-{width}.png", full_page=True)
        assert review.evaluate("document.documentElement.scrollWidth <= innerWidth")
        review.close()
        expect(panel.get_by_role("textbox", name="Question")).to_have_value("Return to this question")
        send(panel, "Which clause says that?", "Clause 12 requires written notice [1].")
        open_source(page, panel)
        field = panel.get_by_role("textbox", name="Question")
        panel.get_by_role("button", name="Reuse question 1", exact=True).click()
        expect(panel.get_by_text("Clear the current question before reusing an earlier one.")).to_be_visible()
        expect(field).to_have_value("Return to this question")
        field.fill("")
        panel.get_by_role("button", name="Reuse question 1", exact=True).click()
        expect(field).to_have_value("How much notice is required?")
        panel.get_by_text("Temporary usage", exact=True).click()
        expect(panel.get_by_text("2 of 32 sends reserved", exact=False)).to_be_visible()
        panel.locator('a[href="#passage-1"]').last.click()
        expect(panel.locator("#passage-1 blockquote")).to_be_visible()
        capture(page, f"cited-{width}")
        if width == 1550:
            panel.get_by_role("textbox", name="Question").fill("Review next")
            panel.get_by_role("button", name="Keep question").click()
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
            panel = assistant(page)
            expect(panel.get_by_role("textbox", name="Question")).to_have_value("Review next")
            expect(panel.get_by_text("Clause 12 requires written notice [1].", exact=True)).to_be_visible()
            frame = page.locator('iframe[title="Temporary chat"]').element_handle().content_frame()
            (args.evidence / "draft-panel.txt").write_text(frame.locator("body").aria_snapshot())
            capture(page, "draft")
            open_source(page, panel)
            draft["tool"](page, "Assistant")
            expect(page.locator(".tool-strip").get_by_role("button", name="Assistant", exact=True)).to_be_focused()
            page.goto(origin + "/app/chat")
            panel = assistant(page)
            expect(panel.get_by_role("textbox", name="Question")).to_have_value("Review next")
            panel.get_by_label("Sample for new chat").select_option("versions-v1-v2-p2")
            panel.get_by_role("button", name="Start new chat").click()
            send(panel, "/compare", "30 days [1] versus 45 days [2]")
            expect(panel.locator('a[href="#passage-2"]')).to_be_visible()
            expect(panel.get_by_role("table", name="Compare original wording")).to_be_visible()
            panel.get_by_text("Last answer · No feedback yet").click()
            panel.get_by_role("button", name="Helpful", exact=True).click()
            expect(panel.get_by_text("Last answer · Helpful")).to_be_visible()
            capture(page, "comparison")
        if args.private_copies:
            manage_private_copy(page, panel, width)
        if args.model_switch:
            panel.get_by_role("textbox", name="Question").fill("private draft")
            panel.get_by_role("button", name="Switch to alternate", exact=True).click()
            expect(panel.get_by_text("Synthetic only · Local runtime · alternate", exact=True)).to_be_visible()
            expect(panel.get_by_role("textbox", name="Question")).to_have_value("")
            expect(panel.get_by_label("Sample for new chat")).to_have_value("agreement-v1-p2")
            expect(panel.get_by_text("0 completed", exact=False)).to_be_visible()
            panel.get_by_role("button", name="Switch to sample", exact=True).click()
            expect(panel.get_by_text("Synthetic only · Local runtime · sample", exact=True)).to_be_visible()
        context.close()
        print(f"Verified {width}px")
    browser.close()
