"""Succeed only when every pull_request workflow run for this pull request succeeded."""

from datetime import datetime, timedelta
import json
import os
from pathlib import Path
import re
import subprocess
import time

import yaml


# GitHub applies a workflow's path filter to this many changed files only.
GITHUB_PATH_FILTER_FILES = 300
# A run that the filters predict, but that GitHub does not list after this time, did not start.
START_LIMIT = 600
POLL = 60


def matches(pattern, value):
    """GitHub filter patterns, for the syntax that this repository uses."""
    if any(character in pattern for character in "?+[]!"):
        raise ValueError(f"ci_gate.py does not support the filter pattern {pattern!r}")
    parts = re.split(r"(\*\*/|\*\*|\*)", pattern)
    wildcards = {"**/": "(?:.*/)?", "**": ".*", "*": "[^/]*"}
    return re.fullmatch("".join(wildcards.get(part, re.escape(part)) for part in parts), value) is not None


def applies(workflow, base, files):
    """True if a pull request into `base` that changes `files` starts this workflow."""
    # YAML 1.1 reads the key `on` as the boolean true.
    events = workflow.get("on", workflow.get(True))
    if isinstance(events, str):
        events = [events]
    if "pull_request" not in events:
        return False
    filters = (events["pull_request"] if isinstance(events, dict) else None) or {}
    unknown = set(filters) - {"branches", "paths"}
    if unknown:
        raise ValueError(f"ci_gate.py does not support the pull_request filters {sorted(unknown)}")
    if "branches" in filters and not any(matches(pattern, base) for pattern in filters["branches"]):
        return False
    return "paths" not in filters or any(matches(pattern, file) for pattern in filters["paths"] for file in files)


def judge(expected, runs):
    """Return (failed, waiting, missing) workflow paths. `runs` holds the other workflows' runs."""
    latest = {}
    for run in sorted(runs, key=lambda run: run["id"]):
        latest[run["path"].split("@")[0]] = run
    failed, waiting = [], []
    for path, run in sorted(latest.items()):
        # action_required: a maintainer has not yet approved the run of a fork.
        if run["status"] != "completed" or run["conclusion"] == "action_required":
            waiting.append(path)
        elif run["conclusion"] not in ("success", "skipped"):
            failed.append(path)
    return failed, waiting, sorted(set(expected) - set(latest))


def gh(*arguments):
    return subprocess.check_output(["gh", "api", *arguments], text=True)


def main():
    repository = os.environ["GITHUB_REPOSITORY"]
    pull = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())["pull_request"]
    own = json.loads(gh(f"repos/{repository}/actions/runs/{os.environ['GITHUB_RUN_ID']}"))
    own_path = own["path"].split("@")[0]
    # Runs for the same event start together. Older runs of this commit are from an earlier event.
    since = datetime.fromisoformat(own["created_at"]) - timedelta(minutes=2)
    # The diff that GitHub's path filter uses. HEAD is the merge commit, so HEAD^1 is the base now.
    # The pull request's file list and base SHA can be older than that.
    diff = subprocess.check_output(["git", "diff", "--name-only", "-z", f"HEAD^1...{pull['head']['sha']}"])
    files = [os.fsdecode(name) for name in diff.split(b"\0") if name]

    expected = []
    for file in sorted(Path(".github/workflows").glob("*.y*ml")):
        path = file.as_posix()
        if path != own_path and applies(yaml.safe_load(file.read_text()), pull["base"]["ref"], files):
            expected.append(path)
    print("Workflows that apply:", ", ".join(expected) or "none", flush=True)
    for path in expected:
        if len(files) > GITHUB_PATH_FILTER_FILES and not applies(
            yaml.safe_load(Path(path).read_text()), pull["base"]["ref"], files[:GITHUB_PATH_FILTER_FILES]
        ):
            print(f"::warning::{path} matches only after file {GITHUB_PATH_FILTER_FILES}. GitHub can skip it.")

    started = time.monotonic()
    while True:
        # GitHub can take some seconds to list the runs of one event.
        time.sleep(POLL)
        listed = json.loads(gh(f"repos/{repository}/actions/runs?head_sha={pull['head']['sha']}&event=pull_request&per_page=100"))
        runs = [
            run for run in listed["workflow_runs"]
            if run["path"].split("@")[0] != own_path and datetime.fromisoformat(run["created_at"]) >= since
        ]
        failed, waiting, missing = judge(expected, runs)
        if failed:
            raise SystemExit("::error::Failed or cancelled: " + ", ".join(failed) + ". Fix it, then run this job again.")
        if missing and time.monotonic() - started > START_LIMIT:
            raise SystemExit("::error::These workflows apply but did not start: " + ", ".join(missing))
        if not waiting and not missing:
            print("All checks that apply succeeded.")
            return
        print("Waiting for:", ", ".join(waiting + missing), flush=True)


if __name__ == "__main__":
    main()
