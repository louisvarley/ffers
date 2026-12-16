"""Build the station interiors' cargo, doors and plants in `assets/Cargo` from the bought
archives in `../ffers-art-source`.

Every model is written the same way, so the game needs no special case for one: its width
along x, standing on y = 0 about its own middle, with its textures named in `model.toml`.
A door has the objects `frame`, `top`, `bottom` and perhaps `lamps`.

Needs Python with numpy and Pillow, Windows' tar (which reads RAR) and cargo (for the
plant's simplification). Run from anywhere:

    python -I tools/import-interior-art.py

The archives are read and not changed; they are unpacked into a temporary folder that is
removed afterwards, and nothing in them is run. The game centres each mesh as it loads
it.
"""

import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path

import numpy as np
from PIL import Image

Image.MAX_IMAGE_PIXELS = None
ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT.parent / "ffers-art-source"
OUT = ROOT / "assets" / "Cargo"
TAR = r"C:\Windows\System32\tar.exe"


def unpack(archive, into):
    """The OBJ copy of a plain or nested archive, unpacked into the new folder `into`."""
    inner, files = into / "inner", into / "files"
    inner.mkdir(parents=True)
    files.mkdir()
    with zipfile.ZipFile(SOURCE / archive) as pack:
        nested = [
            n for n in pack.namelist() if n.lower().endswith(("_obj.rar", "_obj.zip"))
        ]
        if nested:
            pack.extract(nested[0], inner)
            subprocess.run([TAR, "-xf", str(inner / nested[0]), "-C", str(files)], check=True)
        else:
            pack.extractall(files)
    return files


def find(files, name):
    found = sorted(files.rglob(name))
    if not found:
        raise SystemExit(f"{name} is missing under {files}")
    return found[0]


def load(path):
    """An OBJ as a list of triangles: (object, material, [(position, uv, normal)] * 3)."""
    points, uvs, normals, out = [], [], [], []
    current = material = ""

    def index(text, values, default):
        if not text:
            return default
        at = int(text)
        return values[at - 1 if at > 0 else at]

    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        fields = line.split()
        if not fields:
            continue
        if fields[0] == "v":
            points.append(np.array(fields[1:4], float))
        elif fields[0] == "vt":
            uvs.append(np.array(fields[1:3], float))
        elif fields[0] == "vn":
            normals.append(np.array(fields[1:4], float))
        elif fields[0] in ("o", "g"):
            current = line[len(fields[0]) :].strip()
        elif fields[0] == "usemtl":
            material = fields[1]
        elif fields[0] == "f":
            corners = []
            for field in fields[1:]:
                parts = (field.split("/") + ["", ""])[:3]
                corners.append(
                    (
                        index(parts[0], points, None),
                        index(parts[1], uvs, np.zeros(2)),
                        index(parts[2], normals, np.zeros(3)),
                    )
                )
            for i in range(1, len(corners) - 1):
                out.append((current, material, [corners[0], corners[i], corners[i + 1]]))
    return out


def middle(triangles):
    flat = np.array([c[0] for t in triangles for c in t[2]])
    low, high = flat.min(0), flat.max(0)
    return np.array([(low[0] + high[0]) / 2, low[1], (low[2] + high[2]) / 2])


