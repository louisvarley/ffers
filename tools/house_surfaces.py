"""Surface the housing collection's buildings for tools/bake-props.py.

The collection's own maps are almost plain and its glass is one flat blue, so
each flat face is given its own patch of a picture, painted at its real size:
wall panels with seams, grain from the project's CC0 surfaces, grime at the
foot, and windows with frames, glazing bars and a sky reflection.

Needs numpy and Pillow.
"""

import math
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
# Texels kept clear round each patch, so its neighbours do not bleed into it.
PAD = 2
# Trim thinner than this, metres, shares one swatch for each material.
THIN = 0.2
SWATCH = (40, 6)

_grain = {}


def grain(name, across, s, t):
    """The surface `name` repeated every `across` metres, as a brightness about 1."""
    if name not in _grain:
        folder = "Materials" if name == "pad-concrete" else "Interiors"
        picture = Image.open(ROOT / "assets" / folder / f"{name}-colour.png")
        values = np.asarray(picture.convert("L"), np.float32)
        _grain[name] = values / values.mean()
    values = _grain[name]
    side = values.shape[0]
    return values[(np.floor(t / across * side).astype(int)) % side,
                  (np.floor(s / across * side).astype(int)) % side]


def hashed(a, b, salt=0):
    n = (a.astype(np.int64) * 73856093) ^ (b.astype(np.int64) * 19349663) ^ (salt * 83492791)
    n = (n ^ (n >> 13)) * 1274126177
    return ((n ^ (n >> 16)) & 0xFFFF).astype(np.float32) / 65535.0


def noise(s, t, salt=0):
    i, j = np.floor(s), np.floor(t)
    u, v = s - i, t - j
    u, v = u * u * (3 - 2 * u), v * v * (3 - 2 * v)
    a, b = hashed(i, j, salt), hashed(i + 1, j, salt)
    c, d = hashed(i, j + 1, salt), hashed(i + 1, j + 1, salt)
    return (a + (b - a) * u) * (1 - v) + (c + (d - c) * u) * v


# Painted wall materials: colour, grain, panel width and height in metres.
WALLS = {
    "M_SciFi_WhiteCeramic": ((198, 197, 192), "paint", 2.4, 1.5),
    "M_SciFi_MetallicSilver": ((152, 155, 158), "steel", 1.6, 3.0),
    "M_SciFi_Gunmetal": ((66, 68, 72), "cast", 1.2, 3.0),
    "M_SciFi_DarkGraphite": ((50, 51, 54), "cast", 1.8, 1.5),
    "M_SciFi_ObsidianArmor": ((34, 35, 38), "cast", 0.9, 0.9),
    "M_SciFi_MarsRed": ((150, 62, 42), "paint", 1.6, 1.5),
    "M_SciFi_DistrictPurple": ((82, 56, 108), "paint", 1.6, 1.5),
    "M_SciFi_LuxuryGold": ((176, 138, 72), "steel", 0.8, 1.5),
}


