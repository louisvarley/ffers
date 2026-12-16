"""Bake the bought sci-fi boxes, containers, doors, screen surround, vent and floor
panel into the compact form the station interiors draw (enhancement-27):
`assets/Cities/cargo.bin` and its textures beside it. `ffe-tools pack-assets` then packs them into
asset.bin. Only the models the game draws are baked.

Needs Python with numpy and Pillow, and Windows' tar (which reads RAR). Run from
anywhere:

    python -I tools/bake-cargo.py

The sources are read from assets/new and are not changed. They are unpacked into a
temporary folder that is removed afterwards; nothing in them is run.

cargo.bin has props.bin's layout: "FFEPROP1", u32 models, then for each: u8 name
length, name, u32 first texture (n: cargo-(n-1).png), u32 textures (colour, then
relief and roughness), u32 triangles, and for each corner of each triangle: position
(3 f32; x right, y up, z forward, standing on y = 0, in the source's own units),
normal (3 f32), uv (2 f32).

The pack's containers have no textures: they take a palette whose upper half is
metal and lower half plastic, which the game reads from the uv.
"""

import heapq
import io
import math
import os
import re
import struct
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
NEW = ROOT.parent / "ffers-art-source" / "new"
OUT = ROOT / "assets" / "Cities"
SIDE = 512
# A door fills the view, so its maps are as fine as the renderer keeps.
DOOR_SIDE = 2048

# The textured boxes: name, archive, colour, relief (DirectX), then roughness as a
# grey map ("rough") or the alpha of a smoothness map ("smooth"), and occlusion.
BOXES = [
    ("box-b", "sci-fi container(1).zip", "Container_AlbedoTransparency.png",
     "Container_Normal_DirectX.png", ("smooth", "ContainerMetallicSmoothness.png"),
     "Containerl_AO.png"),
    ("box-d", "sci-fi box.zip", "AlbedoTransparency.png", "Normal_Directx.png",
     ("smooth", "MetallicSmoothness.png"), "AO.png"),
]
PACK = "sci-fi container pack.zip"
# Which of the pack's sixteen are drawn, and their triangles for the screens.
CASES = {1: 6000, 2: 6000, 6: 6000, 7: 6000, 8: 6000, 9: 6000, 10: 5000, 11: 5000,
         12: 6000, 13: 7000, 14: 5000, 15: 7000, 16: 22000}
# The ones the screens show; the rest are baked for the bay alone.
SCREEN = {1, 7, 11, 12, 13, 16}
# And in the bay, where many stand at once.
BAY_TRIANGLES = {16: 3000}
BAY_DEFAULT = 1200


# The bought fittings: doors, the screens' surround, a wall vent and a floor panel.
HEAVY_DOOR = "sci-fi door game 02.zip"
CLEAN_DOOR = "sci-fi door draft.zip"
BOARD = "sci-fi billboard.zip"
VENT = "vent door prop.zip"
FLOOR_PANEL = "sci-fi floor panel.zip"


def extract(archive, into, wanted):
    """The files of a plain zip that `wanted` accepts, unpacked into `into`."""
    with zipfile.ZipFile(NEW / archive) as outer:
        for entry in outer.infolist():
            if wanted(entry.filename):
                outer.extract(entry, into)
    return into


def unpack(archive, into):
    """The OBJ version inside `archive`, unpacked into `into`."""
    with zipfile.ZipFile(NEW / archive) as outer:
        names = [n for n in outer.namelist() if n.lower().endswith(".rar") and "_obj" in n.lower()]
        if len(names) != 1:
            raise SystemExit(f"{archive}: expected one OBJ archive")
        rar = into / "model.rar"
        rar.write_bytes(outer.read(names[0]))
    files = into / "files"
    files.mkdir()
    tar = Path(os.environ.get("SystemRoot", "C:/Windows")) / "System32" / "tar.exe"
    subprocess.run([str(tar), "-xf", str(rar), "-C", str(files)], check=True)
    rar.unlink()
    return files


def load(path):
    """Vertices, texture coordinates, and each object's faces as triangles."""
    points, coordinates, objects = [], [], {}
    current = material = None
    with open(path, "r", encoding="utf-8", errors="replace") as lines:
        for line in lines:
            kind = line[:2]
            if kind == "v ":
                points.append(line.split()[1:4])
            elif kind == "vt":
                coordinates.append(line.split()[1:3])
            elif kind in ("o ", "g "):
                current = line[2:].strip()
            elif kind == "us":
                material = line.split()[1]
            elif kind == "f ":
                corners = [word.split("/") for word in line.split()[1:]]
                faces = objects.setdefault(current, ([], [], []))
                for k in range(1, len(corners) - 1):
                    triangle = (corners[0], corners[k], corners[k + 1])
                    faces[0].append([int(c[0]) - 1 for c in triangle])
                    faces[1].append([int(c[1]) - 1 if len(c) > 1 and c[1] else -1
                                     for c in triangle])
                    faces[2].append(material)
    return (np.array(points, np.float64),
            np.array(coordinates or [[0, 0]], np.float64), objects)