def write(folder, triangles, maps, about=None):
    """`model.obj`, `model.mtl` and `model.toml`. `maps` gives each material's textures."""
    about = middle(triangles) if about is None else about
    lines, count, state = ["mtllib model.mtl"], 0, (None, None)
    for name, material, corners in sorted(triangles, key=lambda t: (t[0], t[1])):
        if name != state[0]:
            lines.append(f"o {name}")
            state = (name, None)
        if material != state[1]:
            lines.append(f"usemtl {material}")
            state = (name, material)
        for at, uv, normal in corners:
            lines.append("v %.5f %.5f %.5f" % tuple(at - about))
            lines.append("vt %.5f %.5f" % tuple(uv))
            lines.append("vn %.4f %.4f %.4f" % tuple(normal))
        lines.append("f " + " ".join(f"{count + k}/{count + k}/{count + k}" for k in (1, 2, 3)))
        count += 3
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "model.obj").write_text("\n".join(lines) + "\n", encoding="utf-8")
    (folder / "model.mtl").write_text(
        "".join(f"newmtl {m}\nKd 0.5 0.5 0.5\n" for m in maps), encoding="utf-8"
    )
    toml = ['mesh = "model.obj"', 'materials = "model.mtl"']
    for material, files in maps.items():
        toml.append(f"\n[material_maps.{material}]")
        toml += [f'{role} = "{file}"' for role, file in files.items()]
    (folder / "model.toml").write_text("\n".join(toml) + "\n", encoding="utf-8")


def pictures(folder, prefix="", **sources):
    """Save each texture at the size the game holds it, and name it for the manifest.
    `smoothness` is a picture whose alpha is smoothness, saved as roughness."""
    folder.mkdir(parents=True, exist_ok=True)
    out = {}
    for role, source in sources.items():
        if role == "smoothness":
            alpha = Image.open(source).convert("RGBA").getchannel("A")
            image, role = Image.eval(alpha, lambda v: 255 - v), "roughness"
        else:
            image = source if isinstance(source, Image.Image) else Image.open(source)
            image = image.convert("L" if role in ("roughness", "ao") else "RGB")
        side = 2048 if role == "albedo" else 1024
        side = min(side, max(image.size))
        image = image.resize((side, side), Image.LANCZOS)
        name = f"{prefix}{role}.{'jpg' if role == 'albedo' else 'png'}"
        image.save(folder / name, **({"quality": 93} if role == "albedo" else {}))
        out[role] = name
    return out


def renamed(triangles, name=None, material=None):
    return [(name or o, material or m, c) for o, m, c in triangles]


def box(name, archive, temporary, **textures):
    files = unpack(f"cargo boxes/{archive}", temporary / name)
    folder = OUT / name
    maps = pictures(folder, **{role: find(files, f) for role, f in textures.items()})
    triangles = renamed(load(find(files, "*.obj")), name="body", material="body")
    write(folder, triangles, {"body": maps})
    print(name, len(triangles), "triangles", flush=True)


SEAM, LEAF_WIDE, LEAF_DEEP = 1.40, 2.72, 0.26


def parts_by_shape(triangles):
    """For a door modelled as one mesh: what hangs together inside the opening is a leaf,
    cut at the seam by where each face lies; the rest is the frame."""
    ids = {}
    parent = []

    def root(a):
        while parent[a] != a:
            parent[a] = parent[parent[a]]
            a = parent[a]
        return a

    faces = []
    for _, _, corners in triangles:
        face = []
        for at, _, _ in corners:
            key = tuple(np.round(at, 4))
            if key not in ids:
                ids[key] = len(parent)
                parent.append(len(parent))
            face.append(ids[key])
        faces.append(face)
        for other in face[1:]:
            parent[root(other)] = root(face[0])
    groups = {}
    for face, triangle in zip(faces, triangles):
        groups.setdefault(root(face[0]), []).append(triangle)
    out = []
    for group in groups.values():
        flat = np.array([c[0] for t in group for c in t[2]])
        inside = np.abs(flat[:, 0]).max() <= LEAF_WIDE and np.abs(flat[:, 2]).max() <= LEAF_DEEP
        for _, material, corners in group:
            height = sum(c[0][1] for c in corners) / 3
            part = ("top" if height > SEAM else "bottom") if inside else "frame"
            out.append((part, material, corners))
    return out


