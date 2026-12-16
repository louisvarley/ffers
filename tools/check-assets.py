"""Check the tracked assets/ tree before a release.

Fails (exit 1) when:
  - a file or folder name has a space, '+', parentheses or a trailing space;
  - a manifest (*.toml) or material (*.mtl) names a path that does not resolve;
  - a manifest or material uses an absolute, author-machine path.

A manifest path resolves against its own folder, then against
Props/_sources/<library> when it declares `library`, then against assets/.

Usage: python -I tools/check-assets.py [assets-directory]
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "assets"
MESSY = re.compile(r"[ +()]")
STRING = re.compile(r'"([^"\n]+)"')
LIBRARY = re.compile(r'^\s*library\s*=\s*"([^"]+)"', re.MULTILINE)
# assets/ffed3d keeps FFED3D's own file names (the lookup contract), and its
# numbered meshes are supplied by the FFED3D installation when not stored here.
FFED3D = "ffed3d"

errors = []


def rel(path):
    return path.relative_to(ASSETS).as_posix()


def check_names():
    for path in ASSETS.rglob("*"):
        if rel(path).split("/")[0] == FFED3D:
            continue
        name = path.name
        if name != name.rstrip() or MESSY.search(name):
            errors.append(f"name: {rel(path)}")


def is_absolute(value):
    return value.startswith("/") or re.match(r"^[A-Za-z]:[\\/]", value) or value.startswith("\\\\")


def resolves(base, value, library):
    candidates = [base / value]
    if library:
        candidates.append(ASSETS / "Props" / "_sources" / library / value)
    candidates.append(ASSETS / value)
    return any(c.is_file() or c.is_dir() for c in candidates)


def check_manifests():
    for manifest in ASSETS.rglob("*.toml"):
        in_ffed3d = rel(manifest).split("/")[0] == FFED3D
        text = manifest.read_text(encoding="utf-8", errors="replace")
        lib = LIBRARY.search(text)
        library = lib.group(1) if lib else None
        for value in STRING.findall(text):
            if not re.search(r"\.(png|jpg|jpeg|tga|dds|obj|mtl|x|fbx|glb|wav|mp3|webp)$", value, re.I):
                continue
            if in_ffed3d and value == "model.x":
                continue
            if is_absolute(value):
                errors.append(f"absolute path in {rel(manifest)}: {value}")
            elif not resolves(manifest.parent, value, library):
                errors.append(f"missing in {rel(manifest)}: {value}")


def check_materials():
    for mtl in ASSETS.rglob("*.mtl"):
        for line in mtl.read_text(encoding="utf-8", errors="replace").splitlines():
            if not line.lower().startswith("map_"):
                continue
            value = line.split()[-1]
            if is_absolute(value) or ":" in value:
                errors.append(f"absolute path in {rel(mtl)}: {value}")
            elif not resolves(mtl.parent, value, None):
                errors.append(f"missing in {rel(mtl)}: {value}")


def main():
    check_names()
    check_manifests()
    check_materials()
    print(f"checked {ASSETS}")
    for error in errors[:200]:
        print("  ", error)
    print(f"errors: {len(errors)}")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
