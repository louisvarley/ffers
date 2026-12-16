#!/usr/bin/env python3
"""Run the `#[ignore]` tests that only need this checkout's local inputs.

CI cannot run these (they need the player's own game data and art), so they only
guard anything when someone runs them here:

    python tools/test-local.py                 # run them
    python tools/test-local.py --list          # what would run, what is left out
    python tools/test-local.py --data PATH     # a different content cache

Left out, with the reason printed: tests that compare with reference traces or
vectors (`tools/reference/verify-all.py` runs those), tests that need an input
this checkout does not have, tests that only write pictures or timings, and the
installer test, which writes into the folder it is given.

The full cargo output goes to `.cache/test-local.log`. Exit status is cargo's.
"""

from __future__ import annotations

import argparse
import collections
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOG = ROOT / ".cache" / "test-local.log"
MUSIC_TEST = "first_run_renderer_generates_all_seventeen_local_tracks"

# (why it is left out, pattern over the ignore reason). First match wins.
LEFT_OUT = [
    ("reference traces or vectors: tools/reference/verify-all.py",
     r"(?i)trace|vectors|oracle|verify-|reference|jjffe|_RECORDS"),
    ("writes pictures or timings for a person",
     r"(?i)for a person|profile|census|dump"),
    ("writes into the folder it is given", r"FFED3DAJ|FFE_FFED3D_ROOT"),
]
# (variable named in an ignore reason, where this checkout would hold it).
OPTIONAL_INPUTS = [
    ("FFE_ELITE_II", "elite2"),
    ("FFE_FMV_ROOT", "FMVs"),
    ("FFE_EXECUTION_CACHE", None),
    ("FFE_SCENERY_DIR", "assets"),
    ("FFED3D", "ffed3d"),
]

IGNORE = re.compile(r'#\[ignore(?:\s*=\s*"((?:[^"\\]|\\.)*)")?\s*\]')
FUNCTION = re.compile(r"\bfn\s+([A-Za-z0-9_]+)")


def ignored_tests():
    """Yield (file, test name, reason) for every ignored test in the crates."""
    for path in sorted((ROOT / "crates").rglob("*.rs")):
        text = path.read_text(encoding="utf-8", errors="replace")
        for found in IGNORE.finditer(text):
            line_start = text.rfind("\n", 0, found.start()) + 1
            if text[line_start:found.start()].strip():
                continue  # the attribute quoted in a comment
            name = FUNCTION.search(text, found.end())
            if name:
                yield path.relative_to(ROOT), name.group(1), found.group(1) or ""


def left_out_because(reason: str) -> str | None:
    for why, pattern in LEFT_OUT:
        if re.search(pattern, reason):
            return why
    for variable, place in OPTIONAL_INPUTS:
        if variable in reason and (place is None or not (ROOT / place).exists()):
            return f"input not in this checkout: {variable}"
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--data", type=Path, help="content cache (data.bin)")
    parser.add_argument("--list", action="store_true", help="only say what would run")
    parser.add_argument("-p", "--package", help="one crate instead of the workspace")
    args = parser.parse_args()

    caches = [args.data] if args.data else [
        ROOT / ".cache/ui11/data.bin",
        ROOT / "target/release/data.bin",
        ROOT / "data.bin",
    ]
    data = next((c.resolve() for c in caches if c and c.is_file()), None)
    if data is None:
        print("no content cache found; build one or pass --data", file=sys.stderr)
        return 2

    run, skipped = [], collections.defaultdict(list)
    for path, name, reason in ignored_tests():
        why = left_out_because(reason)
        if why:
            skipped[why].append(name)
        else:
            run.append((path, name))

    print(f"content cache: {data}")
    print(f"to run: {len(run)} ignored tests")
    for why, names in sorted(skipped.items()):
        print(f"left out: {len(names):4} ({why})")
    if args.list:
        for path, name in run:
            print(f"  {path.as_posix()}: {name}")
        return 0

    shots = tempfile.mkdtemp(prefix="ffe-test-local-")
    environment = dict(os.environ)
    for variable in ("FFE_WORLD_CACHE", "FFE_INTRO_CACHE", "FFE_GAMEOVER_CACHE"):
        environment[variable] = str(data)
    environment["FFE_SHOT_DIR"] = shots
    for variable, place in (("FFE_GAME", "game"), ("FFED3D_DIR", "ffed3d"),
                            ("FFE_SCENERY_DIR", "assets"),
                            ("FFE_ELITE_II", "elite2")):
        if (ROOT / place).exists():
            environment[variable] = str(ROOT / place)

    # libtest's --skip matches substrings, so a left-out name that is part of a
    # wanted name would drop that one too: say so instead of hiding it.
    names = sorted({n for group in skipped.values() for n in group} | {MUSIC_TEST})
    wanted = {name for _, name in run}
    hidden = sorted(w for w in wanted if any(n in w for n in names))
    if hidden:
        print("also skipped by name overlap:", ", ".join(hidden))

    command = ["cargo", "test", "--release", "--locked", "--no-fail-fast",
               "--lib", "--bins", "--tests"]  # doc examples marked ignore are not tests
    command += ["-p", args.package] if args.package else ["--workspace"]
    command += ["--", "--ignored"]
    for name in names:
        command += ["--skip", name]

    LOG.parent.mkdir(exist_ok=True)
    print(f"pictures: {shots}\nrunning; output in {LOG.relative_to(ROOT).as_posix()}", flush=True)
    with LOG.open("w", encoding="utf-8") as log:
        status = subprocess.run(command, cwd=ROOT, env=environment,
                                stdout=log, stderr=subprocess.STDOUT).returncode

    text = LOG.read_text(encoding="utf-8", errors="replace")
    totals = collections.Counter()
    for line in re.findall(r"^test result: .*$", text, re.M):
        for count, kind in re.findall(r"(\d+) (passed|failed)", line):
            totals[kind] += int(count)
    print(f"passed {totals['passed']}, failed {totals['failed']}")
    for name in re.findall(r"^test (\S+)(?: - [^\n]*?)? \.\.\. FAILED", text, re.M):
        print(f"  FAILED {name}")
    if status and not totals["failed"]:
        print("cargo failed before or between tests; see the log")
    return status


if __name__ == "__main__":
    sys.exit(main())