def textured_door(name, files, textures):
    folder = OUT / name
    maps = pictures(folder, **textures)
    triangles = load(find(files, "*.obj"))
    names = {o for o, _, _ in triangles}
    if len(names) == 1:
        triangles = parts_by_shape(triangles)
    else:
        part = lambda o: "frame" if "Portal" in o else "top" if "Top" in o else "bottom"
        triangles = [(part(o), m, c) for o, m, c in triangles]
    triangles = renamed(triangles, material="body")
    # About the leaves, so the frame stands round the opening however it was modelled.
    leaves = [t for t in triangles if t[0] != "frame"]
    write(folder, triangles, {"body": maps}, middle(leaves))
    counted = {p: sum(t[0] == p for t in triangles) for p in ("frame", "top", "bottom")}
    print(name, counted, flush=True)


# The draft door has only tiling relief and roughness; its parts take these colours.
SHADES = {
    "Metal_Black": (44, 47, 54),
    "Metal_Hrom": (150, 154, 162),
    "Metal_Dark": (92, 96, 106),
    # The door's material colour, a muted teal.
    "Metal_Gren": (74, 134, 128),
    "Emissiv": (255, 176, 64),
}


def draft_door(name, temporary):
    files = unpack("doors/sci-fi door draft.zip", temporary / name)
    folder = OUT / name
    grain = np.asarray(Image.open(find(files, "Roughness.01.png")).convert("L"), np.float32)
    grain = (grain - grain.mean()) / (grain.std() + 1)
    # One picture, three tints across and two down; relief and roughness tile under each.
    side = 1024
    colour = Image.new("RGB", (side * 3, side * 2))
    cell = np.array(Image.fromarray(grain).resize((side, side), Image.BILINEAR))
    for at, shade in enumerate(SHADES.values()):
        # The door's own wear: its roughness picture's scuffs, dark in the hollows and
        # bright where the paint has rubbed thin.
        worn = np.asarray(shade, np.float32) * (1 + 0.13 * cell)[..., None]
        worn += (np.clip(cell - 1.1, 0, None) * 45)[..., None]
        tile = Image.fromarray(worn.clip(0, 255).astype(np.uint8))
        colour.paste(tile, ((at % 3) * side, (at // 3) * side))

    def tiled(path, mode):
        one = Image.open(path).convert(mode).resize((512, 512), Image.LANCZOS)
        many = Image.new(mode, (1536, 1024))
        for x in range(3):
            for y in range(2):
                many.paste(one, (x * 512, y * 512))
        return many.resize((1024, 1024), Image.LANCZOS)

    colour.resize((2048, 2048), Image.LANCZOS).save(folder / "albedo.jpg", quality=93)
    tiled(find(files, "Metal Normal OpenGL.png"), "RGB").save(folder / "normal.png")
    tiled(find(files, "Roughness.01.png"), "L").point(lambda v: v * 0.68).save(
        folder / "roughness.png")
    maps = {"body": {"albedo": "albedo.jpg", "normal_opengl": "normal.png",
                     "roughness": "roughness.png"}}
    order = list(SHADES)
    triangles = []
    for o, m, c in load(find(files, "*.obj")):
        part = "lamps" if m == "Emissiv" and o != "Arc_Mesh" else (
            "frame" if o == "Arc_Mesh" else "top" if "Top" in o else "bottom"
        )
        at = order.index(m)
        offset, size = np.array([at % 3 / 3, (1 - at // 3) / 2]), np.array([1 / 3, 1 / 2])
        placed = [
            (p, offset + np.clip(uv, 0.003, 0.997) * size, n) for p, uv, n in c
        ]
        triangles.append((part, "body", placed))
    leaves = [t for t in triangles if t[0] in ("top", "bottom")]
    write(folder, triangles, maps, middle(leaves))
    print(name, len(triangles), "triangles", flush=True)


def aloe(temporary):
    """The two planted pots as two models, each thinned to what a hall can stand."""
    files = unpack("double aloe plant.zip", temporary / "aloe")
    full = load(find(files, "cgaxis_models_21_20.obj"))
    stage = temporary / "stage" / "Cargo"
    across = middle(full)[0]
    kinds = {"_01": "leaf", "_02": "stone", "_03": "pot"}
    full = [(o, kinds[o[-3:]], c) for o, _, c in full]
    pot = Image.new("RGB", (64, 64), (38, 40, 44))
    jpg = lambda n: find(files, f"cgaxis_models_21_20{n}.jpg")
    for name, side in (("plant-aloe-a", -1), ("plant-aloe-b", 1)):
        half = [t for t in full if (sum(c[0][0] for c in t[2]) / 3 - across) * side > 0]
        # Inches as modelled: the game scales each by its height.
        maps = {
            "leaf": pictures(stage / name, "leaf-", albedo=jpg("_01")),
            "stone": pictures(stage / name, "stone-", albedo=jpg("_02")),
            "pot": pictures(stage / name, "pot-", albedo=pot),
        }
        write(stage / name, half, maps)
        subprocess.run(
            ["cargo", "run", "-q", "-p", "ffe-tools", "--", "prop-lod", "--assets",
             str(stage.parent), "--folder", "Cargo", "--prop", name, "--ratio", "1.0",
             "--max-triangles", "7000", "--force"],
            check=True,
            cwd=ROOT,
        )
        folder = OUT / name
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
        for file in (stage / name).iterdir():
            if file.suffix in (".jpg", ".mtl"):
                shutil.copy(file, folder / file.name)
        low = (stage / name / "lod" / "low.obj").read_text(encoding="utf-8")
        low = low.replace("mtllib low.mtl", "mtllib model.mtl")
        (folder / "model.obj").write_text(low, encoding="utf-8")
        manifest = (stage / name / "model.toml").read_text(encoding="utf-8")
        manifest = manifest.replace('low_mesh = "lod/low.obj"\n', "")
        (folder / "model.toml").write_text(manifest, encoding="utf-8")


def main():
    with tempfile.TemporaryDirectory() as temporary:
        temporary = Path(temporary)
        box("crate-steel", "sci-fi box.zip", temporary, albedo="AlbedoTransparency.png",
            normal_directx="Normal_Directx.png", smoothness="MetallicSmoothness.png",
            ao="AO.png")
        box("crate-bronze", "sci-fi box(1).zip", temporary, albedo="*Base_Color.png",
            normal_opengl="*OpenGL.png", roughness="*Roughness.png", ao="*AO.png")
        box("container-white", "sci-fi container(1).zip", temporary,
            albedo="Container_AlbedoTransparency.png",
            normal_directx="Container_Normal_DirectX.png",
            smoothness="ContainerMetallicSmoothness.png", ao="Containerl_AO.png")
        box("drum", "sci-fi container(2).zip", temporary,
            albedo="Versatile texture/*BaseColor.png",
            normal_directx="Versatile texture/*Dirextx.png",
            roughness="Versatile texture/*Roughness.png",
            ao="Versatile texture/*AO.png")
        box("crate-blue", "sci-fi container(3).zip", temporary, albedo="*Base_color.png",
            normal_opengl="*Normal_OpenGL.png", roughness="*Roughness.png",
            ao="*Mixed_AO.png")

        files = unpack("doors/sci-fi door game 01.zip", temporary / "door-a")
        textured_door("door-a", files, {
            "albedo": find(files, "*Basecolor.png"), "normal_opengl": find(files, "*Normal.png"),
            "roughness": find(files, "*Roughness.png"), "ao": find(files, "*ao.png")})
        files = unpack("doors/sci-fi door game.zip", temporary / "door-b")
        textured_door("door-b", files, {
            "albedo": find(files, "Scin1/Universal textures/*Color.png"),
            "normal_opengl": find(files, "Scin1/Universal textures/*OpenGL.png"),
            "roughness": find(files, "Scin1/Universal textures/*Roughness.png")})
        draft_door("door-c", temporary)
        aloe(temporary)


if __name__ == "__main__":
    main()