def welded(corners, cell):
    """Corner positions (n,3,3) as shared vertices, those within one cube of side
    `cell` made one; also which triangles survive."""
    flat = corners.reshape(-1, 3)
    keys = np.floor(flat / cell).astype(np.int64)
    _, which = np.unique(keys, axis=0, return_inverse=True)
    which = which.reshape(-1)
    count = which.max() + 1
    points = np.zeros((count, 3))
    np.add.at(points, which, flat)
    points /= np.bincount(which, minlength=count)[:, None]
    faces = which.reshape(-1, 3)
    good = ((faces[:, 0] != faces[:, 1]) & (faces[:, 1] != faces[:, 2])
            & (faces[:, 0] != faces[:, 2]))
    kept = np.nonzero(good)[0]
    _, first = np.unique(np.sort(faces[kept], axis=1), axis=0, return_index=True)
    kept = kept[np.sort(first)]
    return points, faces[kept], kept


def plane(a, b, c, weight):
    """The quadric of the plane through three points, as ten numbers."""
    ux, uy, uz = b[0] - a[0], b[1] - a[1], b[2] - a[2]
    vx, vy, vz = c[0] - a[0], c[1] - a[1], c[2] - a[2]
    x, y, z = uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx
    length = math.sqrt(x * x + y * y + z * z)
    if length < 1e-15:
        return None
    x, y, z = x / length, y / length, z / length
    d = -(x * a[0] + y * a[1] + z * a[2])
    w = weight * length
    return (w * x * x, w * x * y, w * x * z, w * x * d, w * y * y,
            w * y * z, w * y * d, w * z * z, w * z * d, w * d * d), (x, y, z)


def cost(q, p):
    x, y, z = p
    return (q[0] * x * x + 2 * q[1] * x * y + 2 * q[2] * x * z + 2 * q[3] * x
            + q[4] * y * y + 2 * q[5] * y * z + 2 * q[6] * y
            + q[7] * z * z + 2 * q[8] * z + q[9])


def best(q, a, b):
    """Where the merged vertex of edge a-b costs least, and that cost."""
    choices = [a, b, tuple((a[k] + b[k]) / 2 for k in range(3))]
    m00, m01, m02, m11, m12, m22 = q[0], q[1], q[2], q[4], q[5], q[7]
    c00 = m11 * m22 - m12 * m12
    c01 = m02 * m12 - m01 * m22
    c02 = m01 * m12 - m02 * m11
    det = m00 * c00 + m01 * c01 + m02 * c02
    scale = (m00 + m11 + m22) ** 3
    if abs(det) > 1e-6 * scale and scale > 0:
        c11 = m00 * m22 - m02 * m02
        c12 = m01 * m02 - m00 * m12
        c22 = m00 * m11 - m01 * m01
        r = (-q[3], -q[6], -q[8])
        p = ((c00 * r[0] + c01 * r[1] + c02 * r[2]) / det,
             (c01 * r[0] + c11 * r[1] + c12 * r[2]) / det,
             (c02 * r[0] + c12 * r[1] + c22 * r[2]) / det)
        length = math.dist(a, b)
        if math.dist(p, choices[2]) <= length:
            choices.append(p)
    return min(((cost(q, p), p) for p in choices), key=lambda c: c[0])


