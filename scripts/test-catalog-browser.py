#!/usr/bin/env python3
"""Checks the live catalog of the staff app in a browser: light and dark, on a desk, a tablet and a phone.

Start `scripts/catalog.sh` first. This script does not run in CI. Usage:
    test-catalog-browser.py --chromium /usr/bin/google-chrome [--origin http://127.0.0.1:4173] [--pictures FOLDER]
"""
import argparse
import re
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

SIZES = {"desk": (1366, 768, False), "tablet": (768, 1024, True), "phone": (390, 844, True)}
SCREENS = ("parts", "sign", "share", "convert", "convert-waiting", "convert-problem", "convert-pdf", "convert-word")

# Paints each ground below a text and then the text colour on one pixel, so that mixed colours count as they look.
FAULTS = """(touch) => {
  const paint = Object.assign(document.createElement('canvas'), {width: 1, height: 1}).getContext('2d', {willReadFrequently: true});
  const mix = (colours) => { paint.clearRect(0, 0, 1, 1); colours.forEach(c => { paint.fillStyle = c; paint.fillRect(0, 0, 1, 1); });
    return [...paint.getImageData(0, 0, 1, 1).data].slice(0, 3); };
  const light = (rgb) => { const [r, g, b] = rgb.map(v => { v /= 255; return v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4; });
    return .2126 * r + .7152 * g + .0722 * b; };
  const faults = [];
  const over = document.documentElement.scrollWidth - innerWidth;
  if (over > 0) faults.push(`the page scrolls sideways by ${over} px`);
  document.querySelectorAll('.table-scroll').forEach(list => {
    if (list.checkVisibility() && list.scrollWidth > list.clientWidth) faults.push(`a list hides ${list.scrollWidth - list.clientWidth} px`); });
  const seen = (e) => e.checkVisibility({visibilityProperty: true}) && e.getBoundingClientRect().width > 1;
  document.querySelectorAll('body *').forEach(e => {
    const text = [...e.childNodes].filter(n => n.nodeType === 3).map(n => n.data.trim()).join('');
    if (!text || !seen(e) || e.closest('svg, :disabled, option')) return;
    const grounds = [];
    for (let at = e; at; at = at.parentElement) grounds.unshift(getComputedStyle(at).backgroundColor);
    const below = mix(['white', ...grounds]);
    const [a, b] = [light(below), light(mix([`rgb(${below})`, getComputedStyle(e).color]))].sort((x, y) => y - x);
    const contrast = (a + .05) / (b + .05);
    if (contrast < 4.5) faults.push(`"${text.slice(0, 40)}" has a contrast of ${contrast.toFixed(2)}`);
  });
  document.querySelectorAll('button').forEach(e => {
    const box = e.getBoundingClientRect();
    if (seen(e) && box.height < (touch ? 43.5 : 27.5)) faults.push(`the button "${e.textContent || e.ariaLabel}" is ${box.height} px high`);
    if (seen(e) && !e.textContent.trim() && !e.ariaLabel) faults.push('a button has no name');
  });
  return faults;
}"""


