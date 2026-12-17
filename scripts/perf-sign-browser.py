#!/usr/bin/env python3
"""Measure staff Sign WASM open/raster timing in headless Chrome against loopback stubs.

Build the module with scripts/build-web-sign-module.sh first. Reuses the server and
synthetic PDF generator from scripts/test-sign-browser.py. Fixtures are generated in
memory; no PDF, trace or screenshot is written. Output is summary JSON only.

Metrics per run (ms, from performance.now() in the page):
  open_to_label  file input change -> "Page 1 of N" label (read + parse + first raster + paint call)
  first_frame    file input change -> next animation frame after the label (first paint)
  miss_nav       click next -> label of a never-rendered page (cache miss)
  hit_nav        click prev -> label of page 1 again (LRU cache hit, same width)
  inp_click      max Event Timing duration of the navigation clicks
  longtask_overlap      authoritative count/max overlapping [change, label]
  longtask_mixed_overlap overlap tasks that started before change; attribution unknown
  longtask_after_change  overlap tasks that started at/after change; diagnostic only
"""

import argparse
import importlib.util
import json
import platform
import statistics
import time
import zlib
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("sign_browser", HERE / "test-sign-browser.py")
sb = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sb)

LONG_TASK_MS = 50
INTERACTION_MS = 200


def complex_pdf(pages=4, image_px=600, paths=400):
    """Bounded image-heavy synthetic PDF: one Flate RGB image plus vector paths per page."""
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>", None]
    kids = []
    for i in range(pages):
        page_no, content_no, image_no = len(objects) + 1, len(objects) + 2, len(objects) + 3
        kids.append(f"{page_no} 0 R")
        ops = [f"q 500 0 0 500 56 {200 - i} cm /Im0 Do Q"]
        for k in range(paths):
            x, y = (k * 37 + i * 11) % 560, (k * 53) % 760
            ops.append(f"{k % 7 / 7:.2f} {k % 5 / 5:.2f} {k % 3 / 3:.2f} rg {x} {y} m {x + 40} {y + 9} l {x + 13} {y + 31} l h f")
        content = "\n".join(ops).encode()
        # Deterministic noisy gradient so Flate cannot collapse it.
        raw = bytes(((x * 7 + y * 3 + i * 29) ^ (x * y + i)) & 255 for y in range(image_px) for x in range(image_px * 3))
        image = zlib.compress(raw, 6)
        objects.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_no} 0 R "
                       f"/Resources << /XObject << /Im0 {image_no} 0 R >> >> >>".encode())
        objects.append(b"<< /Length " + str(len(content)).encode() + b" >>\nstream\n" + content + b"\nendstream")
        objects.append(f"<< /Type /XObject /Subtype /Image /Width {image_px} /Height {image_px} /ColorSpace /DeviceRGB "
                       f"/BitsPerComponent 8 /Filter /FlateDecode /Length {len(image)} >>".encode()
                       + b"\nstream\n" + image + b"\nendstream")
    objects[1] = f"<< /Type /Pages /Kids [{' '.join(kids)}] /Count {pages} >>".encode()
    output = bytearray(b"%PDF-1.4\n")
    offsets = []
    for index, obj in enumerate(objects, 1):
        offsets.append(len(output))
        output.extend(f"{index} 0 obj\n".encode() + obj + b"\nendobj\n")
    xref = len(output)
    output.extend(f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode())
    for offset in offsets:
        output.extend(f"{offset:010} 00000 n \n".encode())
    output.extend(f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode())
    return bytes(output)


PROBE = """() => {
  window.__perf = {longtasks: [], events: []};
  new PerformanceObserver(l => l.getEntries().forEach(e => __perf.longtasks.push([e.startTime, e.duration])))
    .observe({type: 'longtask', buffered: false});
  new PerformanceObserver(l => l.getEntries().forEach(e => __perf.events.push([e.name, e.startTime, e.duration])))
    .observe({type: 'event', durationThreshold: 16, buffered: false});
  const label = document.querySelector('#sign-page-label');
  window.__waitLabel = (text) => new Promise(resolve => {
    const done = () => { const t = performance.now(); requestAnimationFrame(() => resolve([t, performance.now()])); };
    if (label.textContent === text) return done();
    const mo = new MutationObserver(() => { if (label.textContent === text) { mo.disconnect(); done(); } });
    mo.observe(label, {childList: true, characterData: true, subtree: true});
  });
  document.querySelector('#sign-file').addEventListener('change', () => { __perf.change = performance.now(); }, true);
}"""


def classify_long_tasks(page, change, label_t):
    return page.evaluate("""([change, label]) => {
      const overlaps = ([start, duration]) => start < label && start + duration > change;
      const tasks = __perf.longtasks.filter(overlaps);
      return {
        overlap: tasks,
        mixed_overlap: tasks.filter(([start]) => start < change),
        after_change: tasks.filter(([start]) => start >= change),
      };
    }""", [change, label_t])


def long_task_metrics(tasks):
    return len(tasks), max((duration for _, duration in tasks), default=0.0)