def decimate(points, faces, tags, target):
    """Collapse edges, cheapest quadric error first, until `target` triangles are
    left. Open edges and edges between materials are held in place."""
    points = [tuple(p) for p in points.tolist()]
    faces = [list(f) for f in faces.tolist()]
    quadrics = [(0.0,) * 10 for _ in points]
    around = [set() for _ in points]
    edges = {}

    def add(v, q):
        quadrics[v] = tuple(x + y for x, y in zip(quadrics[v], q))

    for i, face in enumerate(faces):
        for k in range(3):
            around[face[k]].add(i)
            key = (min(face[k], face[(k + 1) % 3]), max(face[k], face[(k + 1) % 3]))
            edges.setdefault(key, []).append(i)
        made = plane(*(points[v] for v in face), 0.5)
        if made:
            for v in face:
                add(v, made[0])
    for (a, b), shared in edges.items():
        if len(shared) == 2 and tags[shared[0]] == tags[shared[1]]:
            continue
        made = plane(*(points[v] for v in faces[shared[0]]), 0.5)
        if not made:
            continue
        # A plane through the edge, square to the face.
        side = tuple(points[a][k] + made[1][k] * math.dist(points[a], points[b])
                     for k in range(3))
        held = plane(points[a], points[b], side, 2.0)
        if held:
            add(a, held[0])
            add(b, held[0])

    version = [0] * len(points)
    queue = []

    def offer(a, b):
        q = tuple(x + y for x, y in zip(quadrics[a], quadrics[b]))
        value, p = best(q, points[a], points[b])
        # Among equals, short edges first.
        value += 1e-9 * math.dist(points[a], points[b]) ** 2
        heapq.heappush(queue, (value, a, b, version[a], version[b], p))

    for a, b in edges:
        offer(a, b)
    alive = len(faces)

    def turned(i, moved, to):
        """Whether face i would flip over if vertex `moved` went to `to`."""
        old = [points[v] for v in faces[i]]
        new = [to if v == moved else points[v] for v in faces[i]]

        def normal(t):
            u = [t[1][k] - t[0][k] for k in range(3)]
            v = [t[2][k] - t[0][k] for k in range(3)]
            return (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0])

        a, b = normal(old), normal(new)
        dot = sum(x * y for x, y in zip(a, b))
        return dot < 0.1 * math.sqrt(sum(x * x for x in a) * sum(x * x for x in b))

    while alive > target and queue:
        _, a, b, va, vb, p = heapq.heappop(queue)
        if version[a] != va or version[b] != vb:
            continue
        shared = around[a] & around[b]
        if any(turned(i, a, p) for i in around[a] - shared) or any(
                turned(i, b, p) for i in around[b] - shared):
            continue
        points[a] = p
        quadrics[a] = tuple(x + y for x, y in zip(quadrics[a], quadrics[b]))
        for i in shared:
            for v in faces[i]:
                if v not in (a, b):
                    around[v].discard(i)
            faces[i] = None
            alive -= 1
        around[a] -= shared
        for i in around[b] - shared:
            faces[i] = [a if v == b else v for v in faces[i]]
            around[a].add(i)
        around[b] = set()
        version[a] += 1
        version[b] += 1
        near = {v for i in around[a] for v in faces[i]} - {a}
        for v in near:
            offer(a, v)

    kept = [i for i, face in enumerate(faces) if face is not None]
    corners = np.array([[points[v] for v in faces[i]] for i in kept])
    return corners, [tags[i] for i in kept]