def data_table(page, touch):
    region = page.locator(".data-scroll").first
    table = region.locator(":scope > table.data-table")
    section = page.locator("section.card").filter(has=region)
    for state in (".empty", "[role=status]", "[role=alert]"):
        assert section.locator(state).first.is_visible(), state
    expect(region).to_have_accessible_name(re.compile(r"\S"))
    expect(table).to_have_accessible_name(re.compile(r"\S"))
    assert region.evaluate("e => e.tabIndex === 0")
    assert table.locator("tbody td.data-number").evaluate_all("""cells => cells.length && cells.every(cell => {
        const style = getComputedStyle(cell);
        return ['right', 'end'].includes(style.textAlign) && style.fontVariantNumeric.includes('tabular-nums')
            && cell.scrollWidth <= cell.clientWidth;
    })"""), "numbers must align and fit without clipping"
    region.evaluate("e => e.scrollIntoView({block: 'center'})")
    region.focus()

    def positions():
        return table.locator("thead th").last.bounding_box()["y"], table.locator("tbody th").last.bounding_box()["x"]

    start = positions()
    wide = region.evaluate("e => e.scrollWidth > e.clientWidth")
    if touch:
        assert wide, "exercise a wide table on smaller screens"

    def edges(left, right):
        page.wait_for_function("""([left, right]) => {
            const e = document.querySelector('.data-scroll');
            const shadow = getComputedStyle(e.querySelector('tbody th')).boxShadow;
            const fade = getComputedStyle(e.parentElement, '::after').backgroundImage;
            return (shadow !== 'none') === left && (fade !== 'none') === right;
        }""", arg=[left, right], timeout=3000)

    # Chrome can keep moving after the key, wheel or touch event returns.
    region.evaluate("e => e.addEventListener('scrollend', () => window.atRest = true)")
    edges(False, wide)
    if wide:
        page.evaluate("window.atRest = false")
        page.keyboard.press("ArrowRight")
        page.wait_for_function("() => window.atRest", timeout=3000)
        edges(True, True)
        region.evaluate("e => e.scrollTo(0, 0)")
        edges(False, True)
    page.evaluate("window.atRest = false")
    if touch:
        # Playwright's touchscreen supports tap only. Send a real swipe through Chromium.
        box = region.bounding_box()
        cdp = page.context.new_cdp_session(page)
        for event, fraction in [("touchStart", .8), ("touchMove", .6), ("touchMove", .3)]:
            point = {"x": box["x"] + box["width"] * fraction, "y": box["y"] + box["height"] / 2}
            cdp.send("Input.dispatchTouchEvent", {"type": event, "touchPoints": [point]})
        cdp.send("Input.dispatchTouchEvent", {"type": "touchEnd", "touchPoints": []})
        cdp.detach()
    else:
        region.hover()
        page.mouse.wheel(0, 120)
    page.wait_for_function("() => window.atRest", timeout=3000)
    assert region.evaluate("e => e.scrollLeft > 0" if touch else "e => e.scrollTop > 0")
    region.evaluate("e => e.scrollTo(e.scrollWidth, e.scrollHeight)")
    edges(wide, False)
    assert all(abs(a - b) < 1 for a, b in zip(start, positions())), "header or identifying column moved"
    assert region.evaluate("e => e.scrollTop > 0 && e.scrollLeft + e.clientWidth >= e.scrollWidth - 1")
    region.evaluate("e => e.scrollTo(0, 0)")
    edges(False, wide)
    region.focus()
    page.keyboard.press("Tab")
    editor = table.locator("tbody td:last-child input").first
    expect(editor).to_be_focused()
    expect(editor).to_have_accessible_name(re.compile(r"\S"))
    editor.fill("42")
    assert editor.input_value() == "42"
    assert editor.evaluate("""e => {
        const r = e.getBoundingClientRect();
        const pinned = e.closest('table').querySelector('thead th').getBoundingClientRect();
        const frame = e.closest('.data-scroll').getBoundingClientRect();
        return r.left >= pinned.right && r.top >= pinned.bottom && r.right <= frame.right && r.bottom <= frame.bottom
            && document.elementFromPoint(r.x + r.width/2, r.y + r.height/2) === e;
    }"""), "sticky cells cover the focused input"


def application_settings(page, origin, scheme, width, enlarged, pictures):
    for application, links in (
        ("assistant", {"Access": "#h-access", "Firm AI": "firm-ai"}),
        ("research", {"Access": "plugin#h-access", "Keys": "plugin#h-keys", "Advanced": "plugin#h-state"}),
    ):
        case = f"application-{application}-{scheme}-{width}" + ("-large" if enlarged else "")
        print("Checking", case)
        url = f"{origin}/view/{scheme}/application-{application}"
        assert page.goto(url).ok
        if enlarged:
            page.evaluate("document.documentElement.style.fontSize = '200%'")
        page.evaluate("document.fonts.ready")
        faults = page.evaluate(FAULTS, width < 1000)
        assert not faults, (case, faults)
        table = page.get_by_role("table", name="Overview")
        expect(table).to_be_visible()
        expect(table.get_by_role("link")).to_have_count(len(links))
        assert table.evaluate("""table => {
            const rows = [...table.tBodies[0].rows];
            const edge = rows[0].querySelector('.state').getBoundingClientRect().right;
            return rows.every(row => {
                const state = row.querySelector('.state').getBoundingClientRect();
                const value = row.querySelector('.cell-detail');
                const detail = value.checkVisibility() ? value : row.querySelector('.narrow');
                return detail.checkVisibility() && detail.getBoundingClientRect().right <= state.left + 1
                    && Math.abs(state.right - edge) < 1;
            });
        }"""), "a setting lost its value or status alignment"
        if width >= 1200 and not enlarged:
            assert table.locator("tbody .cell-detail").first.is_visible()
        if pictures:
            page.screenshot(path=pictures / f"{case}.png")
            (pictures / f"{case}.txt").write_text(page.locator("main").aria_snapshot(), encoding="utf-8")
        table.locator("..").focus()
        for label, href in links.items():
            page.keyboard.press("Tab")
            link = table.get_by_role("link", name=label, exact=True)
            expect(link).to_be_focused()
            expect(link).to_have_attribute("href", href)
        if not enlarged:
            for label, href in links.items():
                table.get_by_role("link", name=label, exact=True).press("Enter")
                target, _, fragment = href.partition("#")
                expect(page).to_have_url(f"{origin}/view/{scheme}/{href}" if target else url + href)
                if fragment:
                    expect(page.locator(f"#{fragment}")).to_be_visible()
                else:
                    expect(page.get_by_role("heading", name=label, exact=True)).to_be_visible()
                assert page.goto(url).ok


