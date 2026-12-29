#!/usr/bin/env python3
"""Build a disposable local integration tree until the shared crates reach main."""

import argparse
import json
import shutil
import subprocess
from pathlib import Path

args = argparse.ArgumentParser(description=__doc__)
args.add_argument("libraries", type=Path)
args.add_argument("destination", type=Path)
opts = args.parse_args()
source = Path(__file__).resolve().parents[1]
root = opts.destination.resolve()
libs = opts.libraries.resolve() / "crates"
root.mkdir(mode=0o700, exist_ok=False)
# Only tracked client files enter the snapshot. Keep the checkout and release pins intact.
files = (
    subprocess.check_output(["git", "ls-files", "-z"], cwd=source).decode().split("\0")
)
for name in filter(None, files):
    target = root / name
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source / name, target, follow_symlinks=False)


def change(file, old, new):
    path = root / file
    text = path.read_text()
    if text.count(old) != 1:
        raise SystemExit(f"Recheck pilot registration in {file}")
    path.write_text(text.replace(old, new))


def dependency(name):
    path = libs / name
    if not (path / "Cargo.toml").exists():
        raise SystemExit(f"Missing {name}")
    return f"{name} = {{ path = {json.dumps(str(path))} }}"


for name in ["linchpin-llm", "linchpin-llm-openai", "linchpin-guard"]:
    old = next(
        line
        for line in (root / "Cargo.toml").read_text().splitlines()
        if line.startswith(name + " = ")
    )
    change("Cargo.toml", old, dependency(name))
app = "services/app/"
change(
    app + "Cargo.toml",
    "[dependencies]",
    "[dependencies]\n"
    + dependency("linchpin-chat")
    + "\n"
    + dependency("linchpin-html"),
)
change(
    app + "Cargo.toml",
    "[dev-dependencies]",
    '[dev-dependencies]\nlinchpin-mcp-client = { path = '
    + json.dumps(str(libs / "mcp-client"))
    + " }",
)
router = app + "src/router.rs"
change(router, "mod capture;", "mod capture;\nmod chat;")
change(
    router,
    ".merge(draft::routes())",
    ".merge(draft::routes())\n        .merge(chat::routes(&state))\n        .layer(axum::middleware::from_fn_with_state(state.clone(), chat::menu))",
)
change(
    router,
    "let sections = if current.starts_with",
    "let pilot_shell = chat::placements(shell, current);\n    let shell = pilot_shell.as_ref().unwrap_or(shell);\n    let sections = if current.starts_with",
)
shutil.copy2(root / app / "chat-pilot/chat.rs", root / app / "src/router/chat.rs")
(root / app / "src/router/chat").mkdir(exist_ok=True)
shutil.copy2(root / app / "chat-pilot/saved.rs", root / app / "src/router/chat/saved.rs")
for module in ["samples", "tools"]:
    shutil.copy2(root / app / f"chat-pilot/{module}.rs", root / app / f"src/router/chat/{module}.rs")
shutil.copy2(root / app / "chat-pilot/tests.rs", root / app / "tests/it/chat.rs")
change(app + "tests/it/main.rs", "mod assistant;", "mod assistant;\nmod chat;")
change(app + "tests/it/draft.rs", "struct Desk {", "pub(super) struct Desk {")
change(
    app + "tests/it/draft.rs",
    "    fn new(editor: bool)",
    '    pub(super) async fn sample(&self) -> String { data(&self.blank(ADA,KIND).await,"id").to_owned() }\n    pub(super) fn new(editor: bool)',
)
change(
    app + "tests/it/draft.rs",
    "    draft: Arc<DraftState>,",
    "    pub(super) draft: Arc<DraftState>,",
)
subprocess.run(
    [
        "scripts/cargo-local.sh",
        "metadata",
        "--offline",
        "--format-version",
        "1",
        "--no-deps",
    ],
    cwd=root,
    check=True,
    stdout=subprocess.DEVNULL,
)
