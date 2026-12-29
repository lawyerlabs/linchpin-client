#!/usr/bin/env python3
"""Checks the live catalog of the staff app in a browser: light and dark, on a desk, a tablet and a phone.

Start `scripts/catalog.sh` first. This script does not run in CI. Usage:
    test-catalog-browser.py --chromium /usr/bin/google-chrome [--origin http://127.0.0.1:4173] [--pictures FOLDER]
"""
import argparse
from pathlib import Path

from playwright.sync_api import sync_playwright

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
        browser.close()
    raise SystemExit(1 if bad else 0)


if __name__ == "__main__":
    main()
