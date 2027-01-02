# /// script
# requires-python = ">=3.14"
# ///
"""Commit every distinct state of the Rust and Cargo files under each app directory.

Usage: watch.py <apps> <histories>. Each <apps>/<model>/<task> gets a bare
history in <histories>/<model>-<task>.git. Stop it with Ctrl-C.
"""

import os
import subprocess
import sys
import time
from pathlib import Path

apps, histories = (Path(arg).resolve() for arg in sys.argv[1:3])
IDENTITY = {f"GIT_{role}_{key}": "watch" for role in ("AUTHOR", "COMMITTER") for key in ("NAME", "EMAIL")}


def state(app: Path) -> dict[str, tuple[int, int]]:
    files = {}
    for root, dirs, names in os.walk(app):
        dirs[:] = [name for name in dirs if name not in {"target", ".git", "node_modules"}]
        for name in names:
            if name.endswith(".rs") or name in {"Cargo.toml", "Cargo.lock"}:
                path = Path(root, name)
                try:
                    stat = path.stat()
                except FileNotFoundError:
                    continue
                files[str(path.relative_to(app))] = (stat.st_mtime_ns, stat.st_size)
    return files


seen: dict[Path, dict[str, tuple[int, int]]] = {}
while True:
    for app in apps.glob("*/*/"):
        files = state(app)
        if not files or files == seen.get(app):
            continue
        store = histories / f"{app.parent.name}-{app.name}.git"
        git = ["git", "-c", "core.bare=false", f"--git-dir={store}", f"--work-tree={app}"]
        if not store.exists():
            subprocess.run(["git", "init", "--quiet", "--bare", store], check=True)
        known = subprocess.run([*git, "ls-files", "-z"], cwd=app, check=True, capture_output=True).stdout
        paths = {*files, *filter(None, known.decode().split("\0"))}
        added = subprocess.run(
            [*git, "add", "--force", "--all", "--pathspec-from-file=-", "--pathspec-file-nul"],
            cwd=app, input="\0".join(sorted(paths)).encode(),
        )
        if added.returncode:
            continue
        seen[app] = files
        if subprocess.run([*git, "diff", "--cached", "--quiet"], cwd=app).returncode:
            subprocess.run([*git, "commit", "--quiet", "-m", "state"], cwd=app, check=True, env=os.environ | IDENTITY)
    time.sleep(1)