def paint(material, source, lit, s, t, edge, flat):
    """The colour (H, W, 3) and alpha of a patch. `s` and `t` are metres along
    the face and up it, `edge` the metres to the patch's top, bottom and sides,
    and `flat` says the face lies level."""
    h, w = s.shape
    alpha = np.full((h, w), 255.0, np.float32)
    top, bottom, side = edge
    name = material.removesuffix(" pane")
    if "Glass" in name:
        # Dark glazing that mirrors the sky towards the head of each storey.
        rise = np.clip((t % 3.0) / 3.0, 0.0, 1.0)[..., None]
        low = np.array((30, 40, 50), np.float32)
        high = np.array((112, 140, 164), np.float32)
        colour = low + (high - low) * rise ** 1.6
        streak = (((s + t * 0.55) % 3.7) < 0.5) | (((s + t * 0.55 + 0.9) % 3.7) < 0.12)
        colour += (streak * 20.0)[..., None]
        colour *= (0.9 + 0.2 * noise(s * 0.7, t * 0.7, 3))[..., None]
        bar = (np.abs((s + 0.6) % 1.2 - 0.6) < 0.035) | (np.abs((t - 0.25) % 3.0) < 0.05)
        frame = bar | (side < 0.09) | (top < 0.09) | (bottom < 0.12)
        colour[frame] = (58, 62, 68)
        colour[((side < 0.025) | (top < 0.025)) & frame] = (120, 126, 134)
        if material.endswith(" pane"):
            alpha[~frame] = lit[1]
        return colour, alpha
    if name in WALLS:
        base, surface, wide, tall = WALLS[name]
        colour = np.empty((h, w, 3), np.float32)
        colour[:] = base
        colour *= (1.0 + (grain(surface, 3.0, s, t) - 1.0) * 0.9)[..., None]
        column, row = np.floor(s / wide), np.floor(t / tall)
        colour *= (0.93 + 0.12 * hashed(column, row, 7))[..., None]
        seam_s, seam_t = s - column * wide, t - row * tall
        colour[(seam_s < 0.04) | (seam_t < 0.04)] *= 0.62
        colour[((seam_s >= 0.04) & (seam_s < 0.08)) | ((seam_t >= 0.04) & (seam_t < 0.08))] *= 1.10
        # Fixings in the panel corners.
        rivet = (np.abs(seam_s - 0.14) < 0.035) & (np.abs(seam_t - 0.14) < 0.035)
        rivet |= (np.abs(seam_s - (wide - 0.14)) < 0.035) & (np.abs(seam_t - 0.14) < 0.035)
        colour[rivet] *= 0.7
        if not flat:
            # Rain streaks under the head of a wall, and splash at its foot.
            streak = noise(s * 5.0, t * 0.35, 11) * noise(s * 1.7, t * 0.1, 12)
            colour *= (1.0 - 0.30 * np.clip(streak * 2.4 - 0.7, 0, 1) * np.exp(-top / 1.4))[..., None]
            foot = np.clip(1.0 - t / 0.9, 0, 1) * (0.5 + 0.7 * noise(s * 3.0, t * 5.0, 13))
            colour *= (1.0 - 0.28 * foot)[..., None]
        else:
            colour *= (0.86 + 0.22 * noise(s * 0.6, t * 0.6, 17))[..., None]
        # A capping along the head and a shadow along the sill.
        colour[top < 0.07] *= 1.18
        colour[bottom < 0.07] *= 0.72
        return colour, alpha
    colour = np.empty((h, w, 3), np.float32)
    colour[:] = source
    if "Emissive" in name:
        alpha[:] = lit[0]
        # The collection stores these dark; the lamp is its hue at full strength.
        brightest = max(max(source), 1)
        colour[:] = [c * 235 / brightest for c in source]
        return colour, alpha
    if "SolarPV" in name:
        colour[:] = (24, 36, 66)
        colour *= (0.8 + 0.4 * noise(s * 0.9, t * 0.9, 19))[..., None]
        colour[(s % 0.5 < 0.04) | (t % 0.5 < 0.04)] = (128, 136, 150)
        return colour, alpha
    if "TerraceDeck" in name:
        colour[:] = (96, 82, 68)
        colour *= (0.85 + 0.3 * hashed(np.floor(s / 0.22), np.floor(t / 1.8), 23))[..., None]
        colour[s % 0.22 < 0.025] *= 0.5
        return colour, alpha
    if "Concrete" in name or "Floor" in name:
        colour[:] = (122, 122, 118) if "Concrete" in name else (96, 98, 102)
        colour *= (1.0 + (grain("pad-concrete", 4.0, s, t) - 1.0) * 1.2)[..., None]
        colour[(s % 2.0 < 0.04) | (t % 2.0 < 0.04)] *= 0.72
        return colour, alpha
    colour *= (0.75 + 0.5 * noise(s * 3.0, t * 3.0, 29))[..., None]
    return colour, alpha


def groups(triangles):
    """The triangles that lie flat together and touch, as lists of indices."""
    leader = list(range(len(triangles)))

    def find(k):
        while leader[k] != k:
            leader[k] = leader[leader[k]]
            k = leader[k]
        return k

    corner = {}
    normals = []
    for k, (points, _, tag) in enumerate(triangles):
        a, b, c = (np.array(p) for p in points)
        n = np.cross(b - a, c - a)
        size = np.linalg.norm(n)
        n = n / size if size > 1e-9 else np.array((0.0, 1.0, 0.0))
        normals.append(n)
        key = (tag, tuple(np.round(n * 20).astype(int)), int(round(float(n @ a) / 0.08)))
        for p in points:
            at = key + tuple(round(v, 2) for v in p)
            if at in corner:
                leader[find(k)] = find(corner[at])
            else:
                corner[at] = k
    found = {}
    for k in range(len(triangles)):
        found.setdefault(find(k), []).append(k)
    return list(found.values()), normals


def shelve(sizes, side):
    """Where each (width, height) goes in a square `side` texels across, or None."""
    order = sorted(range(len(sizes)), key=lambda k: -sizes[k][1])
    places = [None] * len(sizes)
    x = y = shelf = 0
    for k in order:
        w, h = sizes[k]
        if x + w > side:
            x, y, shelf = 0, y + shelf, 0
        if w > side or y + h > side:
            return None
        places[k] = (x, y)
        x += w
        shelf = max(shelf, h)
    return places