def task_settings(page, origin, scheme, width, enlarged, pictures):
    case = f"firm-ai-{scheme}-{width}" + ("-large" if enlarged else "")
    assert page.goto(f"{origin}/view/{scheme}/firm-ai").ok
    if enlarged:
        page.evaluate("document.documentElement.style.fontSize = '200%'")
    page.evaluate("document.fonts.ready")
    for task in ("General", "Research", "Writer"):
        expect(page.get_by_label(f"{task} default")).to_be_visible()
    expect(page.get_by_role("table", name="Cloud test budget")).to_be_visible()
    if pictures:
        page.screenshot(path=pictures / f"{case}.png")
        (pictures / f"{case}.txt").write_text(page.locator("main").aria_snapshot(), encoding="utf-8")
    for opened in (False, True):
        if opened:
            page.get_by_label("General default").select_option(index=2)
            page.get_by_label("General alternatives").press("Enter")
            expect(page.locator('[name="general_allow"]').first).to_be_visible()
        faults = page.evaluate(FAULTS, width < 1000)
        assert not faults, (case, faults)
    print("Checked", case)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chromium", required=True)
    parser.add_argument("--origin", default="http://127.0.0.1:4173")
    parser.add_argument("--pictures", type=Path)
    args = parser.parse_args()
    bad = 0
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=args.chromium)
        for size, (width, height, touch) in SIZES.items():
            context = browser.new_context(viewport={"width": width, "height": height}, has_touch=touch, is_mobile=touch)
            page = context.new_page()
            for scheme in ("light", "dark"):
                for screen in SCREENS:
                    assert page.goto(f"{args.origin}/view/{scheme}/{screen}").ok
                    page.evaluate("document.fonts.ready")
                    faults = page.evaluate(FAULTS, touch)
                    print(f"{'FAULT' if faults else 'ok'} {screen}, {scheme}, {size}", *faults, sep="\n  " if faults else "")
                    bad += len(faults)
                    if args.pictures:
                        page.screenshot(path=args.pictures / f"{screen}-{scheme}-{size}.png", full_page=True)
            context.close()
        for width in (1440, 390):
            context = browser.new_context(viewport={"width": width, "height": 940}, has_touch=width < 1000, is_mobile=width < 1000)
            page = context.new_page()
            for scheme in ("light", "dark"):
                for enlarged in (False, True):
                    application_settings(page, args.origin, scheme, width, enlarged, args.pictures)
                    task_settings(page, args.origin, scheme, width, enlarged, args.pictures)
            context.close()
        for width, enlarged in [(1440, False), (900, False), (390, False), (390, True)]:
            touch = width < 1000
            context = browser.new_context(viewport={"width": width, "height": 900}, has_touch=touch, is_mobile=touch)
            page = context.new_page()
            for scheme in ("light", "dark"):
                case = f"data-table-{scheme}-{width}" + ("-large" if enlarged else "")
                print("Checking", case)
                assert page.goto(f"{args.origin}/view/{scheme}/parts").ok
                if enlarged:
                    page.evaluate("document.documentElement.style.fontSize = '200%'")
                page.evaluate("document.fonts.ready")
                assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), "table widened the page"
                data_table(page, touch)
                if args.pictures:
                    page.locator(".data-scroll").first.screenshot(path=args.pictures / f"{case}.png")
            context.close()
        browser.close()
    raise SystemExit(1 if bad else 0)


if __name__ == "__main__":
    main()
