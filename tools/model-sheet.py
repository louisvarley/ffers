"""A close-up sheet of every station model with its own textures, to check for missing
pictures, smearing and holes before it goes into the game.

Needs Python with numpy and Pillow. Run from anywhere:

    python -I tools/model-sheet.py [sheet.png]
"""

import sys
import tomllib
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

Image.MAX_IMAGE_PIXELS = None
ASSETS = Path(__file__).resolve().parent.parent / "assets" / "Cargo"
SIDE = 520
SKIP = {"floor-panel", "trim"}


def read(folder):
    art = tomllib.loads((folder / "model.toml").read_text(encoding="utf-8"))
    points, uvs, faces = [], [], {}
    material = ""
    for line in (folder / art["mesh"]).read_text(encoding="utf-8", errors="replace").splitlines():
        f = line.split()
        if not f:
            continue
        if f[0] == "v":
            points.append(f[1:4])
        elif f[0] == "vt":
            uvs.append(f[1:3])
        elif f[0] == "usemtl":
            material = f[1]
        elif f[0] == "f" and not material.startswith("Dekal"):
            c = [(x.split("/") + [""])[:2] for x in f[1:]]
            for i in range(1, len(c) - 1):
                faces.setdefault(material, []).append([c[0], c[i], c[i + 1]])
    maps = art.get("material_maps", {})
    if folder.name == "board":
        faces = {"Skin1": sum(faces.values(), [])}
    return np.array(points, float), np.array(uvs or [[0, 0]], float), faces, maps


def index(text, count):
    at = int(text)
    return at - 1 if at > 0 else count + at


def render(folder):
    points, uvs, faces, maps = read(folder)
    yaw, pitch = 0.6, 0.35
    if folder.name.startswith(("door", "vent", "board")):
        yaw = 0.25
    c, s, cp, sp = np.cos(yaw), np.sin(yaw), np.cos(pitch), np.sin(pitch)
    turn = np.array([[1, 0, 0], [0, cp, -sp], [0, sp, cp]]) @ np.array(
        [[c, 0, s], [0, 1, 0], [-s, 0, c]]
    )
    view = points @ turn.T
    low, high = view.min(0), view.max(0)
    scale = 0.94 * SIDE / max(high[0] - low[0], high[1] - low[1])
    screen = np.empty_like(view)
    screen[:, 0] = (view[:, 0] - (low[0] + high[0]) / 2) * scale + SIDE / 2
    screen[:, 1] = SIDE / 2 - (view[:, 1] - (low[1] + high[1]) / 2) * scale
    screen[:, 2] = view[:, 2]
    image = np.full((SIDE, SIDE, 3), (50, 0, 50), np.float32)
    depth = np.full((SIDE, SIDE), -np.inf)
    total, missing = 0, []
    for material, list_ in faces.items():
        path = maps.get(material, {}).get("albedo")
        picture = None
        if path:
            picture = np.asarray(Image.open(folder / path).convert("RGB"), np.float32)
        else:
            missing.append(material)
        total += len(list_)
        for face in list_:
            v = [index(a, len(points)) for a, _ in face]
            p = screen[v]
            t = np.array(
                [uvs[index(b, len(uvs))] if b else (0, 0) for _, b in face], float
            )
            area = (p[1, 0] - p[0, 0]) * (p[2, 1] - p[0, 1]) - (p[2, 0] - p[0, 0]) * (
                p[1, 1] - p[0, 1]
            )
            if abs(area) < 1e-9:
                continue
            x0, y0 = np.maximum(np.floor(p[:, :2].min(0)).astype(int), 0)
            x1, y1 = np.minimum(np.ceil(p[:, :2].max(0)).astype(int) + 1, SIDE)
            if x1 <= x0 or y1 <= y0:
                continue
            gx, gy = np.meshgrid(np.arange(x0, x1) + 0.5, np.arange(y0, y1) + 0.5)
            a = ((p[1, 0] - gx) * (p[2, 1] - gy) - (p[2, 0] - gx) * (p[1, 1] - gy)) / area
            b = ((p[2, 0] - gx) * (p[0, 1] - gy) - (p[0, 0] - gx) * (p[2, 1] - gy)) / area
            d = 1 - a - b
            z = a * p[0, 2] + b * p[1, 2] + d * p[2, 2]
            mask = (a >= -1e-6) & (b >= -1e-6) & (d >= -1e-6) & (z > depth[y0:y1, x0:x1])
            if not mask.any():
                continue
            depth[y0:y1, x0:x1][mask] = z[mask]
            normal = np.cross(view[v[1]] - view[v[0]], view[v[2]] - view[v[0]])
            normal /= np.linalg.norm(normal) + 1e-12
            light = 0.45 + 0.65 * abs(normal @ np.array([0.35, 0.55, 0.76]))
            if picture is None:
                colour = np.array((255, 0, 255), np.float32)
            else:
                uv = a[..., None] * t[0] + b[..., None] * t[1] + d[..., None] * t[2]
                uv = np.mod(uv[mask], 1.0)
                h, w = picture.shape[:2]
                colour = picture[
                    ((1 - uv[:, 1]) * (h - 1)).astype(int), (uv[:, 0] * (w - 1)).astype(int)
                ]
            image[y0:y1, x0:x1][mask] = colour * light
    out = Image.fromarray(image.clip(0, 255).astype(np.uint8))
    note = f"{folder.name}  {total} tris" + (f"  NO TEXTURE: {missing}" if missing else "")
    ImageDraw.Draw(out).text((6, SIDE - 16), note, fill=(255, 255, 0))
    print(note, flush=True)
    return out


def main():
    target = sys.argv[1] if len(sys.argv) > 1 else "model-sheet.png"
    folders = [
        f for f in sorted(ASSETS.iterdir()) if (f / "model.toml").is_file() and f.name not in SKIP
    ]
    sheet = Image.new("RGB", (SIDE * 4, SIDE * ((len(folders) + 3) // 4)))
    for at, folder in enumerate(folders):
        sheet.paste(render(folder), ((at % 4) * SIDE, (at // 4) * SIDE))
    sheet.save(target)
    print(target)


if __name__ == "__main__":
    main()
