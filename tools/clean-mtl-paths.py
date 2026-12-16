"""Rewrite texture paths in .mtl files under assets/ to paths relative to each file.

Absolute author-machine paths and paths that do not resolve are replaced with the
texture's relative path when exactly one file of that name exists under assets/.
Anything else is reported and left unchanged. Options such as -bm are kept.

Usage: python -I tools/clean-mtl-paths.py [--dry-run]
"""

import os
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "assets"
ARG_OPTIONS = {"-s", "-o", "-t", "-bm", "-texres", "-mm", "-boost", "-imfchan", "-type"}
DRY = "--dry-run" in sys.argv


def split_map_line(line):
    """Return (prefix_text, path) for a `map_*` line, or None."""
    stripped = line.strip()
    if not stripped.lower().startswith("map_"):
        return None
    tokens = stripped.split()
    head = [tokens[0]]
    i = 1
    while i < len(tokens) and tokens[i].startswith("-"):
        head.append(tokens[i])
        n = 3 if tokens[i] in ("-s", "-o", "-t") else 1
        if tokens[i] == "-bm":
            n = 1
        if tokens[i] in ARG_OPTIONS:
            head.extend(tokens[i + 1 : i + 1 + n])
            i += 1 + n
        else:
            i += 1
    path = " ".join(tokens[i:])
    if not path:
        return None
    return " ".join(head), path


def main():
    by_name = defaultdict(list)
    for dirpath, dirnames, filenames in os.walk(ROOT):
        for name in filenames:
            by_name[name.lower()].append(Path(dirpath) / name)

    changed_files = 0
    rewritten = 0
    unresolved = []
    for mtl in sorted(ROOT.rglob("*.mtl")):
        text = mtl.read_text(encoding="utf-8", errors="replace")
        out_lines = []
        file_changed = False
        for line in text.splitlines(keepends=True):
            body = line.rstrip("\r\n")
            ending = line[len(body):]
            parsed = split_map_line(body)
            if parsed is None:
                out_lines.append(line)
                continue
            prefix, path = parsed
            normalised = path.replace("\\", "/")
            local = (mtl.parent / normalised).resolve()
            if ":" not in normalised and not normalised.startswith("/") and local.is_file():
                out_lines.append(line)
                continue
            basename = normalised.rsplit("/", 1)[-1]
            matches = by_name.get(basename.lower(), [])
            if len(matches) == 1:
                rel = os.path.relpath(matches[0], mtl.parent).replace("\\", "/")
                out_lines.append(f"{prefix} {rel}{ending}")
                rewritten += 1
                file_changed = True
            else:
                unresolved.append((str(mtl.relative_to(ROOT)), path, len(matches)))
                out_lines.append(line)
        if file_changed:
            changed_files += 1
            if not DRY:
                mtl.write_text("".join(out_lines), encoding="utf-8", newline="")
    print(f"files changed: {changed_files}, references rewritten: {rewritten}")
    print(f"unresolved: {len(unresolved)}")
    for item in unresolved[:60]:
        print("  ", item)


if __name__ == "__main__":
    main()
