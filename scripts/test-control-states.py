"""Check shared fields in the running synthetic catalogue with Blood Browser."""
import argparse
import json
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--blood", default="blood-browser")
parser.add_argument("--origin", default="http://127.0.0.1:4173")
args = parser.parse_args()

check = """(() => {
    const byId = id => document.getElementById(id);
    const [name, empty, note, order, bad] = ["c-name", "c-lso", "c-note", "c-order", "c-bad"].map(byId);
    const css = getComputedStyle;
    const field = css(name).backgroundColor;
    const ink = css(name).color;
    const sort = byId("c-sort");
    const cell = byId("c-lawyer-1");
    const fields = [name, empty, note, order];
    const transparent = "rgba(0, 0, 0, 0)";
    const result = {
        filled: field !== transparent && fields.every(el => css(el).backgroundColor === field),
        flat: fields.every(el => css(el).borderColor === transparent && css(el).boxShadow === "none"),
        inline: [sort, cell].every(el => css(el).backgroundColor === transparent && css(el).borderColor === transparent),
        spacing: css(cell).paddingInline === "8px" && css(sort).paddingInlineStart === "8px"
            && css(name).paddingInline === "12px" && css(order).paddingInlineStart === "12px",
        chevrons: [order, sort].every(el => css(el).backgroundImage !== "none" && parseFloat(css(el).paddingInlineEnd) >= 28),
        fits: document.documentElement.scrollWidth <= innerWidth,
    };
    for (const el of [name, note, order, sort, cell, bad]) {
        const before = css(el).borderTopColor;
        const width = el.offsetWidth;
        el.focus();
        const style = css(el);
        result[el.id] = document.activeElement === el && style.outlineStyle === "solid"
            && parseFloat(style.outlineWidth) >= 3 && style.color === ink
            && el.offsetWidth === width && style.backgroundColor !== field
            && (el === bad ? before !== transparent && before !== style.outlineColor
                && before === style.borderTopColor : style.borderTopColor === style.outlineColor);
    }
    const bounds = cell.closest("td").getBoundingClientRect();
    const editor = cell.getBoundingClientRect();
    result.focusRoom = editor.left - bounds.left >= 8 && bounds.right - editor.right >= 8;
    order.disabled = true;
    result.disabled = css(order).cursor === "not-allowed";
    const setup = document.querySelector('details.setup-step');
    const setupSummary = setup?.querySelector('summary');
    const grow = setupSummary?.querySelector('.grow');
    const labelVisible = el => el && el.textContent.trim() && el.getBoundingClientRect().width > 0
        && el.getBoundingClientRect().height > 0 && css(el).visibility !== 'hidden'
        && css(el).display !== 'none';
    setupSummary?.focus();
    result.setupStep = Boolean(setup && setupSummary && labelVisible(grow) && document.activeElement === setupSummary);
    name.readOnly = true;
    result.readonly = css(name).backgroundColor === transparent && css(name).borderBottomColor === transparent;
    name.focus();
    result.readonly = result.readonly && css(name).outlineStyle === "solid" && document.activeElement === name;
    if (result.setupStep) {
        const before = setup.open;
        setupSummary.click();
        result.setupStep = setup.open !== before && labelVisible(grow)
            && document.documentElement.scrollWidth <= innerWidth
            && setup.getBoundingClientRect().right <= innerWidth;
        setupSummary.click();
        result.setupStep = result.setupStep && setup.open === before;
    }
    return result;
})()"""
reveal = """(() => {
    const summary = document.querySelector('.reveal summary');
    const details = summary?.closest('details');
    if (!summary || !details) return { found: false };
    const before = details.open;
    summary.click();
    const toggled = details.open !== before;
    summary.click();
    const restored = details.open === before;
    const css = getComputedStyle;
    const singleArrow = css(summary, '::before').content === 'none'
        && css(summary, '::after').content !== 'none';
    return { toggle: toggled && restored, singleArrow, fits: document.documentElement.scrollWidth <= innerWidth };
})()"""
plugin = """(() => {
    const key = document.querySelector("main input[type=password]");
    if (!key) return { found: false };
    key.closest("details").open = true;
    key.focus();
    const box = key.getBoundingClientRect();
    const parent = key.parentElement.getBoundingClientRect();
    return {
        named: [...key.labels].some(label => label.textContent.trim()),
        private: !key.value && key.autocomplete === "off",
        focus: document.activeElement === key && getComputedStyle(key).outlineStyle === "solid",
        fits: box.left >= parent.left - 1 && box.right <= Math.min(parent.right, innerWidth) + 1,
    };
})()"""
large = """(() => {
    document.documentElement.style.fontSize = "200%";
    const main = document.querySelector("main");
    const result = {
        content: Boolean(main?.textContent.trim()),
        enlarged: parseFloat(getComputedStyle(document.documentElement).fontSize) >= 32,
        fits: document.documentElement.scrollWidth <= innerWidth + 1,
    };
    for (const el of main.querySelectorAll("input:enabled, textarea:enabled, select:enabled")) {
        if (!el.offsetWidth || el.closest("details:not([open])")) continue;
        const label = el.getAttribute("aria-label") || el.labels?.[0]?.textContent
            || document.getElementById(el.getAttribute("aria-labelledby"))?.textContent;
        const box = el.getBoundingClientRect();
        const scroller = el.closest(".data-scroll");
        const fits = (box.left >= -1 && box.right <= innerWidth + 1)
            || (scroller && scroller.scrollWidth > scroller.clientWidth);
        if (!label?.trim() || !fits) result[el.id || el.name || el.tagName] = false;
    }
    return result;
})()"""
screens = ("parts", "firm-ai", "personal-ai", "plugin", "application-assistant", "application-research")
probes = [("parts", check), ("firm-ai", reveal), ("plugin", plugin)]
probes.extend((screen, large) for screen in screens)
for scheme in ("light", "dark"):
    for width in (390, 1440):
        for screen, probe in probes:
            size = "200%" if probe == large else "100%"
            url = f"{args.origin}/view/{scheme}/{screen}"
            output = subprocess.check_output([args.blood, "eval", "--width", str(width), url, "--script", probe])
            states = json.loads(output)
            if not states or not all(states.values()):
                raise SystemExit(f"{screen} {scheme} {width}px {size} failed: {states}")
            print(f"{screen} {scheme} {width}px {size} passed")
