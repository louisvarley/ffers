"""Bake the bought vehicle, container, lamp, drone, storage tank and colony
models into the compact form Modern graphics draw (and the factory, the slum
tower and ten houses and four cabins of the housing collection): `assets/Cities/props.bin`
and one texture for each textured variant, `assets/Cities/prop-NN.png`. `ffe-tools pack-assets` then
packs them into asset.bin.

Needs Python with Pillow. Run from anywhere:

    python -I tools/bake-props.py

The sources are read from assets/new and are not changed. Archives are read in
memory; nothing in them is run.

props.bin, little-endian: "FFEPROP1", u32 props, then for each: u8 name length,
name, u32 first texture (0: the game's own palette, n: prop-(n-1).png), u32
texture variants, u32 triangles, and for each corner of each triangle: position
(3 f32, metres; x right, y up, z forward), normal (3 f32), uv (2 f32).
"""

import gzip
import io
import math
import struct
import sys
import zipfile
import zlib
from pathlib import Path

from PIL import Image, ImageChops

# The tool is run with -I, which leaves its own folder off the path.
sys.path.insert(0, str(Path(__file__).resolve().parent))

ROOT = Path(__file__).resolve().parent.parent
NEW = ROOT.parent / "ffers-art-source" / "new"
OUT = ROOT / "assets" / "Cities"
SIDE = 512
CLOSE_SIDE = 1024
# The alpha of a colour that gives light (modern_props::LIT).
LIT = 160
# The alpha of window glass: the renderer lights it room by room.
PANE = 196
# Glass standing lower than this, metres, is a railing rather than a window.
RAILING = 1.15
# The order of modern_props::Paint.
PAINTS = [
    "Steel", "DarkSteel", "White", "Rust", "Blue", "Green", "Ochre", "Trunk", "Leaf",
    "DarkLeaf", "Pine", "Glass", "Black", "Red", "Warm", "Cool", "Stop", "Beacon", "Beam",
]


def palette(paint):
    index = PAINTS.index(paint)
    return ((index % 8) / 8 + 0.0625, (index // 8) / 8 + 0.0625)


# ---- vectors ----

def sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def unit(a):
    length = math.sqrt(dot(a, a)) or 1.0
    return (a[0] / length, a[1] / length, a[2] / length)


# A triangle is [corners, uvs, tag]; corners in the source's own coordinates.

def plane_of(corners):
    """A triangle's unit normal and area, or None when it is a sliver."""
    n = cross(sub(corners[1], corners[0]), sub(corners[2], corners[0]))
    length = math.sqrt(dot(n, n))
    if length < 1e-12:
        return None
    return (n[0] / length, n[1] / length, n[2] / length), length / 2


def solve3(a, b):
    """The solution of the 3 x 3 system a x = b, or None when it has none."""
    def det(m):
        return (m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
                - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
                + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]))
    d = det(a)
    if abs(d) < 1e-18:
        return None
    out = []
    for k in range(3):
        m = [[b[r] if c == k else a[r][c] for c in range(3)] for r in range(3)]
        out.append(det(m) / d)
    return tuple(out)


def decimate(triangles, cell, fit=False):
    """Merge the corners that fall in one cube of side `cell`. With `fit`, a
    merged corner goes where it best keeps the planes of the faces it joins
    (their quadric), so flat walls stay flat and corners stay square, instead
    of the average of the corners, which crumples a building into a lump. A
    face that would turn over is dropped."""
    def key(p):
        return tuple(math.floor(c / cell) for c in p)

    sums = {}
    quadrics = {}
    for corners, _, _ in triangles:
        plane = plane_of(corners) if fit else None
        for p in corners:
            total = sums.setdefault(key(p), [0.0, 0.0, 0.0, 0])
            for k in range(3):
                total[k] += p[k]
            total[3] += 1
            if plane:
                n, area = plane
                q = quadrics.setdefault(key(p), [[[0.0] * 3 for _ in range(3)], [0.0] * 3])
                reach = dot(n, corners[0])
                for r in range(3):
                    for c in range(3):
                        q[0][r][c] += area * n[r] * n[c]
                    q[1][r] += area * n[r] * reach
    placed = {}
    for k, total in sums.items():
        mean = tuple(total[a] / total[3] for a in range(3))
        placed[k] = mean
        if fit and k in quadrics:
            a, b = quadrics[k]
            pull = 0.05 * (a[0][0] + a[1][1] + a[2][2]) / 3 + 1e-12
            x = solve3([[a[r][c] + (pull if r == c else 0.0) for c in range(3)] for r in range(3)],
                       [b[r] + pull * mean[r] for r in range(3)])
            if x and all(abs(x[a2] - mean[a2]) <= cell * 0.75 for a2 in range(3)):
                placed[k] = x
    seen, out = set(), []
    for corners, uvs, tag in triangles:
        keys = [key(p) for p in corners]
        if len(set(keys)) < 3 or frozenset(keys) in seen:
            continue
        moved = [placed[k] for k in keys]
        if fit:
            was, now = plane_of(corners), plane_of(moved)
            if not now or (was and dot(was[0], now[0]) < 0.0):
                continue
        seen.add(frozenset(keys))
        out.append([moved, uvs, tag])
    return out


def local(triangles, up, forward, scale=None, length=None, width=None, base=False):
    """Into the game's axes (x right, y up, z forward), in metres, about the
    middle of the bounds (or standing on y = 0 when `base`)."""
    up, forward = unit(up), unit(forward)
    right = cross(forward, up)
    rows = (right, up, forward)
    mirrored = dot(cross(right, up), forward) < 0
    turned = [
        [[tuple(dot(row, p) for row in rows) for p in corners], uvs, tag]
        for corners, uvs, tag in triangles
    ]
    points = [p for corners, _, _ in turned for p in corners]
    low = [min(p[k] for p in points) for k in range(3)]
    high = [max(p[k] for p in points) for k in range(3)]
    if length:
        scale = length / (high[2] - low[2])
    if width:
        scale = width / (high[0] - low[0])
    middle = [(low[k] + high[k]) / 2 for k in range(3)]
    if base:
        middle[1] = low[1]
    out = []
    for corners, uvs, tag in turned:
        corners = [tuple((p[k] - middle[k]) * scale for k in range(3)) for p in corners]
        uvs = list(uvs)
        # A mirroring turns the winding over; put it back.
        if mirrored:
            corners[1], corners[2] = corners[2], corners[1]
            uvs[1], uvs[2] = uvs[2], uvs[1]
        out.append([corners, uvs, tag])
    return out


def box(low, high, uvs):
    """The faces of a box, facing out."""
    def at(x, y, z):
        return ((high if x else low)[0], (high if y else low)[1], (high if z else low)[2])
    out = []
    for quad in (
        ((0, 1, 1), (1, 1, 1), (1, 1, 0), (0, 1, 0)),
        ((0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1)),
        ((0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)),
        ((1, 0, 1), (1, 0, 0), (1, 1, 0), (1, 1, 1)),
        ((1, 0, 0), (0, 0, 0), (0, 1, 0), (1, 1, 0)),
        ((0, 0, 0), (0, 0, 1), (0, 1, 1), (0, 1, 0)),
    ):
        a, b, c, d = (at(*corner) for corner in quad)
        out += [[[a, b, c], uvs, ""], [[a, c, d], uvs, ""]]
    return out


def encode(name, first, variants, triangles):
    data = bytearray()
    data.append(len(name))
    data += name.encode()
    data += struct.pack("<III", first, variants, len(triangles))
    for corners, uvs, _ in triangles:
        normal = unit(cross(sub(corners[1], corners[0]), sub(corners[2], corners[0])))
        for p, uv in zip(corners, uvs):
            data += struct.pack("<8f", *p, *normal, *uv)
    return bytes(data)


# ---- OBJ ----

def obj(text):
    """Triangles of an OBJ, tagged (object, material). V runs down, as the
    textures are stored."""
    verts, coords, out = [], [], []
    name = material = ""
    for line in text.splitlines():
        parts = line.split()
        if not parts:
            continue
        if parts[0] == "v":
            verts.append(tuple(float(x) for x in parts[1:4]))
        elif parts[0] == "vt":
            coords.append((float(parts[1]), 1.0 - float(parts[2])))
        elif parts[0] in ("o", "g"):
            name = " ".join(parts[1:])
        elif parts[0] == "usemtl":
            material = parts[1]
        elif parts[0] == "f":
            face = [part.split("/") for part in parts[1:]]
            for k in range(1, len(face) - 1):
                three = (face[0], face[k], face[k + 1])
                corners = [verts[int(c[0]) - 1] for c in three]
                uvs = [coords[int(c[1]) - 1] if len(c) > 1 and c[1] else (0, 0) for c in three]
                out.append([corners, uvs, (name, material)])
    return out