def self_check(browser):
    """Prove an after-change task is included in authoritative overlap."""
    context = browser.new_context()
    page = context.new_page()
    try:
        page.set_content("<p id='label'></p>")
        page.evaluate("""() => {
          window.__perf = {longtasks: []};
          new PerformanceObserver(list => list.getEntries().forEach(e => __perf.longtasks.push([e.startTime, e.duration])))
            .observe({type: 'longtask', buffered: false});
          window.__change = performance.now();
          window.__w = new Promise(resolve => setTimeout(() => {
            const end = performance.now() + 55;
            while (performance.now() < end) {}
            const label = performance.now();
            requestAnimationFrame(() => resolve(label));
          }, 0));
        }""")
        label_t = page.evaluate("window.__w")
        page.wait_for_timeout(50)  # PerformanceObserver delivery occurs after its task.
        classified = classify_long_tasks(page, page.evaluate("window.__change"), label_t)
        count, maximum = long_task_metrics(classified["overlap"])
        assert count and maximum >= LONG_TASK_MS, "Long Task self-check was not classified"
        return {"overlap_count": count, "overlap_max": maximum}
    finally:
        context.close()


def measure(browser, module_dir, pdf, pages):
    server, thread = sb.serve(module_dir, sb.State("accepted", pdf))
    origin = f"http://127.0.0.1:{server.server_port}"
    context = browser.new_context(viewport={"width": 1280, "height": 900}, device_scale_factor=1)
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(origin + "/") else r.abort())
    try:
        page.goto(origin + "/app/sign")
        page.locator("#sign-workspace").wait_for(state="visible", timeout=30000)
        page.locator("#sign-status").get_by_text("Draft list refreshed.").wait_for()
        page.evaluate(PROBE)
        page.evaluate(f"void (window.__w = __waitLabel('Page 1 of {pages}'))")
        page.locator("#sign-file").set_input_files({"name": "synthetic.pdf", "mimeType": "application/pdf", "buffer": pdf})
        label_t, frame_t = page.evaluate("__w")
        change = page.evaluate("__perf.change")
        page.wait_for_timeout(50)  # PerformanceObserver delivery occurs after its task.
        tasks = classify_long_tasks(page, change, label_t)
        miss = hit = None
        page.evaluate("__perf.events = []")
        if pages > 1:
            miss, hit = navigate(page, pages)
        page.wait_for_timeout(50)  # Event Timing entries are delivered after the next frame.
        events = page.evaluate("__perf.events.filter(e => ['pointerdown','pointerup','click'].includes(e[0]))")
        assert not errors, f"Browser runtime errors: {errors}"
        overlap_count, overlap_max = long_task_metrics(tasks["overlap"])
        mixed_count, mixed_max = long_task_metrics(tasks["mixed_overlap"])
        after_count, after_max = long_task_metrics(tasks["after_change"])
        return {
            "open_to_label": label_t - change,
            "first_frame": frame_t - change,
            "miss_nav": miss,
            "hit_nav": hit,
            "inp_click": max((e[2] for e in events), default=0.0),
            "longtask_overlap_count": overlap_count,
            "longtask_overlap_max": overlap_max,
            "longtask_mixed_overlap_count": mixed_count,
            "longtask_mixed_overlap_max": mixed_max,
            "longtask_after_change_count": after_count,
            "longtask_after_change_max": after_max,
        }
    finally:
        context.close()
        server.shutdown()
        server.server_close()
        thread.join()


def navigate(page, pages):
    t0 = page.evaluate("performance.now()")
    page.evaluate(f"void (window.__w = __waitLabel('Page 2 of {pages}'))")
    page.locator("#sign-next").click()
    miss = page.evaluate("__w")[0] - t0
    t1 = page.evaluate("performance.now()")
    page.evaluate(f"void (window.__w = __waitLabel('Page 1 of {pages}'))")
    page.locator("#sign-prev").click()
    hit = page.evaluate("__w")[0] - t1
    return miss, hit


def summary(values):
    ordered = sorted(values)
    p95 = ordered[min(len(ordered) - 1, round(0.95 * (len(ordered) - 1)))]
    mean = statistics.fmean(ordered)
    sd = statistics.stdev(ordered) if len(ordered) > 1 else 0.0
    return {"median": round(statistics.median(ordered), 1), "p95": round(p95, 1), "min": round(ordered[0], 1),
            "max": round(ordered[-1], 1), "stdev": round(sd, 1), "cv": round(sd / mean, 3) if mean else 0.0}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--module-dir", required=True, type=Path)
    parser.add_argument("--chromium", default="/usr/bin/google-chrome")
    parser.add_argument("--runs", type=int, default=15)
    parser.add_argument("--warmup", type=int, default=2)
    parser.add_argument("--out", type=Path, help="summary JSON path (no fixture bytes)")
    args = parser.parse_args()
    fixtures = {
        "simple-1p": (sb.synthetic_pdf(1), 1),
        "multi-12p": (sb.synthetic_pdf(12), 12),
        "complex-4p-images": (complex_pdf(), 4),
    }
    result = {"thresholds_ms": {"long_task": LONG_TASK_MS, "interaction": INTERACTION_MS},
              "runs": args.runs, "warmup": args.warmup, "platform": platform.platform(),
              "python": platform.python_version(), "started": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
              "wasm_bytes": (args.module_dir / "sign_bg.wasm").stat().st_size, "cases": {}}
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=args.chromium, headless=True, args=["--no-sandbox"])
        result["browser"] = browser.version
        try:
            result["long_task_self_check"] = self_check(browser)
            for name, (pdf, pages) in fixtures.items():
                samples = [measure(browser, args.module_dir, pdf, pages) for _ in range(args.warmup + args.runs)][args.warmup:]
                case = {"pdf_bytes": len(pdf), "pages": pages}
                for key in samples[0]:
                    if samples[0][key] is not None:
                        case[key] = summary([s[key] for s in samples])
                case["runs_over_interaction"] = sum(s["inp_click"] > INTERACTION_MS for s in samples)
                result["cases"][name] = case
                print(name, json.dumps(case))
        finally:
            browser.close()
    if args.out:
        args.out.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
