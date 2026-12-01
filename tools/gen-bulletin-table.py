#!/usr/bin/env python3
"""Generate crates/ffe-core/src/bulletin_table.rs from the original's tables.

Sources (``ffedat.asm``):
  * ``DATA_005299``: the ``0x98xx``/``0x99xx`` message pointer table. The BBS
    advertisement templates are 0x981a..0x982d; the ff80 strings they embed
    (ship-job descriptions 0x9918..0x991c, removal titles 0x99b4..0x99c3 and
    charity names 0x99d7..0x99de) are copied too.
  * ``DATA_006170``: the 32-entry generator dispatch table ``F621`` indexes
    with ``F922(0x20)``. The listing names are mapped to the Rust variants used
    by ``ffe_core::bulletin``.

The templates are kept as the original's raw bytes (0xff escape codes intact);
``bulletin::render`` expands them the way ``F1343``/``F1348`` do for the codes
the advertisements use.

Usage: tools/gen-bulletin-table.py [ffedat.asm] [out.rs]
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASM = pathlib.Path(
    sys.argv[1] if len(sys.argv) > 1 else ROOT.parent / "jjffe-master" / "ffedat.asm"
)
OUT = pathlib.Path(
    sys.argv[2] if len(sys.argv) > 2 else ROOT / "crates" / "ffe-core" / "src" / "bulletin_table.rs"
)

TEMPLATES = list(range(0x981A, 0x982E))
STRINGS = (
    # The mission reply menu (0x9833..0x983f) and the reply/completion pages
    # F521/F534/F303/F306/F307 expand (0x991d..0x9930). They live in the same
    # DATA_005299 table as the advertisements.
    list(range(0x9833, 0x9840))
    + list(range(0x9854, 0x9858))
    + list(range(0x9918, 0x991D))
    + list(range(0x991D, 0x9931))
    + list(range(0x996E, 0x997E))
    # F524/F525's answers to "Why so much money?" and "Will there be any
    # problems?": the passage reasons 0x997e..0x999d and the danger answers
    # 0x999e..0x99ad (DATA_006036..DATA_006083).
    + list(range(0x997E, 0x99AE))
    + list(range(0x99B4, 0x99C4))
    # F460/F467/F496/F502/F508/F509/F518's rows and pages, hand-added with the
    # military briefing (they are in the same DATA_005299 table).
    + list(range(0x9858, 0x9869))
    + [0x98F8]
    + list(range(0x990C, 0x9912))
    + list(range(0x9958, 0x995C))
    + list(range(0x99C4, 0x99CC))
    + list(range(0x99D7, 0x99DF))
    # F474's crew interview: its rows 0x9841..0x9846, then F474/F476/F477/F482's
    # pages 0x9931..0x9938 and F477's eight skill answers 0x9939..0x9940.
    + list(range(0x9841, 0x9847))
    + list(range(0x9931, 0x9941))
    # F343's in-flight comms rows (0x9800..0x9809, 0x9830, 0x9831), F366's fine
    # pages (0x9950/0x9951) and F369-F377's replies (0x99cc..0x99d5).
    + list(range(0x9800, 0x980A))
    + [0x9830, 0x9831, 0x9950, 0x9951]
    + list(range(0x99CC, 0x99D6))
    # F552's police desk: its rows 0x984b..0x9852 and F543-F551's pages
    # 0x9949..0x994f.
    + list(range(0x984B, 0x9853))
    + list(range(0x9949, 0x9950))
    + [0x9953]
    # F483's missing-person conversation: rows 0x9847..0x984a and pages
    # 0x9941..0x9948 (0x991f is already in the reply pages).
    + list(range(0x9847, 0x984B))
    + list(range(0x9941, 0x9949))
    # F457/F458's donations (0x986e rows, 0x99df..0x99e1 pages) and
    # F518/F519's commodity sale (0x9840 row, 0x992e page, 0x98e5/0x98e7).
    + [0x986E, 0x99DF, 0x99E0, 0x99E1, 0x9840, 0x992E, 0x98E5, 0x98E7, 0x982A]
)

# DATA_005104 is the 0x9cxx table F1343's ff9c handler expands: the civilian
# and military completion pages F303/F306/F307 write.
COMPLETION = (
    list(range(0x9C29, 0x9C3B))
    + list(range(0x9C67, 0x9C71))
    # F313's crew roster: its title (0x9c08), a member's line (0x9c19), the
    # unpaid wages (0x9c1a) and next payday (0x9c1b) lines, dismissed (0x9c1c)
    # and "only when docked" (0x9c1d).
    + [0x9C08, 0x9C19, 0x9C1A, 0x9C1B, 0x9C1C, 0x9C1D]
)

GENERATOR_NAMES = {
    "FUNC_000639": "Goods",
    "FUNC_000640": "GoodsRandom",
    "FUNC_000636": "HistoryWanted",
    "FUNC_000637": "MissingPerson",
    "FUNC_000638": "ShipJob",
    "FUNC_000641": "Commodity",
    "FUNC_000642": "Military",
    "FUNC_000643": "Removal",
    "FUNC_000644": "Crew",
    "FUNC_000645": "Charity",
}


def pointers(lines, label):
    start = next(i for i, line in enumerate(lines) if line.strip().startswith(label + ":"))
    out = []
    for line in lines[start + 1:]:
        text = line.strip()
        if text.startswith("dd "):
            out.append(text.split()[1].split(";")[0].strip())
        elif text == "":
            continue
        else:
            break
    return out


def main():
    lines = ASM.read_text(encoding="latin-1").splitlines()
    pointers_5299 = pointers(lines, "DATA_005299")
    pointers_5104 = pointers(lines, "DATA_005104")
    assert len(pointers_5299) == 0x1E8 or len(pointers_5299) >= 0x1DF, len(pointers_5299)
    assert len(pointers_5104) >= 0x71, len(pointers_5104)
    labels = {}
    for i, line in enumerate(lines):
        name = line.strip()
        if name.startswith("DATA_") and name.endswith(":"):
            labels[name[:-1]] = i

    def raw(pointer):
        index = labels[pointer]
        out = []
        for line in lines[index + 1:]:
            text = line.strip()
            if not text.startswith("db"):
                break
            body = text[2:].split(";")[0]
            # Quoted strings may contain commas ("permit, and if so ..."), so
            # split with the quote groups as single tokens rather than on every
            # comma.
            for token in re.findall(r"'[^']*'|\"[^\"]*\"|0x[0-9A-Fa-f]+|\d+", body):
                token = token.strip()
                if token.startswith("'") or token.startswith('"'):
                    out.extend(token[1:-1].encode("latin-1"))
                elif token.lower().startswith("0x"):
                    value = int(token, 16)
                    if value == 0:
                        return bytes(out)
                    out.append(value)
                elif token:
                    value = int(token)
                    if value == 0:
                        return bytes(out)
                    out.append(value & 0xFF)
        return bytes(out)

    def rust_bytes(data):
        # Byte string with every byte escaped; keeps the ff codes visible.
        return 'b"' + "".join("\\x%02x" % byte for byte in data) + '"'

    def dwords(label, count):
        start = next(i for i, line in enumerate(lines) if line.strip().startswith(label + ":"))
        values = []
        for line in lines[start + 1:]:
            text = line.strip()
            if not text.startswith("db"):
                break
            for token in text[2:].split(";")[0].split(","):
                token = token.strip()
                if token:
                    values.append(int(token, 16) if token.startswith("0x") else int(token))
        assert len(values) >= 4 * count, (label, len(values))
        return [
            int.from_bytes(bytes(values[4 * i:4 * i + 4]), "little") for i in range(count)
        ]

    danger_money = dwords("DATA_006173", 16)
    danger_mult = dwords("DATA_006174", 16)

    dispatch_start = next(
        i for i, line in enumerate(lines) if line.strip().startswith("DATA_006170:")
    )
    dispatch = []
    for line in lines[dispatch_start + 1:]:
        text = line.strip()
        match = re.match(r"dd\s+(\w+)", text)
        if not match:
            break
        name = match.group(1)
        if name not in GENERATOR_NAMES:
            raise SystemExit(f"unknown BBS generator {name}")
        dispatch.append(GENERATOR_NAMES[name])
    assert len(dispatch) == 32, len(dispatch)

    out = [
        "//! The original's bulletin-board templates and generator table.",
        "//!",
        "//! `DATA_005299`'s 0x981a..0x982d advertisements keep their 0xff escape",
        "//! codes; `DATA_006170` is the 32-entry dispatch table F621 calls with",
        "//! `F922(0x20)`. Generated by `tools/gen-bulletin-table.py`; do not edit",
        "//! by hand.",
        "",
        "use crate::bulletin::Generator;",
        "",
        "/// `DATA_005299`'s advertisement templates, in code order.",
        "pub const TEMPLATES: [(u16, &[u8]); %d] = [" % len(TEMPLATES),
    ]
    for code in TEMPLATES:
        out.append(f"    (0x{code:04x}, {rust_bytes(raw(pointers_5299[code & 0x1FF]))}),")
    out.append("];")
    out.append("")
    out.append("/// The embedded ff80 strings the advertisement templates use.")
    out.append("pub const STRINGS: [(u16, &[u8]); %d] = [" % len(STRINGS))
    for code in STRINGS:
        out.append(f"    (0x{code:04x}, {rust_bytes(raw(pointers_5299[code & 0x1FF]))}),")
    out.append("];")
    out.append("")
    out.append("/// `DATA_005104`: the 0x9cxx completion/message pages (F303/F306/F307).")
    out.append("pub const COMPLETION: [(u16, &[u8]); %d] = [" % len(COMPLETION))
    for code in COMPLETION:
        out.append(f"    (0x{code:04x}, {rust_bytes(raw(pointers_5104[code & 0x1FF]))}),")
    out.append("];")
    out.append("")
    out.append("/// `DATA_006170`: the generator F621 selects for each of its 32 slots.")
    out.append("pub const GENERATORS: [Generator; 32] = [")
    for name in dispatch:
        out.append(f"    Generator::{name},")
    out.append("];")
    out.append("")
    out.append("/// `DATA_006173`: the extra danger money by the random draw's high nibble.")
    out.append("pub const DANGER_MONEY: [u32; 16] = [")
    out.append("    " + ", ".join(str(value) for value in danger_money) + ",")
    out.append("];")
    out.append("")
    out.append("/// `DATA_006174`: the local danger multiplier for pass/parcel rewards.")
    out.append("pub const DANGER_MULTIPLIER: [u32; 16] = [")
    out.append("    " + ", ".join(str(value) for value in danger_mult) + ",")
    out.append("];")
    out.append("")
    OUT.write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
    print(f"{OUT}: {len(TEMPLATES)} templates, {len(STRINGS)} strings, {len(dispatch)} generators")


if __name__ == "__main__":
    raise SystemExit(main())