# ---- binary FBX ----

def fbx(data):
    assert data[:18] == b"Kaydara FBX Binary"
    wide = struct.unpack_from("<I", data, 23)[0] >= 7500

    def node(p):
        if wide:
            end, n, _ = struct.unpack_from("<QQQ", data, p)
            p += 24
        else:
            end, n, _ = struct.unpack_from("<III", data, p)
            p += 12
        length = data[p]
        p += 1
        name = data[p:p + length].decode()
        p += length
        if end == 0:
            return None, p
        props = []
        for _ in range(n):
            t = chr(data[p])
            p += 1
            if t in "YCIFDL":
                form = {"Y": "<h", "C": "<?", "I": "<i", "F": "<f", "D": "<d", "L": "<q"}[t]
                props.append(struct.unpack_from(form, data, p)[0])
                p += struct.calcsize(form)
            elif t in "fdlib":
                count, packed, size = struct.unpack_from("<III", data, p)
                p += 12
                raw = data[p:p + size]
                p += size
                if packed:
                    raw = zlib.decompress(raw)
                form = {"f": "f", "d": "d", "l": "q", "i": "i", "b": "b"}[t]
                props.append(struct.unpack("<%d%s" % (count, form), raw))
            else:
                size = struct.unpack_from("<I", data, p)[0]
                p += 4
                raw = data[p:p + size]
                p += size
                props.append(raw.decode(errors="replace") if t == "S" else raw)
        kids = []
        while p < end:
            kid, p = node(p)
            if kid is None:
                break
            kids.append(kid)
        return (name, props, kids), end

    p, top = 27, []
    while p < len(data):
        found, p = node(p)
        if found is None:
            break
        top.append(found)
    return top


def child(parent, name):
    return next((k for k in parent[2] if k[0] == name), None)


def fbx_geometry(top, wanted):
    """Triangles of the named geometry, tagged with the face's material slot."""
    objects = next(n for n in top if n[0] == "Objects")[2]
    mesh = next(o for o in objects
                if o[0] == "Geometry" and o[1][1].split("\x00")[0] == wanted)
    points = child(mesh, "Vertices")[1][0]
    corners = child(mesh, "PolygonVertexIndex")[1][0]
    layer = child(mesh, "LayerElementUV")
    coords = child(layer, "UV")[1][0] if layer else (0.0, 0.0)
    indexed = child(layer, "UVIndex") if layer else None
    indexed = indexed[1][0] if indexed else None
    kind = child(mesh, "LayerElementMaterial")
    materials = child(kind, "Materials")[1][0] if kind and child(kind, "Materials") else (0,)
    out, face, polygon = [], [], 0
    for at, index in enumerate(corners):
        last = index < 0
        vertex = ~index if last else index
        uv = indexed[at] if indexed else at
        face.append((tuple(points[vertex * 3:vertex * 3 + 3]),
                     (coords[uv * 2], 1.0 - coords[uv * 2 + 1]) if layer else (0.0, 0.0)))
        if last:
            slot = materials[polygon] if len(materials) > 1 else materials[0]
            for k in range(1, len(face) - 1):
                three = (face[0], face[k], face[k + 1])
                out.append([[c[0] for c in three], [c[1] for c in three], slot])
            face, polygon = [], polygon + 1
    return out


# ---- FBX scenes: models placed by their own transforms ----

def fbx_props(node):
    """The P entries of a node's Properties70 as {name: values}."""
    block = child(node, "Properties70")
    return {p[1][0]: p[1][4:] for p in block[2]} if block else {}


def turn(order_degrees):
    """The rotation of an FBX Euler triple (XYZ order: x first), as rows."""
    ax, ay, az = (math.radians(a) for a in order_degrees)
    cx, sx, cy, sy, cz, sz = math.cos(ax), math.sin(ax), math.cos(ay), math.sin(ay), math.cos(az), math.sin(az)
    rx = ((1, 0, 0), (0, cx, -sx), (0, sx, cx))
    ry = ((cy, 0, sy), (0, 1, 0), (-sy, 0, cy))
    rz = ((cz, -sz, 0), (sz, cz, 0), (0, 0, 1))

    def mul(a, b):
        return tuple(tuple(sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)) for i in range(3))
    return mul(rz, mul(ry, rx))


def model_matrix(props):
    """(rotation-and-scale rows, translation) of a Model's own transform."""
    t = tuple(props.get("Lcl Translation", (0.0, 0.0, 0.0))[:3])
    r = tuple(props.get("Lcl Rotation", (0.0, 0.0, 0.0))[:3])
    s = tuple(props.get("Lcl Scaling", (1.0, 1.0, 1.0))[:3])
    pre = tuple(props.get("PreRotation", (0.0, 0.0, 0.0))[:3])
    a, b = turn(pre), turn(r)
    rot = tuple(tuple(sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)) for i in range(3))
    rows = tuple(tuple(rot[i][j] * s[j] for j in range(3)) for i in range(3))
    return rows, t


def compose(outer, inner):
    """`inner` placed within `outer`."""
    (ar, at), (br, bt) = outer, inner
    rows = tuple(tuple(sum(ar[i][k] * br[k][j] for k in range(3)) for j in range(3)) for i in range(3))
    move = tuple(sum(ar[i][k] * bt[k] for k in range(3)) + at[i] for i in range(3))
    return rows, move


class Scene:
    """The meshes of an FBX file, in world space, tagged (model, material), and
    each material's picture (an embedded texture, else its colour)."""

    def __init__(self, data):
        top = fbx(data)
        self.top = top
        objects = next(n for n in top if n[0] == "Objects")[2]
        links = next(n for n in top if n[0] == "Connections")[2]
        self.by_id = {o[1][0]: o for o in objects if o[1] and isinstance(o[1][0], int)}
        self.parent, self.children = {}, {}
        for link in links:
            kind, child_id, parent_id = link[1][0], link[1][1], link[1][2]
            if kind == "OO":
                self.parent.setdefault(child_id, []).append(parent_id)
                self.children.setdefault(parent_id, []).append(child_id)
            elif kind == "OP":
                self.children.setdefault(parent_id, []).append(child_id)
                self.parent.setdefault(child_id, []).append(parent_id)
        self.link_kinds = {(l[1][1], l[1][2]): (l[1][3] if len(l[1]) > 3 else "") for l in links}

    def kind(self, ident, name):
        node = self.by_id.get(ident)
        return node is not None and node[0] == name

    def world(self, ident):
        node = self.by_id[ident]
        mine = model_matrix(fbx_props(node))
        for parent in self.parent.get(ident, []):
            if self.kind(parent, "Model"):
                return compose(self.world(parent), mine)
        return mine

    def picture(self, material_id):
        """The diffuse texture of a material, or a flat colour."""
        node = self.by_id[material_id]
        for texture in self.children.get(material_id, []):
            if not self.kind(texture, "Texture"):
                continue
            if self.link_kinds.get((texture, material_id), "") not in ("DiffuseColor", "BaseColor", ""):
                continue
            for video in self.children.get(texture, []):
                content = child(self.by_id[video], "Content") if self.kind(video, "Video") else None
                if content and content[1] and isinstance(content[1][0], bytes) and len(content[1][0]) > 100:
                    try:
                        return Image.open(io.BytesIO(content[1][0])).convert("RGB")
                    except Exception:
                        pass
        colour = fbx_props(node).get("DiffuseColor") or fbx_props(node).get("Diffuse") or (0.6, 0.6, 0.6)
        return Image.new("RGB", (8, 8), tuple(int(min(max(c, 0), 1) * 255) for c in colour[:3]))

    def triangles(self, skip=()):
        """Every mesh model's triangles in world space, tagged (model, material)."""
        out, pictures = [], {}
        for ident, node in self.by_id.items():
            if node[0] != "Model":
                continue
            name = node[1][1].split("\x00")[0]
            if any(word in name for word in skip):
                continue
            geometry = next((g for g in self.children.get(ident, []) if self.kind(g, "Geometry")), None)
            if geometry is None:
                continue
            materials = [m for m in self.children.get(ident, []) if self.kind(m, "Material")]
            names = []
            for m in materials:
                label = self.by_id[m][1][1].split("\x00")[0]
                names.append(label)
                pictures.setdefault(label, self.picture(m))
            rows, move = self.world(ident)
            mesh = self.by_id[geometry]
            wanted = mesh[1][1].split("\x00")[0]
            for corners, uvs, slot in fbx_geometry(self.top, wanted):
                label = names[slot] if slot < len(names) else (names[0] if names else "none")
                if label not in pictures:
                    pictures[label] = Image.new("RGB", (8, 8), (150, 150, 150))
                placed = [tuple(sum(rows[i][k] * p[k] for k in range(3)) + move[i] for i in range(3))
                          for p in corners]
                out.append([placed, uvs, (name, label)])
        return out, pictures