def normals(corners, crease=40.0):
    """Each corner's normal: smooth across faces that meet at less than `crease`."""
    face = np.cross(corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0])
    unit = face / np.maximum(np.linalg.norm(face, axis=1), 1e-15)[:, None]
    flat = corners.reshape(-1, 3)
    _, which = np.unique(np.round(flat, 5), axis=0, return_inverse=True)
    which = which.reshape(-1)
    at = [[] for _ in range(which.max() + 1)]
    for i, v in enumerate(which):
        at[v].append(i // 3)
    limit = math.cos(math.radians(crease))
    out = np.empty_like(flat)
    for i, v in enumerate(which):
        near = at[v]
        own = unit[i // 3]
        if len(near) > 1:
            near = np.array(near)
            near = near[unit[near] @ own >= limit]
        total = face[near].sum(axis=0)
        length = np.linalg.norm(total)
        out[i] = total / length if length > 1e-15 else own
    return out.reshape(-1, 3, 3)


def standing(corners, low, high):
    """About the middle of the bounds, standing on y = 0."""
    middle = np.array([(low[0] + high[0]) / 2, low[1], (low[2] + high[2]) / 2])
    return corners - middle


def encode(name, first, corners, shading, uvs):
    data = bytearray([len(name)]) + name.encode()
    data += struct.pack("<III", first, 2, len(corners))
    packed = np.concatenate([corners, shading, uvs], axis=2).astype("<f4")
    return bytes(data) + packed.tobytes()


def picture(files, name):
    return Image.open(next(files.rglob(name)))


def box_textures(files, colour, relief, roughness, occlusion):
    base = picture(files, colour).convert("RGB").resize((SIDE, SIDE), Image.LANCZOS)
    shade = picture(files, occlusion).convert("L").resize((SIDE, SIDE), Image.LANCZOS)
    lit = np.asarray(base, np.float32) * (0.45 + 0.55 * np.asarray(shade, np.float32) / 255)[..., None]
    lean = picture(files, relief).convert("RGB").resize((SIDE, SIDE), Image.LANCZOS)
    kind, name = roughness
    source = picture(files, name)
    if kind == "smooth":
        rough = 255 - np.asarray(source.convert("RGBA").resize((SIDE, SIDE)), np.float32)[..., 3]
    else:
        rough = np.asarray(source.convert("L").resize((SIDE, SIDE)), np.float32)
    surface = np.asarray(lean, np.float32).copy()
    surface[..., 2] = np.clip(rough, 40, 255)
    return (Image.fromarray(lit.clip(0, 255).astype(np.uint8)),
            Image.fromarray(surface.astype(np.uint8)))


def materials(path):
    out, name = {}, None
    with open(path, encoding="utf-8", errors="replace") as lines:
        for line in lines:
            words = line.split()
            if words[:1] == ["newmtl"]:
                name = words[1]
            elif words[:1] == ["Kd"]:
                out[name] = tuple(float(w) for w in words[1:4])
    return out


def srgb(linear):
    return 12.92 * linear if linear <= 0.0031308 else 1.055 * linear ** (1 / 2.4) - 0.055


def swatch(name, colour):
    """A material's palette colour and whether it is metal. The pack's plastics are
    given its own deep blue-grey."""
    metal = name.startswith("Metal")
    tint = (0.97, 0.99, 1.03) if metal else (0.86, 0.96, 1.14)
    return tuple(min(255, round(255 * srgb(c) * t)) for c, t in zip(colour, tint)), metal


def parts(path):
    """Every triangle of an OBJ with its coordinates (read from the top), its object's
    name and its material."""
    points, coordinates, objects = load(path)
    corners, uvs, names, tags = [], [], [], []
    for name, (faces, indices, materials_used) in objects.items():
        corners.append(points[np.array(faces)])
        uvs.append(coordinates[np.array(indices)])
        names += [name] * len(faces)
        tags += materials_used
    uvs = np.concatenate(uvs)
    uvs = np.stack([uvs[..., 0], 1 - uvs[..., 1]], axis=2)
    return np.concatenate(corners), uvs, np.array(names), np.array(tags)


def turned_to_front(corners):
    """A model whose width runs along z, turned about the upright to run along x."""
    return np.stack([-corners[..., 2], corners[..., 1], corners[..., 0]], axis=-1)


def pair(colour, relief, rough, occlusion=None, side=SIDE):
    """A colour map and its relief and roughness map from a fitting's pictures."""
    def read(path, mode):
        return np.asarray(Image.open(path).convert(mode).resize((side, side), Image.LANCZOS),
                          np.float32)

    base = read(colour, "RGB")
    if occlusion:
        base = base * (0.45 + 0.55 * read(occlusion, "L") / 255)[..., None]
    surface = read(relief, "RGB").copy()
    surface[..., 2] = np.clip(read(rough, "L"), 40, 255)
    return (Image.fromarray(base.clip(0, 255).astype(np.uint8)),
            Image.fromarray(surface.astype(np.uint8)))


def add(models, name, first, corners, uvs, middle):
    """One baked model about `middle` (x and z), standing on its own y = middle[1]."""
    corners = corners - middle
    models.append(encode(name, first, corners, normals(corners), uvs))
    print(name, len(corners), "triangles", flush=True)


def middle_of(corners):
    flat = corners.reshape(-1, 3)
    low, high = flat.min(0), flat.max(0)
    return np.array([(low[0] + high[0]) / 2, low[1], (low[2] + high[2]) / 2])


def cut(corners, uvs, seam, side):
    """The part of every triangle above (`side` 1) or below (-1) the height
    `seam`. A leaf takes only its own part, so nothing of the other travels with
    it."""
    kept_corners, kept_uvs = [], []
    for triangle, coordinates in zip(corners, uvs):
        outline = []
        for i in range(3):
            j = (i + 1) % 3
            here, there = (triangle[i][1] - seam) * side, (triangle[j][1] - seam) * side
            if here >= 0:
                outline.append((triangle[i], coordinates[i]))
            if (here >= 0) != (there >= 0):
                t = here / (here - there)
                outline.append((triangle[i] + (triangle[j] - triangle[i]) * t,
                                coordinates[i] + (coordinates[j] - coordinates[i]) * t))
        for i in range(1, len(outline) - 1):
            face = (outline[0], outline[i], outline[i + 1])
            points = np.array([point for point, _ in face])
            if np.linalg.norm(np.cross(points[1] - points[0], points[2] - points[0])) > 1e-10:
                kept_corners.append(points)
                kept_uvs.append([uv for _, uv in face])
    return np.array(kept_corners), np.array(kept_uvs)


def heavy_door(temporary, textures, models):
    """The worn door's two leaves, cut at the seam across its middle."""
    files = extract(HEAVY_DOOR, temporary, lambda n: n.endswith(".obj") or "/Door_" in n)
    corners, uvs, _, tags = parts(next(files.rglob("*.obj")))
    leaf = tags == "Door"
    corners, uvs = turned_to_front(corners[leaf]), uvs[leaf]
    first = len(textures) + 1
    textures.extend(pair(*(next(files.rglob(f"Door_{n}.png")) for n in
                           ("BaseColor", "Norma_DirextX", "Roughness", "Ao")),
                         side=DOOR_SIDE))
    middle = middle_of(corners)
    seam = corners[..., 1].mean()
    for name, side in (("door-heavy-top", 1), ("door-heavy-bottom", -1)):
        add(models, name, first, *cut(corners, uvs, seam, side), middle)


def grain(random, size, cells):
    """Smooth noise from -1 to 1 over a square, `cells` (across, down) of it."""
    across, down = cells
    coarse = random.uniform(0, 255, (down, across)).astype(np.uint8)
    fine = Image.fromarray(coarse).resize((size, size), Image.BICUBIC)
    return np.asarray(fine, np.float32) / 127.5 - 1


def brushed(random, size, shade, rough):
    """Brushed metal in one shade: its colour, and its relief and roughness."""
    streaks = grain(random, size, (24, size // 2)) * 0.6 + grain(random, size, (96, size)) * 0.4
    speckle = grain(random, size, (size // 3, size // 3))
    broad = grain(random, size, (6, 6)) * 0.6 + grain(random, size, (19, 19)) * 0.4
    height = streaks * 0.5 + speckle * 0.25
    # Scratches: short bright lines at a slant.
    marks = Image.new("L", (size, size), 0)
    pen = ImageDraw.Draw(marks)
    for _ in range(size // 4):
        x, y = random.uniform(0, size, 2)
        turn, long = random.uniform(-0.6, 0.6), random.uniform(8, 70)
        pen.line((x, y, x + long * math.cos(turn), y + long * math.sin(turn)),
                 fill=int(random.uniform(60, 220)))
    scratch = np.asarray(marks, np.float32) / 255
    light = 1 + 0.07 * streaks + 0.05 * speckle + 0.09 * broad + 0.22 * scratch
    colour = np.asarray(shade, np.float32) * light[..., None]
    surface = np.empty((size, size, 3), np.float32)
    surface[..., 0] = 128 + np.gradient(height, axis=1) * 60
    surface[..., 1] = 128 + np.gradient(height, axis=0) * 60 - scratch * 18
    surface[..., 2] = rough - 18 * broad + 10 * speckle - 30 * scratch
    return colour.clip(0, 255), surface.clip(0, 255)


def clean_door(temporary, textures, models):
    """The new door: its two leaves in brushed metal, a quarter of one picture to
    each of its materials, and its lit parts apart."""
    files = unpack(CLEAN_DOOR, temporary)
    corners, _, names, tags = parts(next(files.rglob("*.obj")))
    shades = {"Metal_Black": ((46, 48, 54), 118), "Metal_Hrom": ((212, 218, 226), 70),
              "Metal_Dark": ((112, 118, 128), 118), "Metal_Gren": ((170, 178, 188), 118)}
    order = list(shades)
    half = DOOR_SIDE // 2
    colour = np.zeros((DOOR_SIDE, DOOR_SIDE, 3), np.float32)
    surface = np.zeros_like(colour)
    random = np.random.default_rng(7)
    for at, name in enumerate(order):
        down, across = divmod(at, 2)
        area = (slice(down * half, (down + 1) * half), slice(across * half, (across + 1) * half))
        colour[area], surface[area] = brushed(random, half, *shades[name])
    first = len(textures) + 1
    textures.extend(Image.fromarray(a.astype(np.uint8)) for a in (colour, surface))
    moving = np.char.startswith(names.astype(str), "Door")
    # Each face is laid flat the way it mostly faces, the door's width to a quarter.
    low = corners[moving].reshape(-1, 3).min(0)
    wide = np.ptp(corners[moving][..., 0])
    facing = np.abs(np.cross(corners[:, 1] - corners[:, 0],
                             corners[:, 2] - corners[:, 0])).argmax(axis=1)
    uvs = np.empty((len(corners), 3, 2))
    for i, tag in enumerate(tags):
        if tag not in order:
            uvs[i] = 0
            continue
        a, b = {0: (2, 1), 1: (0, 2), 2: (0, 1)}[int(facing[i])]
        flat = (corners[i][:, (a, b)] - low[[a, b]]) / wide
        down, across = divmod(order.index(tag), 2)
        place = np.clip(0.01 + np.stack([flat[:, 0], 1 - flat[:, 1]], axis=1) * 0.98, 0.005, 0.995)
        uvs[i] = (place + (across, down)) * 0.5
    middle = middle_of(corners[moving])
    lit = tags == "Emissiv"
    for name, which in (
            ("door-clean-top", np.char.startswith(names.astype(str), "Door_Top") & ~lit),
            ("door-clean-bottom", np.char.startswith(names.astype(str), "Door__Bottom") & ~lit),
            ("door-clean-lamps", moving & lit)):
        add(models, name, first, corners[which], uvs[which], middle)


def board(temporary, textures, models):
    """The screens' surround, without the stand-in pictures on its face."""
    files = unpack(BOARD, temporary)
    corners, uvs, _, tags = parts(next(files.rglob("*.obj")))
    frame = ~np.char.startswith(tags.astype(str), "Dekal")
    first = len(textures) + 1
    skin = lambda n: next(files.rglob(f"Bildbord_Scin1_{n}.png"))
    textures.extend(pair(skin("BaseColor"), skin("Normal_DirectX "), skin("Roughness"),
                         skin("AO")))
    # About the middle of the picture's opening, which the faces left out marked.
    faces = corners[~frame].reshape(-1, 3)
    low, high = faces.min(0), faces.max(0)
    middle = np.array([(low[0] + high[0]) / 2, (low[1] + high[1]) / 2, high[2]])
    add(models, "board", first, corners[frame], uvs[frame], middle)
    print("board opening", (high - low)[:2], flush=True)


def joined(corners):
    """Which triangles hang together: a group number for each."""
    flat = np.round(corners.reshape(-1, 3), 5)
    _, which = np.unique(flat, axis=0, return_inverse=True)
    which = which.reshape(-1, 3)
    parent = list(range(which.max() + 1))

    def find(a):
        while parent[a] != a:
            parent[a] = parent[parent[a]]
            a = parent[a]
        return a

    for face in which:
        for v in face[1:]:
            parent[find(v)] = find(face[0])
    return np.array([find(face[0]) for face in which])


def louvre(points):
    """One slat of the vent as the three faces that can be seen, from its points
    (depth, up, across): top, front lip and underside."""
    back = points[points[:, 0].argmin()]
    crest = points[points[:, 1].argmax()]
    front = points[points[:, 0].argmax()]
    foot = points[points[:, 1].argmin()]
    low, high = points[:, 2].min(), points[:, 2].max()
    middle = np.mean([back, crest, front, foot], axis=0)
    corners, shares = [], []
    for a, b in ((crest, front), (front, foot), (foot, back)):
        quad = [(a[0], a[1], low), (b[0], b[1], low), (b[0], b[1], high), (a[0], a[1], high)]
        share = [(0, 0), (0, 1), (1, 1), (1, 0)]
        for pick in ((0, 1, 2), (0, 2, 3)):
            face = np.array([quad[k] for k in pick])
            places = [share[k] for k in pick]
            normal = np.cross(face[1] - face[0], face[2] - face[0])
            out = face.mean(axis=0) - np.array([middle[0], middle[1], (low + high) / 2])
            if normal @ out < 0:
                face, places = face[[0, 2, 1]], [places[0], places[2], places[1]]
            corners.append(face)
            shares.append(places)
    return corners, shares


def vent(temporary, textures, models):
    """The wall vent, its materials' pictures side by side in one. Many stand in a
    room, so only what is seen from the front is kept: the frame, and each louvre as
    three faces. The screws are too small to see."""
    files = extract(VENT, temporary, lambda n: n.endswith((".obj", ".png")))
    corners, uvs, _, tags = parts(next(files.rglob("*.obj")))
    colour = Image.new("RGB", (SIDE, SIDE))
    surface = Image.new("RGB", (SIDE, SIDE), (128, 128, 128))
    first = len(textures) + 1
    for at, name in enumerate(("Dentes", "Moldura")):
        where = (at * SIDE // 2, 0)
        tile = lambda n: next(files.rglob(f"Vent Door2_{name}_{n}.png"))
        base, data = pair(tile("BaseColor"), tile("Normal"), tile("Roughness"))
        half = (SIDE // 2, SIDE // 2)
        colour.paste(base.resize(half, Image.LANCZOS), where)
        surface.paste(data.resize(half, Image.LANCZOS), where)
    textures.extend([colour, surface])

    # The frame, without the side against the wall (the source's -x).
    frame = tags == "Moldura"
    faces = np.cross(corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0])
    towards = faces[:, 0] / np.maximum(np.linalg.norm(faces, axis=1), 1e-15)
    seen = frame & (towards > -0.5)
    kept = [corners[seen]]
    placed = [np.mod(uvs[seen], 1.0) * 0.5 + np.array([0.5, 0.0])]

    slats = corners[tags == "Dentes"]
    group = joined(slats)
    for g in np.unique(group):
        points = slats[group == g].reshape(-1, 3)
        if points[:, 0].mean() < 0:
            continue
        faces, shares = louvre(points)
        kept.append(np.array(faces))
        placed.append(np.array(shares) * np.array([0.4, 0.3]) + np.array([0.05, 0.1]))

    middle = middle_of(turned_to_front(corners))
    add(models, "vent", first, turned_to_front(np.concatenate(kept)),
        np.concatenate(placed), middle)


def floor_panel(temporary, textures, models):
    """The floor panel seen from above, as a tile: its colours shaded by their depth,
    and its relief from the way its faces lean."""
    files = extract(FLOOR_PANEL, temporary, lambda n: True)
    corners, uvs, _, _ = parts(next(files.rglob("*.obj")))
    albedo = np.asarray(Image.open(next(files.rglob("*_Albedo.jpg"))).convert("RGB"), np.float32)
    rows, columns = albedo.shape[:2]
    size = SIDE * 2
    flat = corners.reshape(-1, 3)
    low, high = flat.min(0), flat.max(0)
    colour = np.zeros((size, size, 3), np.float32)
    lean = np.zeros((size, size, 2), np.float32)
    depth = np.full((size, size), low[1] - 1.0)
    for triangle, uv in zip(corners, uvs):
        x = (triangle[:, 0] - low[0]) / (high[0] - low[0]) * size
        y = (triangle[:, 2] - low[2]) / (high[2] - low[2]) * size
        area = (y[1] - y[2]) * (x[0] - x[2]) + (x[2] - x[1]) * (y[0] - y[2])
        normal = np.cross(triangle[1] - triangle[0], triangle[2] - triangle[0])
        length = np.linalg.norm(normal)
        if abs(area) < 1e-9 or length == 0:
            continue
        normal /= length
        if normal[1] < 0:
            normal = -normal
        x0, x1 = max(int(x.min()), 0), min(int(x.max()) + 1, size)
        y0, y1 = max(int(y.min()), 0), min(int(y.max()) + 1, size)
        gx, gy = np.meshgrid(np.arange(x0, x1) + 0.5, np.arange(y0, y1) + 0.5)
        a = ((y[1] - y[2]) * (gx - x[2]) + (x[2] - x[1]) * (gy - y[2])) / area
        b = ((y[2] - y[0]) * (gx - x[2]) + (x[0] - x[2]) * (gy - y[2])) / area
        c = 1 - a - b
        height = a * triangle[0, 1] + b * triangle[1, 1] + c * triangle[2, 1]
        seen = depth[y0:y1, x0:x1]
        mask = (a >= -1e-6) & (b >= -1e-6) & (c >= -1e-6) & (height > seen)
        if not mask.any():
            continue
        seen[mask] = height[mask]
        u = np.mod(a * uv[0, 0] + b * uv[1, 0] + c * uv[2, 0], 1.0)[mask]
        v = np.mod(a * uv[0, 1] + b * uv[1, 1] + c * uv[2, 1], 1.0)[mask]
        colour[y0:y1, x0:x1][mask] = albedo[(v * (rows - 1)).astype(int),
                                            (u * (columns - 1)).astype(int)]
        lean[y0:y1, x0:x1][mask] = (normal[0], normal[2])
    # What lies deep in the panel is darker.
    up = np.clip((depth - low[1]) / (high[1] - low[1]), 0, 1)
    colour *= (0.35 + 0.65 * up ** 3)[..., None]
    surface = np.empty((size, size, 3), np.float32)
    surface[..., :2] = np.clip(lean * 127 + 128, 0, 255)
    surface[..., 2] = 105
    first = len(textures) + 1
    textures.extend(Image.fromarray(a.clip(0, 255).astype(np.uint8)).resize((SIDE, SIDE), Image.LANCZOS)
                    for a in (colour, surface))
    # One square a unit across carries the tile.
    square = np.array([[[0, 0, 0], [1, 0, 0], [1, 0, 1]], [[0, 0, 0], [1, 0, 1], [0, 0, 1]]], float)
    models.append(encode("floor-panel", first, square, normals(square), square[..., [0, 2]]))
    print("floor-panel", flush=True)


def main():
    textures, models = [], []
    with tempfile.TemporaryDirectory() as temporary:
        temporary = Path(temporary)
        for name, archive, *maps in BOXES:
            folder = temporary / name
            folder.mkdir()
            files = unpack(archive, folder)
            points, coordinates, objects = load(next(files.rglob("*.obj")))
            faces = np.concatenate([np.array(o[0]) for o in objects.values()])
            uv_index = np.concatenate([np.array(o[1]) for o in objects.values()])
            corners = points[faces]
            uvs = coordinates[uv_index]
            # Pictures are read from the top.
            uvs = np.stack([uvs[..., 0], 1 - uvs[..., 1]], axis=2)
            flat = corners.reshape(-1, 3)
            corners = standing(corners, flat.min(0), flat.max(0))
            first = len(textures) + 1
            textures += box_textures(files, *maps)
            models.append(encode(name, first, corners, normals(corners), uvs))
            print(name, len(corners), "triangles", flush=True)

        folder = temporary / "pack"
        folder.mkdir()
        files = unpack(PACK, folder)
        colours = materials(next(files.rglob("*.mtl")))
        points, _, objects = load(next(files.rglob("*.obj")))
        swatches = {True: [], False: []}
        first = len(textures) + 1
        for object_name, (faces, _, tags) in sorted(objects.items()):
            number = int(re.search(r"Container(\d+)", object_name).group(1))
            if number not in CASES:
                continue
            source = points[np.array(faces)]
            flat = source.reshape(-1, 3)
            low, high = flat.min(0), flat.max(0)
            size = (high - low).max()
            kinds = [swatch(t, colours[t]) for t in tags]
            for colour, metal in set(kinds):
                if colour not in swatches[metal]:
                    swatches[metal].append(colour)
            fine, indices, kept = welded(source, size / 330)
            labels = [kinds[i] for i in kept]
            high_corners, high_tags = decimate(fine, indices, labels, CASES[number])
            coarse, indices, kept = welded(high_corners, size / 120)
            low_corners, low_tags = decimate(
                coarse, indices, [high_tags[i] for i in kept],
                BAY_TRIANGLES.get(number, BAY_DEFAULT))
            for suffix, corners, labels in (("", high_corners, high_tags),
                                            ("-bay", low_corners, low_tags)):
                if not suffix and number not in SCREEN:
                    continue
                corners = standing(corners, low, high)
                uvs = np.empty((len(corners), 3, 2))
                for i, (colour, metal) in enumerate(labels):
                    at = swatches[metal].index(colour)
                    uvs[i] = ((at % 8 + 0.5) / 8, (at // 8 + (0 if metal else 4) + 0.5) / 8)
                models.append(encode(f"case-{number:02}{suffix}", first, corners,
                                     normals(corners), uvs))
                print(f"case-{number:02}{suffix}", len(corners), "triangles", flush=True)

        palette = np.zeros((64, 64, 3), np.uint8)
        surface = np.zeros((64, 64, 3), np.uint8)
        surface[:] = (128, 128, 128)
        for metal, found in swatches.items():
            if len(found) > 32:
                raise SystemExit("too many colours for the palette")
            rows = 0 if metal else 4
            surface[rows * 8:(rows + 4) * 8, :, 2] = 72 if metal else 125
            for at, colour in enumerate(found):
                y, x = (at // 8 + rows) * 8, at % 8 * 8
                palette[y:y + 8, x:x + 8] = colour
        textures += [Image.fromarray(palette), Image.fromarray(surface)]

        for build in (heavy_door, clean_door, board, vent, floor_panel):
            folder = temporary / build.__name__
            folder.mkdir()
            build(folder, textures, models)

    OUT.mkdir(parents=True, exist_ok=True)
    # An earlier bake may have had more.
    for stale in OUT.glob("cargo-[0-9][0-9].png"):
        stale.unlink()
    for index, image in enumerate(textures):
        out = io.BytesIO()
        image.save(out, "PNG", optimize=True)
        (OUT / f"cargo-{index:02}.png").write_bytes(out.getvalue())
    data = b"FFEPROP1" + struct.pack("<I", len(models)) + b"".join(models)
    (OUT / "cargo.bin").write_bytes(data)
    print(f"{len(models)} models, {len(textures)} textures, {len(data)} bytes")


if __name__ == "__main__":
    sys.exit(main())
