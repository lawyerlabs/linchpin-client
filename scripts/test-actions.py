"""Check icon-only buttons, duplicate IDs, and overflow using Blood Browser."""
import argparse
import json
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--blood", default="blood-browser")
parser.add_argument("--origin", default="http://127.0.0.1:4173")
args = parser.parse_args()

script = """(() => {
  const failures = [];
  const ids = new Set();
  for (const el of document.querySelectorAll('[id]')) {
    if (ids.has(el.id)) failures.push(`duplicate id: ${el.id}`);
    ids.add(el.id);
  }
  if (document.documentElement.scrollWidth > innerWidth + 1)
    failures.push(`document overflow: ${document.documentElement.scrollWidth}px > ${innerWidth}px`);
  for (const el of document.querySelectorAll('.icon-button, .row-action, .activity-button')) {
    const rect = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    if (!rect.width || !rect.height || style.display === 'none' || style.visibility === 'hidden')
      continue;
    if (el.textContent.trim()) continue;
    let name = el.getAttribute('aria-label')?.trim();
    if (!name && el.getAttribute('aria-labelledby'))
      name = el.getAttribute('aria-labelledby').split(/\\s+/)
        .map(id => document.getElementById(id)?.textContent.trim()).filter(Boolean).join(' ');
    if (!name || !el.title || name !== el.title)
      failures.push(`icon-button without matching accessible name/title: ${name || '(none)'} / ${el.title || '(none)'}`);
    if (rect.width < 36 || rect.height < 36)
      failures.push(`icon-button size ${Math.round(rect.width)}x${Math.round(rect.height)}px, expected at least 36x36px`);
  }
  for (const message of document.querySelectorAll('.assistant-message')) {
    const speaker = message.querySelector('[data-chat=speaker]');
    if (!speaker?.textContent.trim() || speaker.closest('[hidden],[aria-hidden=true]') ||
        getComputedStyle(speaker).display === 'none') failures.push('missing speaker');
    if (message.scrollWidth > message.clientWidth + 1) failures.push('message overflow');
    if (message.classList.contains('assistant-self') && message.offsetWidth > message.parentElement.clientWidth * .86 + 1)
      failures.push('question exceeds 86% of transcript');
  }
  return failures;
})()"""

failures = []
for scheme in ("light", "dark"):
    for width in (390, 900, 1440):
        for page in ("parts", "layout", "chat", "chat-cited", "chat-draft", "sign", "share", "convert", "convert-waiting",
                     "convert-problem", "convert-pdf", "convert-word", "application-assistant", "application-research",
                     "firm-ai", "personal-ai", "plugin"):
            url = f"{args.origin}/view/{scheme}/{page}"
            found = json.loads(subprocess.check_output(
                [args.blood, "eval", "--width", str(width), url, "--script", script]))
            failures += [f"{scheme} {width}px {page}: {f}" for f in found]
            if not found:
                print(f"{scheme} {width}px {page} passed")
if failures:
    raise SystemExit("FAIL\n" + "\n".join(failures))
