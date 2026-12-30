"""Exercise the synthetic catalogue layout using Blood Browser."""
import argparse
import json
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--blood", default="blood-browser")
parser.add_argument("--origin", default="http://127.0.0.1:4173")
args = parser.parse_args()

layout = """(() => {
  const client = document.querySelector('#client');
  const date = document.querySelector('input[type=date]');
  const reference = document.querySelector('#reference');
  return {
    labelled: [client, date, reference].every(el => el.labels.length),
    options: client.options.length >= 8,
    fits: document.documentElement.scrollWidth <= innerWidth + 1,
  };
})()"""
for scheme in ("light", "dark"):
    for width in (390, 900, 1440):
        url = f"{args.origin}/view/{scheme}/layout"
        output = subprocess.check_output([args.blood, "eval", "--width", str(width), url, "--script", layout])
        checks = json.loads(output)
        if not checks or not all(checks.values()):
            raise SystemExit(f"{scheme} {width}px: {checks}")
        print(f"{scheme} {width}px passed")