class Pictures:
    def __init__(self, pictures):
        self.pictures = pictures

    def picture(self, material, named=None):
        return self.pictures[material]


# ---- uncompressed .blend (before Blender 3.4's attribute layers) ----

class Blend:
    def __init__(self, data):
        assert data[:7] == b"BLENDER" and data[7:9] == b"-v"
        self.data = data
        self.at = {}
        self.blocks = []
        off = 12
        while off < len(data):
            code, size, old, sdna, count = struct.unpack_from("<4siQii", data, off)
            off += 24
            block = (code.rstrip(b"\0"), size, old, sdna, count, off)
            self.blocks.append(block)
            self.at[old] = block
            if code == b"ENDB":
                break
            off += size
        for code, size, _, _, _, start in self.blocks:
            if code == b"DNA1":
                self._dna(data[start:start + size])

    def _dna(self, d):
        def strings(p):
            count = struct.unpack_from("<i", d, p + 4)[0]
            p += 8
            out = []
            for _ in range(count):
                end = d.index(b"\0", p)
                out.append(d[p:end].decode())
                p = end + 1
            return out, (p + 3) & ~3

        names, p = strings(4)
        types, p = strings(p)
        lengths = struct.unpack_from("<%dH" % len(types), d, p + 4)
        p = (p + 4 + 2 * len(types) + 3) & ~3
        count = struct.unpack_from("<i", d, p + 4)[0]
        p += 8
        self.structs, self.named = [], {}
        for _ in range(count):
            kind, fields = struct.unpack_from("<hh", d, p)
            p += 4
            found, off = {}, 0
            for _ in range(fields):
                ftype, fname = struct.unpack_from("<hh", d, p)
                p += 4
                name = names[fname]
                pointer = name.startswith("*") or name.startswith("(*")
                size = 8 if pointer else lengths[ftype]
                clean = name
                while "[" in clean:
                    a, b = clean.index("["), clean.index("]")
                    size *= int(clean[a + 1:b])
                    clean = clean[:a] + clean[b + 1:]
                found[clean.strip("*()")] = (off, types[ftype], size, pointer)
                off += size
            self.structs.append((types[kind], found, lengths[kind]))
            self.named[types[kind]] = (found, lengths[kind])

    def field(self, base, struct_name, name):
        off, kind, size, pointer = self.named[struct_name][0][name]
        base += off
        if pointer:
            return struct.unpack_from("<Q", self.data, base)[0]
        if kind == "char":
            raw = self.data[base:base + size]
            return raw.split(b"\0")[0].decode(errors="replace") if size > 1 else raw[0]
        form = {"int": "i", "float": "f", "short": "h", "uchar": "B"}.get(kind)
        if form:
            count = size // struct.calcsize(form)
            values = struct.unpack_from("<%d%s" % (count, form), self.data, base)
            return values[0] if count == 1 else values
        return base

    def get(self, block, name):
        return self.field(block[5], self.structs[block[3]][0], name)

    def name(self, block):
        return self.field(self.get(block, "id"), "ID", "name")[2:]

    def pictures(self, material):
        """The file names and bytes of the packed images a material's nodes use."""
        for item in (b for b in self.blocks if b[0] == b"MA" and self.name(b) == material):
            tree = self.at.get(self.get(item, "nodetree"))
            if not tree:
                continue
            # The end block claims address 0, so null pointers are tested.
            def at(pointer):
                return self.at.get(pointer) if pointer else None

            node = at(self.field(self.get(tree, "nodes"), "ListBase", "first"))
            while node:
                image = at(self.get(node, "id")) if (
                    self.get(node, "idname") == "ShaderNodeTexImage") else None
                packed = at(self.get(image, "packedfile")) if image else None
                if packed:
                    data = self.at[self.get(packed, "data")]
                    size = self.get(packed, "size")
                    yield self.name(image), self.data[data[5]:data[5] + size]
                node = at(self.get(node, "next"))

    def meshes(self, mapped=False):
        """(object name, triangles in world space tagged with a material name).
        With `mapped`, each corner has its place on the texture, v downwards."""
        for item in (b for b in self.blocks if b[0] == b"OB"):
            if self.get(item, "type") != 1:
                continue
            mesh = self.at[self.get(item, "data")]
            matrix = self.get(item, "obmat")
            vertex, polygon, loop = (self.at[self.get(mesh, n)] for n in ("mvert", "mpoly", "mloop"))

            def each(block, kind):
                size = self.named[kind][1]
                return (block[5] + k * size for k in range(block[4]))

            points = []
            for at in each(vertex, "MVert"):
                x, y, z = self.field(at, "MVert", "co")
                points.append(tuple(
                    x * matrix[k] + y * matrix[4 + k] + z * matrix[8 + k] + matrix[12 + k]
                    for k in range(3)))
            loops = [self.field(at, "MLoop", "v") for at in each(loop, "MLoop")]
            coords = None
            if mapped and self.get(mesh, "mloopuv"):
                layer = self.at[self.get(mesh, "mloopuv")]
                coords = [self.field(at, "MLoopUV", "uv") for at in each(layer, "MLoopUV")]
                coords = [(u, 1.0 - v) for u, v in coords]
            materials = []
            table = self.at.get(self.get(mesh, "mat"))
            if table:
                for k in range(self.get(mesh, "totcol")):
                    pointer = struct.unpack_from("<Q", self.data, table[5] + 8 * k)[0]
                    found = self.at.get(pointer)
                    materials.append(self.name(found) if found else "")
            triangles = []
            for at in each(polygon, "MPoly"):
                start = self.field(at, "MPoly", "loopstart")
                count = self.field(at, "MPoly", "totloop")
                slot = self.field(at, "MPoly", "mat_nr")
                tag = materials[slot] if slot < len(materials) else ""
                face = [points[v] for v in loops[start:start + count]]
                on = coords[start:start + count] if coords else [(0, 0)] * count
                for k in range(1, len(face) - 1):
                    triangles.append([[face[0], face[k], face[k + 1]],
                                      [on[0], on[k], on[k + 1]], tag])
            yield self.name(item), triangles


# ---- textures ----

def image(archive, name):
    return Image.open(io.BytesIO(archive.read(name))).convert("RGB")


def with_light(colour, emissive):
    """The colour map: where `emissive` shines it replaces the colour, at the
    alpha that says it gives light."""
    colour = colour.resize((SIDE, SIDE), Image.LANCZOS)
    emissive = emissive.resize((SIDE, SIDE), Image.LANCZOS)
    r, g, b = emissive.split()
    bright = ImageChops.lighter(ImageChops.lighter(r, g), b).point(lambda v: 255 if v > 60 else 0)
    colour = Image.composite(emissive, colour, bright)
    colour.putalpha(bright.point(lambda v: LIT if v else 255))
    return colour


def tinted(colour, tint):
    """Recolour paintwork: its light and dark kept, in another hue. Pale wear
    stays pale."""
    out = colour.copy()
    pixels = out.load()
    for y in range(out.height):
        for x in range(out.width):
            r, g, b = pixels[x, y]
            light = (r * 3 + g * 6 + b) / 10
            wear = min(max((light - 90) / 60, 0.0), 1.0)
            painted = [min(255, light * t / 55) for t in tint]
            pixels[x, y] = tuple(round(painted[k] * (1 - wear) + (r, g, b)[k] * wear)
                                 for k in range(3))
    return out


# ---- the props ----

def car():
    with zipfile.ZipFile(NEW / "sci-fi-car-pack.zip") as pack:
        triangles = obj(pack.read("Flying-Transport-Vehicle.obj").decode("utf-8", "replace"))
        nested = io.BytesIO(pack.read("Flying-Transport-Vehicle-Textures.zip"))
    with zipfile.ZipFile(nested) as textures:
        def find(name):
            return next(n for n in textures.namelist()
                        if n.startswith("PBR-Textures/") and n.endswith(name))
        emissive = image(textures, find("FTV_Emissive.png"))
        # White, blue, red, black: modern_props::LIVERY.
        colours = [image(textures, find(n)) for n in (
            "FTV_WhitePaint_BaseColor.png", "FTV_BaseColor.png",
            "FTV_RedPaint_BaseColor.png", "FTV_BlackPaint_BaseColor.png")]
    # The low nose is the front.
    shaped = local(triangles, (0, 1, 0), (0, 0, 1), length=4.9)
    return shaped, [with_light(c, emissive) for c in colours]