def surface(triangles, colours, side, lit):
    """The building's triangles on a painted atlas `side` texels square.
    `triangles` are in metres, y up, standing on y = 0, tagged by material;
    `colours` gives each material's own colour; `lit` is the alphas that mark a
    lamp and a window pane."""
    found, normals = groups(triangles)
    patches, trim = [], []
    for group in found:
        n = normals[group[0]]
        flat = abs(n[1]) > 0.7
        if flat:
            along = np.array((1.0, 0.0, 0.0))
            along -= n * (along @ n)
            along /= np.linalg.norm(along)
            up = np.cross(n, along)
        else:
            along = np.cross((0.0, 1.0, 0.0), n)
            along /= np.linalg.norm(along)
            up = np.cross(n, along)
            if up[1] < 0:
                up = -up
        points = np.array([p for k in group for p in triangles[k][0]])
        s, t = points @ along, points @ up
        if min(s.max() - s.min(), t.max() - t.min()) < THIN:
            trim.append((group, along, up, s.min(), t.min(), s.max() - s.min(),
                         t.max() - t.min()))
            continue
        patches.append((group, along, up, s.min(), t.min(), s.max() - s.min(),
                        t.max() - t.min(), flat, float(n @ points[0])))

    swatched = sorted({triangles[group[0]][2] for group, *_ in trim})

    def sizes(density):
        return ([(max(2, math.ceil(p[5] * density)) + 2 * PAD,
                  max(2, math.ceil(p[6] * density)) + 2 * PAD) for p in patches]
                + [(SWATCH[0] + 2 * PAD, SWATCH[1] + 2 * PAD)] * len(swatched))

    low, high = 1.0, 200.0
    for _ in range(18):
        middle = (low + high) / 2
        if shelve(sizes(middle), side) is None:
            high = middle
        else:
            low = middle
    density = low
    places = shelve(sizes(density), side)
    if places is None:
        raise SystemExit("a building's faces do not fit its atlas")
    sheet = np.zeros((side, side, 4), np.float32)
    sheet[..., 3] = 255
    out = [None] * len(triangles)
    for (group, along, up, s0, t0, width, height, flat, depth), (x, y), (w, h) in zip(
            patches, places, sizes(density)):
        material = triangles[group[0]][2]
        # Texel rows run down the face.
        s = s0 + (np.arange(w) - PAD + 0.5) / density
        t = t0 + height - (np.arange(h) - PAD + 0.5) / density
        s, t = np.meshgrid(s, t)
        edge = (np.clip(t0 + height - t, 0, None), np.clip(t - t0, 0, None),
                np.clip(np.minimum(s - s0, s0 + width - s), 0, None))
        colour, alpha = paint(material, colours[material.removesuffix(" pane")], lit,
                              s, t, edge, flat)
        sheet[y:y + h, x:x + w, :3] = np.clip(colour, 0, 255)
        sheet[y:y + h, x:x + w, 3] = alpha
        for k in group:
            uvs = []
            for p in triangles[k][0]:
                p = np.array(p)
                uvs.append((float((x + PAD + (p @ along - s0) * density) / side),
                            float((y + PAD + (t0 + height - p @ up) * density) / side)))
            out[k] = [triangles[k][0], uvs, material]
    # The swatches: each material as it is part way up a wall, away from edges.
    swatches = dict(zip(swatched, places[len(patches):]))
    for material, (x, y) in swatches.items():
        w, h = SWATCH[0] + 2 * PAD, SWATCH[1] + 2 * PAD
        s, t = np.meshgrid(0.3 + np.arange(w) / 40.0, 1.6 - np.arange(h) / 80.0)
        far = np.full(s.shape, 9.0)
        colour, alpha = paint(material, colours[material.removesuffix(" pane")], lit,
                              s, t, (far, far, far), False)
        sheet[y:y + h, x:x + w, :3] = np.clip(colour, 0, 255)
        sheet[y:y + h, x:x + w, 3] = alpha
    for group, along, up, s0, t0, width, height in trim:
        material = triangles[group[0]][2]
        x, y = swatches[material]
        for k in group:
            uvs = []
            for p in triangles[k][0]:
                p = np.array(p)
                across = (p @ along - s0) / max(width, 1e-6)
                high = (p @ up - t0) / max(height, 1e-6)
                uvs.append((float((x + PAD + 0.5 + across * (SWATCH[0] - 1)) / side),
                            float((y + PAD + 0.5 + (1 - high) * (SWATCH[1] - 1)) / side)))
            out[k] = [triangles[k][0], uvs, material]
    return out, Image.fromarray(sheet.astype(np.uint8), "RGBA"), density
