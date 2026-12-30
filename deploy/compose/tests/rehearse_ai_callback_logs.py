#!/usr/bin/env python3
"""Prove an upstream failure cannot put a synthetic OAuth callback query in edge logs."""
import argparse
from pathlib import Path
import subprocess
import time


def docker(*args, check=True):
    return subprocess.run(["docker", *args], capture_output=True, text=True, check=check, timeout=15)


def upstream_failure(container, path):
    for _ in range(20):
        result = docker("exec", container, "wget", "-T", "2", "-qO-", f"http://127.0.0.1:17000{path}", check=False)
        if "502" in result.stderr:
            return
        time.sleep(0.1)
    raise AssertionError("edge did not return 502 for the unavailable upstream")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="local nginx Alpine image with wget")
    args = parser.parse_args()
    config = Path(__file__).resolve().parents[1] / "edge.conf"
    container = docker(
        "run", "-d", "--network", "none", "--pull", "never", "--entrypoint", "nginx",
        "--mount", f"type=bind,source={config},target=/etc/linchpin-edge.conf,readonly",
        args.image, "-c", "/etc/linchpin-edge.conf", "-g", "daemon off;",
    ).stdout.strip()
    callback_code = "synthetic-callback-code-must-not-log"
    callback_state = "synthetic-callback-state-must-not-log"
    ordinary_marker = "synthetic-ordinary-upstream-failure"
    try:
        upstream_failure(container, f"/app/settings/ai/openrouter/callback?code={callback_code}&state={callback_state}")
        upstream_failure(container, f"/app/settings/ai/openrouter/finish?marker={ordinary_marker}")
        logs = docker("logs", container)
        output = logs.stdout + logs.stderr
        assert ordinary_marker in output, "edge no longer reports an ordinary upstream failure"
        assert callback_code not in output and callback_state not in output, "edge exposed callback values"
        print("PASS: callback query absent from error logs; ordinary upstream failure remains logged.")
    finally:
        docker("rm", "-f", container, check=False)


if __name__ == "__main__":
    main()
