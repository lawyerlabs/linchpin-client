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
    const edge = css(name).borderBottomColor;
    const transparent = "rgba(0, 0, 0, 0)";
    const result = {
        filled: field !== transparent && [empty, note].every(el => css(el).backgroundColor === field),
        baseline: edge !== transparent && css(name).borderTopColor === transparent,
        inline: css(order).backgroundColor === transparent && css(order).backgroundImage !== "none",
        fits: document.documentElement.scrollWidth <= innerWidth,
    };
    for (const el of [name, note, order, bad]) {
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
    order.disabled = true;
    result.disabled = css(order).cursor === "not-allowed";
    return result;
})()"""
for scheme in ("light", "dark"):
    for width in (390, 1440):
        url = f"{args.origin}/view/{scheme}/parts"
        output = subprocess.check_output([args.blood, "eval", "--width", str(width), url, "--script", check])
        states = json.loads(output)
        if not states or not all(states.values()):
            raise SystemExit(f"{scheme} {width}px failed: {states}")
        print(f"{scheme} {width}px passed")
