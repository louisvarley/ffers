#!/usr/bin/env python3
"""Check that presentation enhancements leave the simulation alone.

Replays one recording three times with FFE_TRACE_REPLAY_STATE and compares the
per-frame state lines:

  1. every enhancement off (the baseline);
  2. every enhancement off again (the replay itself must be repeatable);
  3. the presentation-only enhancements on (must match the baseline).

Local only: needs the release build, your game files and a recording. It opens a
game window for each run. Saves go to a temporary root, never your own.

    python tools/replay-compare.py recordings/FILE.ffe-input
"""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
# Display or file output only, with no button that would take a recorded click.
PRESENTATION = [
    "npc_speed",
    "edge_indicator",
    "velocity_markers",
    "laser_sight",
    "mission_tracker",
    "market_average",
    "autosave",
    "living_planets",
    "station_interiors",
]
CONFIG = "# config: "


def variant(recording: Path, switched_on: list[str], target: Path) -> None:
    """The recording with every enhancement off except `switched_on`."""
    lines = recording.read_text(encoding="utf-8").splitlines()
    kept = [l for l in lines if not l.startswith(CONFIG + "enhancement.")]
    configs = [i for i, l in enumerate(kept) if l.startswith(CONFIG)]
    if not configs:
        sys.exit(f"{recording} holds no preferences; record it again.")
    added = [f"{CONFIG}enhancement.{key}=on" for key in switched_on]
    at = configs[-1] + 1
    target.write_text("\n".join(kept[:at] + added + kept[at:]) + "\n", encoding="utf-8")


def trace(exe: Path, root: Path, recording: Path) -> list[str]:
    shutil.rmtree(root / "saves", ignore_errors=True)
    command = [str(exe), "--root", str(root), "--game", str(REPO / "game")]
    if (REPO / "ffed3d").is_dir():
        command += ["--ffed3d", str(REPO / "ffed3d")]
    command += ["--replay", str(recording), "--replay-exit"]
    env = dict(os.environ, FFE_TRACE_REPLAY_STATE="1")
    run = subprocess.run(command, env=env, capture_output=True, text=True, errors="replace")
    states = [l for l in run.stderr.splitlines() if l.startswith("REPLAY_STATE ")]
    if run.returncode != 0 or not states:
        sys.exit(f"The replay failed (exit {run.returncode}):\n{run.stderr[-2000:]}")
    return states


def compare(name: str, base: list[str], other: list[str]) -> bool:
    for index, (a, b) in enumerate(zip(base, other)):
        if a != b:
            print(f"FAIL {name}: differs first at frame {index}\n  {a}\n  {b}")
            return False
    if len(base) != len(other):
        print(f"FAIL {name}: {len(base)} frames against {len(other)}")
        return False
    print(f"PASS {name}: {len(base)} frames identical")
    return True


def main() -> int:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    recording = Path(sys.argv[1]).resolve()
    exe = REPO / "target" / "release" / ("ffers.exe" if os.name == "nt" else "ffe-rs")
    if not exe.is_file():
        sys.exit("Build first: cargo build --release -p ffe-rs")
    with tempfile.TemporaryDirectory(prefix="ffe-replay-") as scratch:
        root = Path(scratch)
        for name in ("data.bin", "music.bin", "asset.bin"):
            if (REPO / name).is_file():
                shutil.copy(REPO / name, root / name)
        off, on = root / "off.ffe-input", root / "on.ffe-input"
        variant(recording, [], off)
        variant(recording, PRESENTATION, on)
        base = trace(exe, root, off)
        repeatable = compare("replay is repeatable", base, trace(exe, root, off))
        unchanged = compare("presentation enhancements", base, trace(exe, root, on))
    return 0 if repeatable and unchanged else 1


if __name__ == "__main__":
    sys.exit(main())