def container():
    with zipfile.ZipFile(NEW / "Sci-Fi_Mining_Container.zip") as pack:
        top = fbx(pack.read("Container.fbx"))
        panels = [image(pack, "Maps/" + n).resize((SIDE, SIDE), Image.LANCZOS) for n in (
            "Container1_1_Base_color.png", "Container1_2_Base_color.png")]
    # Thinned: a yard holds dozens, and ribs under 20 cm are lost in play.
    body = decimate(fbx_geometry(top, "Cube.038"), 12.0)
    lid = decimate(fbx_geometry(top, "Cube.035"), 24.0)
    # The two main materials side by side; the few number plates use the first.
    out = []
    for corners, uvs, slot in body:
        out.append([corners, [((uv[0] + (slot == 1)) / 2, uv[1]) for uv in uvs], slot])
    for corners, uvs, _ in lid:
        out.append([corners, [((uv[0] + 1) / 2, uv[1]) for uv in uvs], 1])
    atlas = Image.new("RGB", (SIDE, SIDE))
    for k, panel in enumerate(panels):
        atlas.paste(panel.resize((SIDE // 2, SIDE), Image.LANCZOS), (k * SIDE // 2, 0))
    variants = [atlas, tinted(atlas, (42, 74, 104)), tinted(atlas, (62, 88, 62)),
                tinted(atlas, (124, 94, 40))]
    textures = []
    for variant in variants:
        variant = variant.convert("RGBA")
        textures.append(variant)
    # Length along x in the source; 4.9 m long, standing on its own base.
    return local(out, (0, 1, 0), (1, 0, 0), scale=0.0121, base=True), textures


def lamps():
    with zipfile.ZipFile(NEW / "street lights.zip") as pack:
        triangles = obj(pack.read("Lowpoly+modern+street+lamp.obj").decode("utf-8", "replace"))
    for name, source, height in (("lamp-road", "Street_Light_1_(grey)", 8.4),
                                 ("lamp-post", "Street_Light_2_(grey)", 5.2)):
        parts = [t for t in triangles if t[2][0].startswith(source)]
        top = max(p[1] for t in parts for p in t[0])
        # The post is what reaches the ground.
        foot = [p for t in parts for p in t[0] if p[1] < 0.05]
        at = tuple(sum(p[k] for p in foot) / len(foot) for k in range(3))
        # The lamps keep every facet; the metal is simplified.
        lit = [t for t in parts if t[2][1].startswith("Light")]
        metal = decimate([t for t in parts if not t[2][1].startswith("Light")], 0.05)
        scale = height / top

        def placed(corners):
            # x stays the arm's reach; z turned over into the game's hand.
            moved = [((p[0] - at[0]) * scale, p[1] * scale, -(p[2] - at[2]) * scale)
                     for p in corners]
            return [moved[0], moved[2], moved[1]]

        out = [[placed(c), [palette("DarkSteel")] * 3, ""] for c, _, _ in metal]
        warm = [palette("Warm")] * 3
        for corners, _, _ in lit:
            shape = placed(corners)
            normal = unit(cross(sub(shape[1], shape[0]), sub(shape[2], shape[0])))
            # Just proud of the metal, and seen from either side.
            shape = [tuple(p[k] + normal[k] * 0.02 for k in range(3)) for p in shape]
            out.append([shape, warm, ""])
        # A lens round the head that shows from any side after dark.
        points = [p for t in lit for p in placed(t[0])]
        low = [min(p[k] for p in points) for k in range(3)]
        high = [max(p[k] for p in points) for k in range(3)]
        if name == "lamp-road":
            low[1], high[1] = low[1] - 0.13, high[1] - 0.01
        else:
            low = [-0.14, high[1] - 0.2, -0.14]
            high = [0.14, high[1], 0.14]
        out += box(low, high, warm)
        yield name, out


def security_drone():
    blend = Blend((NEW / "Sci-Fi+Security+Drone+.blend").read_bytes())
    objects = {name: triangles for name, triangles in blend.meshes()
               if not name.startswith(("Cube", "Plane"))}

    def centre(name):
        points = [p for t in objects[name] for p in t[0]]
        return tuple(sum(p[k] for p in points) / len(points) for k in range(3))

    # The blades give the sideways axis; the eye is ahead.
    sideways = unit(sub(centre("RightBlade"), centre("Left Blade")))
    forward = unit(cross((0, 0, 1), (sideways[0], sideways[1], 0)))
    hub = tuple((centre("RightBlade")[k] + centre("Left Blade")[k]) / 2 for k in range(3))
    if dot(sub(centre("Eye"), hub), forward) < 0:
        forward = tuple(-v for v in forward)
    # The body is modelled as one half and mirrored across the middle.
    body = objects["Body"]
    side = unit(cross(forward, (0, 0, 1)))
    reach = [dot(sub(p, hub), side) for t in body for p in t[0]]
    if min(reach) > -0.2 * max(reach) or max(reach) < -0.2 * min(reach):
        def flip(p):
            off = 2 * dot(sub(p, hub), side)
            return tuple(p[k] - off * side[k] for k in range(3))
        objects["Body"] = body + [
            [[flip(c[0]), flip(c[2]), flip(c[1])], uvs, tag] for c, uvs, tag in body]
    print("drone materials", sorted({t[2] for v in objects.values() for t in v}))

    def paint(name, material):
        words = material.lower()
        if name == "Head Light" and "light" in words:
            return "Warm"
        if "light" in words or "emis" in words:
            return "Beacon"
        if "glass" in words:
            return "Glass"
        if "blade" in words:
            return "Black"
        if "dark" in words:
            return "DarkSteel"
        return "Steel"

    out = []
    for name, triangles in objects.items():
        triangles = [[c, [palette(paint(name, tag))] * 3, tag] for c, _, tag in triangles]
        out += decimate(triangles, 0.11)
    return local(out, (0, 0, 1), forward, width=2.4)


def sphere_drone():
    blend = Blend((NEW / "glass sphere.blend").read_bytes())
    shells = [t for name, t in blend.meshes() if name.startswith("Icosphere")]
    # Modelled as a dome: the other half is its reflection.
    floor = min(p[2] for t in shells for c in t for p in c[0])
    shells = [shell + [[[(p[0], p[1], 2 * floor - p[2]) for p in (c[0], c[2], c[1])], uvs, tag]
                       for c, uvs, tag in shell] for shell in shells]
    out = []
    for k, triangles in enumerate(shells):
        for n, (corners, _, _) in enumerate(triangles):
            # Plated metal with a few glazed facets and a lamp or two.
            paint = "Steel" if k == 0 else "DarkSteel"
            if n % 11 == 3:
                paint = "Glass"
            if n % 47 == 7:
                paint = "Cool"
            out.append([corners, [palette(paint)] * 3, ""])
    return local(out, (0, 0, 1), (0, 1, 0), width=1.1)


# ---- the colony and industrial packs ----

COLONY = "sci-fi colony asset pack.zip"
# Bolts and nuts are too small to show and cost thousands of triangles.
SPECKS = ("nut", "bolt_head")
# Materials that give light after dark.
GLOWING = ("light", "window", "skylight", "emissive", "neon")


class Kit:
    """An OBJ pack read in memory: its triangles by object and its pictures."""

    def __init__(self, name):
        self.zip = zipfile.ZipFile(NEW / name)
        names = self.zip.namelist()
        self.pictures = [n for n in names if n.endswith(".png")]
        text = self.zip.read(next(n for n in names if n.endswith(".obj"))).decode("utf-8", "replace")
        self.triangles = obj(text)
        self.maps, self.colours = {}, {}
        # Materials whose picture is redrawn in another colour.
        self.recoloured = {}
        material = None
        for line in self.zip.read(next(n for n in names if n.endswith(".mtl"))).decode(
                "utf-8", "replace").splitlines():
            words = line.split()
            if not words:
                continue
            if words[0] == "newmtl":
                material = words[1]
            elif words[0] == "map_Kd":
                self.maps[material] = line.replace(chr(92), "/").split("/")[-1]
            elif words[0] == "Kd":
                self.colours[material] = tuple(round(float(x) * 255) for x in words[1:4])

    def picture(self, material, named):
        """The colour map of a material, or its plain colour. `named` finds one
        for packs whose material file names none."""
        wanted = named(material) if named else "/" + self.maps.get(material, "?")
        found = next((n for n in self.pictures if ("/" + n).endswith(wanted)), None)
        if found:
            picture = image(self.zip, found)
            wanted = self.recoloured.get(material)
            return picture if wanted is None else recolour(picture, wanted)
        if named or material in self.maps:
            raise SystemExit(f"no texture for {material}")
        return Image.new("RGB", (4, 4), self.colours.get(material, (160, 160, 160)))


def recolour(picture, colour):
    """The picture's light and shade in another colour, on average `colour`."""
    grey = picture.convert("L")
    mean = max(1.0, sum(i * n for i, n in enumerate(grey.histogram())) / (grey.width * grey.height))
    return Image.merge("RGB", [
        grey.point(lambda v, c=c: min(255, round(v * c / mean))) for c in colour])


def thinned(triangles, most, fit=False):
    """No more than `most` triangles, merging corners material by material."""
    if len(triangles) <= most:
        return triangles
    groups = {}
    for triangle in triangles:
        groups.setdefault(triangle[2], []).append(triangle)
    points = [p for t in triangles for p in t[0]]
    reach = max(max(p[k] for p in points) - min(p[k] for p in points) for k in range(3))
    low, high = reach / 2000, reach / 4
    best = None
    for _ in range(18):
        cell = (low + high) / 2
        out = [t for group in groups.values() for t in decimate(group, cell, fit)]
        if len(out) > most:
            low = cell
        else:
            high, best = cell, out
    return best


def atlas(kit, triangles, side, named=None):
    """The materials' maps as one square atlas, and the triangles on it."""
    counts = {}
    for _, _, (_, material) in triangles:
        counts[material] = counts.get(material, 0) + 1
    materials = sorted(counts, key=lambda m: (-counts[m], m))
    across = math.ceil(math.sqrt(len(materials)))
    cell = side // across
    sheet = Image.new("RGBA", (side, side), (0, 0, 0, 255))
    place = {}
    for k, material in enumerate(materials):
        column, row = k % across, k // across
        picture = kit.picture(material, named).resize((cell, cell), Image.LANCZOS).convert("RGBA")
        if material.endswith(" pane"):
            picture.putalpha(PANE)
        elif any(word in material.lower() for word in GLOWING):
            picture.putalpha(LIT)
        sheet.paste(picture, (column * cell, row * cell))
        place[material] = (column * cell, row * cell)
    out = []
    for corners, uvs, (_, material) in triangles:
        x, y = place[material]
        # Half a texel in, so a neighbour does not bleed over the edge.
        moved = [((x + 0.5 + min(max(u, 0.0), 1.0) * (cell - 1)) / side,
                  (y + 0.5 + min(max(v, 0.0), 1.0) * (cell - 1)) / side) for u, v in uvs]
        out.append([corners, moved, material])
    return out, sheet


def piece(kit, name, most, side, named=None):
    """One object of a pack, standing on y = 0 about its middle, in metres."""
    chosen = [t for t in kit.triangles
              if t[2][0] == name and not any(w in t[2][1].lower() for w in SPECKS)]
    if not chosen:
        raise SystemExit(f"no object {name}")
    shaped, sheet = atlas(kit, thinned(chosen, most), side, named)
    return local(shaped, (0, 1, 0), (0, 0, 1), scale=1.0, base=True), sheet


# The colours of the landing zone's lights, taken from its emissive maps.
PAD_LIGHTS = (("Circle_Lights", (2, 171, 56)), ("Lights_White", (244, 232, 232)),
              ("Outer_Lights", (212, 1, 11)), ("Ramp_lights", (39, 255, 121)))
# The foot of a landing zone's picture kept for the lights' colours, texels.
PAD_STRIP = CLOSE_SIDE // 16


def landing_zones(kit):
    """The pack's landing zone: one mesh and a picture for each of its deck
    numbers, 1 to 4, with the lights' colours along the picture's foot."""
    chosen = [t for t in kit.triangles if t[2][0] == "Landing_Zone_01"]
    deck = [t for t in chosen if t[2][1] == "Landing_Zone_01_Main"]
    lamps = [t for t in chosen if t[2][1] != "Landing_Zone_01_Main"]
    if not deck or not lamps:
        raise SystemExit("no landing zone")
    height = (CLOSE_SIDE - PAD_STRIP) / CLOSE_SIDE
    fixtures = []
    for corners, _, (_, material) in lamps:
        k = next(k for k, (name, _) in enumerate(PAD_LIGHTS) if material.endswith(name))
        at = ((k + 0.5) / 8, (CLOSE_SIDE - PAD_STRIP / 2) / CLOSE_SIDE)
        fixtures.append([corners, [at] * 3, ""])

    def shaped(surface):
        faces = []
        for corners, uvs, _ in surface:
            moved = [(min(max(u, 0.0), 1.0), min(max(v, 0.0), 1.0) * height) for u, v in uvs]
            faces.append([corners, moved, ""])
        return local(faces + fixtures, (0, 1, 0), (0, 0, 1), scale=1.0, base=True)

    sheets = []
    swatch = CLOSE_SIDE // 8
    for number in range(1, 5):
        sheet = Image.new("RGBA", (CLOSE_SIDE, CLOSE_SIDE), (0, 0, 0, 255))
        wanted = f"/Landing_Zone_0{number}_Main_BaseColor.png"
        picture = image(kit.zip, next(n for n in kit.pictures if n.endswith(wanted)))
        resized = picture.resize((CLOSE_SIDE, CLOSE_SIDE - PAD_STRIP), Image.LANCZOS)
        sheet.paste(resized.convert("RGBA"), (0, 0))
        for k, (_, colour) in enumerate(PAD_LIGHTS):
            sheet.paste(colour + (LIT,), (k * swatch, CLOSE_SIDE - PAD_STRIP, (k + 1) * swatch, CLOSE_SIDE))
        sheets.append(sheet)
    return shaped(deck), shaped(thinned(deck, 1500)), sheets


# ---- the storage tank pack ----

TANKS = "industrial storage tank asset pack.zip"


class TankPack:
    """The tank pack's .blend, with the pictures packed inside it."""

    def __init__(self):
        with zipfile.ZipFile(NEW / TANKS) as pack:
            packed = pack.read("Industrial_Storage_Tanks.blend")
        self.blend = Blend(gzip.decompress(packed))
        self.objects = {
            name: [[corners, uvs, (name, material)] for corners, uvs, material in triangles]
            for name, triangles in self.blend.meshes(mapped=True)}

    def picture(self, material, named):
        for name, data in self.blend.pictures(material):
            if "BaseColor.png" in name:
                return Image.open(io.BytesIO(data)).convert("RGB")
        raise SystemExit(f"no texture for {material}")

    def chosen(self, name):
        return [t for t in self.objects[name]
                if not any(w in t[2][1].lower() for w in SPECKS)]


def stood(triangles, forward):
    """Standing on y = 0 about its middle; the pack's z is up."""
    return local(triangles, (0, 0, 1), forward, scale=1.0, base=True)


def family(pack, names, most, forward):
    """Tanks of one shape in several markings: the first one's mesh, and a
    texture for each on the same layout."""
    first = pack.chosen(names[0])
    twins = [pack.chosen(name) for name in names]
    if any(len(twin) != len(first) for twin in twins):
        raise SystemExit(f"{names} are not one shape")
    mesh, sheets = None, []
    thin = thinned(first, most)
    # The same atlas layout for each: its material in place of the first's.
    for twin in twins:
        other = {a[2][1]: b[2][1] for a, b in zip(first, twin)}

        class Swapped:
            def picture(self, material, named):
                return pack.picture(other[material], named)

        shaped, sheet = atlas(Swapped(), thin, 256)
        mesh = mesh or stood(shaped, forward)
        sheets.append(sheet)
    return mesh, sheets


def drums(pack):
    """Four drums on a pallet, in four colours."""
    def moved(name, at):
        triangles = pack.chosen(name)
        points = [p for t in triangles for p in t[0]]
        middle = [(min(p[k] for p in points) + max(p[k] for p in points)) / 2 for k in (0, 1)]
        shift = (at[0] - middle[0], at[1] - middle[1], at[2] - min(p[2] for p in points))
        return [[[tuple(p[k] + shift[k] for k in range(3)) for p in corners], uvs, tag]
                for corners, uvs, tag in triangles]

    mesh, sheets = None, []
    for colour in ("Blue", "Red", "Black", "Blue_White"):
        drum = "Oil_Drum_" + colour
        pallet = thinned(moved("Pallet_Light_Wood", (0, 0, 0)), 120)
        stack = list(pallet)
        for x, y in ((-0.3, -0.3), (0.3, -0.3), (-0.3, 0.3), (0.3, 0.3)):
            stack += thinned(moved(drum, (x, y, 0.18)), 90)
        shaped, sheet = atlas(pack, stack, 256)
        mesh = mesh or stood(shaped, (0, 1, 0))
        sheets.append(sheet)
    return mesh, sheets


def largest(triangles, most):
    """The `most` largest faces of a building, as they were: its walls and roof
    stay whole, and the small detail (frames, rails, fittings) is left out. Merging
    a building's corners instead crumples its walls."""
    if len(triangles) <= most:
        return triangles
    def area(t):
        plane = plane_of(t[0])
        return plane[1] if plane else 0.0
    keep = set(sorted(range(len(triangles)), key=lambda k: -area(triangles[k]))[:most])
    return [t for k, t in enumerate(triangles) if k in keep]


def plainer(triangles, most):
    """A thinned copy stretched back to the shape's own bounds, which merging
    corners draws in."""
    thin = (thinned(triangles, most, True) or thinned(triangles, most * 3, True)
            or triangles)

    def bounds(shape):
        points = [p for t in shape for p in t[0]]
        return ([min(p[k] for p in points) for k in range(3)],
                [max(p[k] for p in points) for k in range(3)])

    (low, high), (was_low, was_high) = bounds(thin), bounds(triangles)
    stretch = [(was_high[k] - was_low[k]) / max(high[k] - low[k], 1e-6) for k in range(3)]
    return [[[tuple(was_low[k] + (p[k] - low[k]) * stretch[k] for k in range(3)) for p in corners],
             uvs, tag] for corners, uvs, tag in thin]


# ---- the factory, the slum tower and the housing collection ----

# How much larger than the pack's own model the gateway is made across the road
# (so its feet stand at the edges of an approach road, 14 m wide) and in height
# and depth (the tallest building of a settlement is 26 m, the gateway 28 m).
GATEWAY_STRETCH = (1.0, 0.9, 1.0)
SLUM = "CyberpunkSlum.fbx"
HOUSING = "SciFi_Housing_Collection.zip"
# Houses of the collection (1-based) drawn as homes, and those drawn as cabins
# for frontier places.
HOMES = (1, 2, 5, 7, 11, 21, 23, 27, 28, 30)
CABINS = (13, 14, 17, 18)
# The small ones, kept at their own size, for narrow lots and under domes.
PODS = ((24, 7.8), (6, 8.4))
TOWNHOUSE = (22, 8.0)
# How wide a detached house and a frontier cabin are, metres: with their depth
# about 10 m by 10 m of ground.
HOME_WIDTH = 10.5
CABIN_WIDTH = 9.5


def panes(triangles, pictures, width):
    """The glass tall enough to be a window, in a building to be `width` metres
    across, renamed so the atlas marks it for lighting."""
    def material(tag):
        return tag[1] if isinstance(tag, tuple) else tag

    glass = [k for k, t in enumerate(triangles) if "glass" in material(t[2]).lower()]
    if not glass:
        return triangles
    points = [p for t in triangles for p in t[0]]
    across = max(p[0] for p in points) - min(p[0] for p in points)
    tall = RAILING * across / width
    leader = {}

    def find(key):
        while leader.setdefault(key, key) != key:
            leader[key] = leader[leader[key]]
            key = leader[key]
        return key

    keys = {k: [tuple(round(c, 3) for c in p) for p in triangles[k][0]] for k in glass}
    for first, second, third in keys.values():
        leader[find(second)] = find(first)
        leader[find(third)] = find(first)
    heights = {}
    for corners in keys.values():
        low_high = heights.setdefault(find(corners[0]), [math.inf, -math.inf])
        low_high[0] = min(low_high[0], *(p[1] for p in corners))
        low_high[1] = max(low_high[1], *(p[1] for p in corners))
    out = list(triangles)
    for k, corners in keys.items():
        low, high = heights[find(corners[0])]
        if high - low >= tall:
            corners_, uvs, tag = triangles[k]
            name = material(tag) + " pane"
            pictures[name] = pictures[material(tag)]
            out[k] = [corners_, uvs, (tag[0], name) if isinstance(tag, tuple) else name]
    return out


def scene_prop(data, width, most, side, skip=(), colours=None, whole=False):
    """One FBX scene as a prop `width` metres across, standing on y = 0. A
    building to be kept `whole` drops its smallest faces to fit, rather than
    having its corners merged."""
    triangles, pictures = Scene(data).triangles(skip)
    for name, colour in (colours or {}).items():
        if name in pictures:
            pictures[name] = Image.new("RGB", (8, 8), colour)
    fit = largest if whole else thinned
    shaped, sheet = atlas(Pictures(pictures), fit(triangles, most), side)
    return local(shaped, (0, 1, 0), (0, 0, 1), width=width, base=True), sheet


# The works: each object of the colony pack with how much it is scaled (across,
# up, deep) and where it stands, metres right and forward of the middle. The
# two thin tanks are its chimneys, the tallest parts, where the smoke comes out.
WORKS = (
    ("Hanger", (1.0, 1.0, 1.0), (-5.7, 0.0)),
    ("Hanger", (1.0, 1.15, 1.0), (5.7, 0.0)),
    ("Power_Generator_Unit", (0.9, 0.9, 0.9), (-16.6, -3.0)),
    ("Vertical_Tank_Metallic", (1.3, 1.2, 1.3), (13.6, 5.5)),
    ("Vertical_Tank_White", (1.3, 1.2, 1.3), (13.6, 0.5)),
    ("Horizontal_Gas_Tank_White", (1.0, 1.0, 1.0), (-16.6, 7.0)),
    ("Vertical_Tank_Black", (0.7, 2.5, 0.7), (13.6, -6.5)),
    ("Vertical_Tank_Red", (0.7, 2.2, 0.7), (-13.0, -9.5)),
)


def works(colony):
    """A works put together from the colony pack's sheds, plant and tanks."""
    chosen = []
    for name, stretch, (right, forward) in WORKS:
        part = [t for t in colony.triangles
                if t[2][0] == name and not any(w in t[2][1].lower() for w in SPECKS)]
        if not part:
            raise SystemExit(f"no object {name}")
        points = [p for t in thinned(part, 900) for p in t[0]]
        low = [min(p[k] for p in points) for k in range(3)]
        high = [max(p[k] for p in points) for k in range(3)]
        middle = ((low[0] + high[0]) / 2, low[1], (low[2] + high[2]) / 2)
        offset = (right, 0.0, forward)
        for corners, uvs, tag in thinned(part, 900):
            moved = [tuple((p[k] - middle[k]) * stretch[k] + offset[k] for k in range(3))
                     for p in corners]
            chosen.append([moved, uvs, tag])
    shaped, sheet = atlas(colony, chosen, CLOSE_SIDE)
    return local(shaped, (0, 1, 0), (0, 0, 1), scale=1.0, base=True), sheet


def slum_tower():
    return scene_prop((NEW / SLUM).read_bytes(), 24.0, 6000, SIDE, whole=True)


def house(data, width, most=3000):
    """One house of the collection, `width` metres across, with its faces
    surfaced at their real size (tools/house_surfaces.py). Its blank blocks,
    with no material, lie over its walls and windows and are left out."""
    from house_surfaces import surface

    triangles, pictures = Scene(data).triangles()
    triangles = [[c, u, t[1] if isinstance(t, tuple) else t] for c, u, t in triangles]
    triangles = [t for t in triangles if t[2] != "none"]
    triangles = panes(triangles, pictures, width)
    colours = {name: picture.convert("RGB").resize((1, 1)).getpixel((0, 0))
               for name, picture in pictures.items()}
    standing = local(triangles, (0, 1, 0), (0, 0, 1), width=width, base=True)
    shaped, sheet, density = surface(largest(standing, most), colours, CLOSE_SIDE, (LIT, PANE))
    print(f"house surfaced at {density:.0f} texels a metre")
    return shaped, sheet


def housing():
    """The houses wanted, each with an atlas of its surfaced faces."""
    out = []
    with zipfile.ZipFile(NEW / HOUSING) as pack:
        wanted = [(f"home-{k}", n, HOME_WIDTH) for k, n in enumerate(HOMES)]
        wanted += [(f"cabin-{k}", n, CABIN_WIDTH) for k, n in enumerate(CABINS)]
        wanted += [(f"pod-{k}", n, width) for k, (n, width) in enumerate(PODS)]
        wanted.append(("townhouse", *TOWNHOUSE))
        for prop, number, width in wanted:
            name = next(n for n in pack.namelist()
                        if n.endswith(".fbx") and f"HOUSE_{number:02}_" in n)
            # The houses carry blank blocks, with no material, over their
            # walls and windows; both drawn, they flicker through each other.
            out.append((prop, house(pack.read(name), width)))
    return out


# ---- the sci-fi platform road pack ----

ROADS = "sci-fi-platform-road-pack-45260ea5-2389-48dd-aca7-795e9420e573.zip"


def road_piece(file, width, most, side, stretch=None):
    """One piece of the road pack, its pictures (base colour with the glow added
    in) read from the pack's own texture archive."""
    with zipfile.ZipFile(NEW / ROADS) as pack:
        data = pack.read(file)
        pictures = zipfile.ZipFile(io.BytesIO(pack.read("Texture.zip")))
        triangles, kinds = Scene(data).triangles()
        for label in kinds:
            base = Image.open(io.BytesIO(pictures.read(f"Texture/{label}_BaseColor.jpg"))).convert("RGB")
            glow = Image.open(io.BytesIO(pictures.read(f"Texture/{label}_Emissive.jpg"))).convert("RGB")
            kinds[label] = ImageChops.add(base, glow)
    shaped, sheet = atlas(Pictures(kinds), thinned(triangles, most), side)
    made = local(shaped, (0, 1, 0), (0, 0, 1), width=width, base=True)
    if stretch:
        made = [[[tuple(p[k] * stretch[k] for k in range(3)) for p in corners], uvs, tag]
                for corners, uvs, tag in made]
    return made, sheet


def road_pack():
    """The pack's bridge tower pair, as a gateway over a spaceport's approach
    (stretched so the road passes between its feet), and its lamp for the
    streets of the most advanced places."""
    return (road_piece("cgtrader_optimized_SM_Bridge.fbx", 22.5, 900, SIDE, GATEWAY_STRETCH),
            road_piece("cgtrader_optimized_SM_lamp.fbx", 1.7, 400, 256))


# ---- the second batch of bought buildings ----

RELAY = "scifi building 3d model free.zip"
OFFICE = "building 79.zip"
BILLBOARD = "sci-fi billboard.zip"
HQ_DIR = NEW / "Scifi HQ"
TECH_DIR = NEW / "4 Square High Tech Buildings"
BOXES_DIR = NEW / "Shipping Containers"
CACHE = ROOT / ".cache" / "bake"


def unrar(archive, names):
    """Some of a RAR archive's files, read with the system's bsdtar."""
    import shutil
    import subprocess
    CACHE.mkdir(parents=True, exist_ok=True)
    missing = [n for n in names if not (CACHE / n).exists()]
    if missing:
        tool = shutil.which("bsdtar") or "C:/Windows/System32/tar.exe"
        subprocess.run([tool, "-xf", str(archive), "-C", str(CACHE), *missing], check=True)
    Image.MAX_IMAGE_PIXELS = None
    return [Image.open(CACHE / n).convert("RGB") for n in names]


def flat_kit(colours, glowing=()):
    """Plain-coloured materials as a picture kit; `glowing` ones get a name the
    atlas lights at night."""
    return Pictures({name: Image.new("RGB", (8, 8), colour) for name, colour in colours.items()})


def obj_scene(text, names):
    """An OBJ's triangles tagged (object, material), the material renamed by
    `names` (a function of the pack's own name)."""
    return [[c, u, (o, names(m))] for c, u, (o, m) in obj(text)]


def industrial(colony):
    """The works' hall under a dome, from the colony pack."""
    return piece(colony, "Dome_02", 4000, CLOSE_SIDE)


def relay():
    """A house-like building with a dish on its roof."""
    with zipfile.ZipFile(NEW / RELAY) as pack:
        triangles, _ = Scene(pack.read("building.fbx")).triangles()
        picture = image(pack, "T_Cliffs_BuildingA_D.png")
    shaped, sheet = atlas(Pictures({"Cliffs_BuildingA_Mat": picture}),
                          thinned(triangles, 3500), SIDE)
    return local(shaped, (0, 1, 0), (0, 0, 1), width=16.0, base=True), sheet


OFFICE_COLOURS = {"vraymm": (150, 154, 160), "glass": (92, 128, 160), "_8": (70, 72, 78)}


def office():
    """The tall office tower: pale panels, blue glass that lights at night. The
    pack's model stands on a flat backdrop (Box09), which is left out; it is
    modelled with z up."""
    rename = {"glass": "window glass"}
    with zipfile.ZipFile(NEW / OFFICE) as pack:
        text = pack.read("Building_79_Obj/Building_79_Obj/Building_79_Obj.obj").decode("utf-8", "replace")
    triangles = [t for t in obj_scene(text, lambda m: rename.get(m, m)) if t[2][0] != "Box09"]
    kit = flat_kit({rename.get(k, k): v for k, v in OFFICE_COLOURS.items()})
    shaped, sheet = atlas(kit, thinned(triangles, 3000), 64)
    return local(shaped, (0, 0, 1), (0, 1, 0), scale=48.0 / 1100.0, base=True), sheet


HQ_COLOURS = {"polySurface1SG": (128, 148, 168), "pCube1SG": (150, 150, 156),
              "pPlane4SG": (70, 74, 84), "polySurface5SG": (176, 178, 182),
              "polySurface4SG": (176, 178, 182), "polySurface3SG": (176, 178, 182)}


def hq():
    """The headquarters: a glass block on a plinth with its three masts, in
    plain colours (the pack's own file holds only floor plates)."""
    triangles = obj_scene((HQ_DIR / "building.obj").read_text(errors="replace"), lambda m: m)
    shaped, sheet = atlas(flat_kit(HQ_COLOURS), thinned(triangles, 1500), 64)
    return local(shaped, (0, 1, 0), (0, 0, 1), width=34.0, base=True), sheet


def tech_cluster():
    """Four square high-tech blocks standing together, with their light maps."""
    base, glow = unrar(TECH_DIR / "texture.rar", [
        "texture/standardSurface1_Base_color.png", "texture/standardSurface1_Emissive.png"])
    triangles, _ = Scene((TECH_DIR / "Building+-+6.fbx").read_bytes()).triangles()
    # One map for the whole cluster, used as it is.
    shaped = [[c, u, "Material"] for c, u, _ in triangles]
    return local(shaped, (0, 1, 0), (0, 0, 1), width=54.0, base=True), with_light(base, glow)


def cyber_containers():
    """The cyberpunk shipping container in its red, blue and green liveries: the
    body's map on the left half of the sheet, the rest on the right."""
    triangles, _ = Scene((BOXES_DIR / "Cyberpunk+Container.fbx").read_bytes()).triangles()
    triangles = thinned([[c, u, (m, t)] for c, u, (m, t) in triangles], 1800)
    out = []
    for corners, uvs, (_, material) in triangles:
        out.append([corners, [((u + (material == "Others")) / 2, v) for u, v in uvs], material])
    sheets = []
    for suffix in ("", "_Blue", "_Green"):
        body, rest = unrar(BOXES_DIR / "Textures-1.rar", [
            f"Structure_BaseColor{suffix}.png", f"Others_BaseColor{suffix}.png"])
        sheet = Image.new("RGBA", (SIDE, SIDE))
        sheet.paste(body.resize((SIDE // 2, SIDE), Image.LANCZOS), (0, 0))
        sheet.paste(rest.resize((SIDE // 2, SIDE), Image.LANCZOS), (SIDE // 2, 0))
        sheets.append(sheet)
    # Its length runs along z; 6.1 m, a standard box.
    return local(out, (0, 1, 0), (0, 0, 1), length=6.1, base=True), sheets


# Made-up goods for the town billboards: ground, accent, the name, what it is
# and the line under it.
ADVERTS = (
    ((70, 22, 6), (255, 168, 48), "ZIP-O", "FUEL TABLETS", "DROP ONE IN. FEEL FASTER."),
    ((6, 40, 52), (96, 240, 224), "ORBIT NOODLE", "HOT IN FOUR SECONDS", "NOW WITH REAL FLAVOUR"),
    ((36, 10, 60), (230, 120, 255), "DR VANTA'S", "ANTI-LAG TONIC", "TWO SIPS BEFORE HYPERSPACE"),
    ((8, 20, 54), (120, 176, 255), "KESTREL", "HULL INSURANCE", "WE PAY SOME CLAIMS"),
    ((14, 14, 16), (240, 208, 128), "CHRONA", "WATCHES", "STILL RIGHT AFTER THE JUMP"),
    ((10, 48, 22), (168, 255, 128), "MOONMILK", "FRESH FROM ORBIT", "FROM CONTENTED ROBOTS"),
)


def advert(ground, accent, name, what, line, wide=1024, high=576):
    """One lit advert, lettered with the imaging library's own face so that it
    bakes the same everywhere."""
    from PIL import ImageDraw, ImageFont
    picture = Image.new("RGB", (wide, high), ground)
    draw = ImageDraw.Draw(picture)
    for ring in range(5, 0, -1):
        r = ring * high // 7
        tone = tuple(g + (a - g) * (6 - ring) // 14 for g, a in zip(ground, accent))
        draw.ellipse((wide * 3 // 4 - r, high * 2 // 5 - r, wide * 3 // 4 + r, high * 2 // 5 + r),
                     fill=tone)
    draw.rectangle((0, 0, wide, high // 28), fill=accent)
    draw.rectangle((0, high - high // 28, wide, high), fill=accent)

    def letter(text, top, size, colour):
        font = ImageFont.load_default(size=size)
        while draw.textlength(text, font=font) > wide - 80 and size > 20:
            size -= 4
            font = ImageFont.load_default(size=size)
        x = (wide - draw.textlength(text, font=font)) / 2
        draw.text((x, top), text, font=font, fill=colour, stroke_width=max(size // 40, 1),
                  stroke_fill=colour)

    letter(name, high * 12 // 100, 170, accent)
    letter(what, high * 50 // 100, 92, (244, 248, 255))
    letter(line, high * 74 // 100, 54, (200, 208, 224))
    return picture


def billboard():
    """The roadside billboard: the bought sci-fi board in its two paints, raised
    on two legs, its slatted screen showing one of the adverts."""
    root = CACHE / "signboard"
    mesh = root / "Sci-fi-Billbord-Game.obj"
    if not mesh.exists():
        import shutil
        import subprocess
        root.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(NEW / BILLBOARD) as pack:
            (root / "model.rar").write_bytes(pack.read("Sci-fi Billbord Game_obj.rar"))
        tool = shutil.which("bsdtar") or "C:/Windows/System32/tar.exe"
        subprocess.run([tool, "-xf", str(root / "model.rar"), "-C", str(root)], check=True)
    Image.MAX_IMAGE_PIXELS = None
    skins = [Image.open(root / "Textures" / folder / "PBR-MetalRoungh" / name).convert("RGB")
             for folder, name in (("Skin1", "Bildbord_Scin1_BaseColor.png"),
                                  ("Scin2", "Bildbord_Scin2_BaseColor.png"))]
    triangles = obj_scene(mesh.read_text(errors="replace"), lambda m: m)
    body = [[c, u, (o, "frame")] for c, u, (o, m) in triangles if m == "Bilbord_Skin1"]
    # Its turning slats leave gaps between them, so each side of the opening
    # gets one flat screen instead. Turning into the game's axes mirrors the
    # model, so the lettering is laid on mirrored to read the right way.
    screen = []
    for z, side in ((1.02, 1.0), (0.78, -1.0)):
        at = [(-2.81 * side, 1.08, z), (2.81 * side, 1.08, z),
              (2.81 * side, 4.23, z), (-2.81 * side, 4.23, z)]
        uv = [(1.0, 1.0), (0.0, 1.0), (0.0, 0.0), (1.0, 0.0)]
        for three in ((0, 1, 2), (0, 2, 3)):
            screen.append([[at[i] for i in three], [uv[i] for i in three], ("screen", "neon screen")])
    # The legs it stands on, in a plain grey part of its paint.
    legs = []
    for x in (-2.2, 2.2):
        lo, hi = (x - 0.22, -2.6, 0.25), (x + 0.22, 0.2, 0.69)
        at = [[(lo, hi)[(i >> k) & 1][k] for k in range(3)] for i in range(8)]
        for face in ((0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4),
                     (1, 5, 7, 3)):
            for three in ((face[0], face[1], face[2]), (face[0], face[2], face[3])):
                legs.append([[tuple(at[i]) for i in three], [(0.38, 0.8)] * 3, ("leg", "frame")])
    parts = thinned(body, 2600) + legs + screen
    sheets, shaped = [], None
    for k, words in enumerate(ADVERTS):
        kit = Pictures({"frame": skins[k % 2], "neon screen": advert(*words)})
        shaped, sheet = atlas(kit, parts, CLOSE_SIDE)
        sheets.append(sheet)
    return local(shaped, (0, 1, 0), (0, 0, 1), width=9.0, base=True), sheets


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    props, textures = [], []

    def textured(name, made):
        triangles, images = made
        props.append((name, len(textures) + 1, len(images), triangles))
        textures.extend(images)

    textured("car", car())
    textured("container", container())
    for name, triangles in lamps():
        props.append((name, 0, 1, triangles))
    props.append(("drone-security", 0, 1, security_drone()))
    props.append(("drone-sphere", 0, 1, sphere_drone()))

    tanks = TankPack()
    for name, names, most, forward in (
            ("tank-sphere", ("LPG_Sphere_Tank", "Liquid_Hydrogen_Sphere_Tank",
                             "Liquid_Oxygen_Sphere_Tank", "Methane_Gas_Sphere_Tank"),
             900, (0, 1, 0)),
            ("tank-upright", ("Vertical_Storage_Tank_White", "Vertical_Storage_Tank_Metallic",
                              "Vertical_Storage_Tank_Blue", "Vertical_Storage_Black"),
             500, (0, 1, 0)),
            ("tank-long", ("LPG_Storage_Tank", "Bitumen_Emulsion_Storage_Tank",
                           "Hydrochloric_Acid_Storage_Tank"), 500, (1, 0, 0)),
            ("tank-bulk", ("Petroleum_Spirit_Bulk_Tank", "Acrylic_Acid_Bulk_Tank",
                           "Corrosive_Materials_Bulk_Tank", "Recycled_Oil_Bulk_Tank"),
             400, (1, 0, 0)),
            ("tank-large", ("Large_Storage_Tank_Oil", "Large_Storage_Tank_Petroleum",
                            "Large_Storage_Tank_Propane",
                            "Large_Storage_Tank_Ammonium_Hydroxide"), 1600, (0, 1, 0)),
            ("tank-process", ("Benzene_Tank", "Methanol_Tank"), 1600, (0, 1, 0))):
        textured(name, family(tanks, names, most, forward))
    textured("drums", drums(tanks))
    far_from = len(props) - 7
    colony = Kit(COLONY)
    for name, source, most in (
            ("habitat", "Habitat_Module", 1500), ("hangar", "Hanger", 9000),
            ("dome", "Dome_01", 1200), ("biozone", "Bio_Zone", 1500),
            ("solar", "Solar_Panel_Structure_01", 500), ("mast-radar", "Doppler_Radar_Mast", 900),
            ("mast-comms", "Communication_Mast", 900), ("dish", "Satellite_Dish", 1400),
            ("generator", "Power_Generator_Unit", 1500)):
        shaped, sheet = piece(colony, source, most, CLOSE_SIDE if name == "hangar" else SIDE)
        textured(name, (shaped, [sheet]))
    factory, slum = works(colony), slum_tower()
    textured("factory", (factory[0], [factory[1]]))
    textured("slum", (slum[0], [slum[1]]))
    for name, (shaped, sheet) in housing():
        textured(name, (shaped, [sheet]))
    gateway, lamp = road_pack()
    textured("gateway", (gateway[0], [gateway[1]]))
    textured("road-lamp", (lamp[0], [lamp[1]]))
    # Added after the rest, so their pictures keep their numbers.
    pad, pad_far, pad_maps = landing_zones(colony)
    textured("pad", (pad, pad_maps))
    _, pad_first, pad_variants, _ = props[-1]
    props.append(("pad-far", pad_first, pad_variants, pad_far))
    # Its cells are orange; they are given the first design's dark blue.
    colony.recoloured["Solar_Panel_02_Inner"] = (49, 81, 107)
    shaped, sheet = piece(colony, "Solar_Panel_Structure_02", 500, SIDE)
    textured("solar-long", (shaped, [sheet]))
    for name, (shaped, sheet) in (("industrial", industrial(colony)), ("relay", relay()),
                                  ("office", office()), ("hq", hq()),
                                  ("tech", tech_cluster())):
        textured(name, (shaped, [sheet]))
    textured("billboard", billboard())
    boxes, sheets = cyber_containers()
    textured("container-cyber", (boxes, sheets))
    # A plainer shape of each for the distance, wearing the same textures.
    for name, first, variants, triangles in props[far_from:]:
        # Drums are specks by then and are left out; merging corners tears
        # holes in the glazed shells, so those keep their shape.
        # A town has only a few landing zones, so they keep theirs as well.
        if name in ("drums", "dome", "biozone", "pad", "pad-far"):
            continue
        # A building keeps its biggest faces; the rest are thinned by merging corners.
        if name == "hangar":
            far = plainer(triangles, 150)
        elif name.startswith(("home-", "cabin-", "pod-", "townhouse")):
            far = largest(triangles, 500)
        elif name == "billboard":
            far = largest(triangles, 400)
        elif name == "slum":
            far = largest(triangles, 1100)
        elif name in ("factory", "industrial", "relay", "office", "hq", "tech"):
            far = largest(triangles, len(triangles) // 4)
        else:
            far = plainer(triangles, len(triangles) // 8)
        props.append((name + "-far", first, variants, far))

    data = bytearray(b"FFEPROP1")
    data += struct.pack("<I", len(props))
    for name, first, variants, triangles in props:
        data += encode(name, first, variants, triangles)
        points = [p for t in triangles for p in t[0]]
        size = [round(max(p[k] for p in points) - min(p[k] for p in points), 2) for k in range(3)]
        print(f"{name}: {len(triangles)} triangles, {variants} textures, size {size}")
    (OUT / "props.bin").write_bytes(data)
    for index, picture in enumerate(textures):
        picture.save(OUT / f"prop-{index:02}.png", optimize=True)
    print(f"wrote {len(data)} bytes and {len(textures)} textures to {OUT}")


if __name__ == "__main__":
    sys.exit(main())
