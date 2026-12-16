from __future__ import annotations

import base64
import hashlib
import io
import json
import re
import shutil
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit

from PIL import Image, ImageChops, ImageFilter, ImageOps

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_ASSETS = ROOT / "assets" / "ffed3d"
WORKSHOP = ROOT / ".cache" / "ship-skin-remaster"
TIERS = (512, 1024, 2048, 4096)
KINDS = ("albedo", "normal", "height", "roughness", "metallic", "ao", "emissive")
IDS = (14, 15, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31,
       32, 33, 34, 36, 38, 39, 40, 41, 42, 43, 44, 45, 46, 49, 53, 56, 61,
       65, 66, 67, 71)
NAMES = {
    14: "Escape Capsule", 23: "Eagle Long Range Fighter", 30: "Viper Defence Craft",
    31: "Saker III Fighter", 34: "Viper Defence MkII", 38: "Cobra Mk III",
    43: "Spar Attack Fighter", 46: "Turner Class", 71: "Long-range Cruiser",
}
ROLES = {
    "police": {30, 34},
    "imperial": {19, 25, 30, 32, 34, 56},
    "federal": {20, 21, 22, 23, 24, 30, 31, 33, 34, 39, 43},
    "pirate": set(range(19, 35)) | {36, 38, 39, 40, 41, 42, 43, 56, 65},
}
LEGACY = re.compile(r"skin(?:_?(?:[1-9][0-9]*|police|pirate|military|imperial|federal|black))?", re.I)
NO_TRIBAL = (
    "Do not add any tribal, tribal-style, Polynesian, Maori, Celtic, totem, ethnic, or ornamental "
    "knotwork, spiral, chevron or tattoo-like markings, patterns or motifs anywhere on the ship. "
    "Remove any such markings that appear in the source atlas and replace them with plain paint "
    "or the plain panel finish of the scheme."
)
NO_NEW_ART = (
    "Do not add any new painted faces, mouths, teeth, eyes, animals, mascots, pictures, insignia, emblems "
    "or nose art. Abstract paint patterns, stripes, panel blocks and weathering are fine. Keep figurative "
    "artwork only where it already appears in the source atlas, and keep it as it is."
)
SHIPYARDS = (
    "Muted teal paint, black trim and chrome-edged panel seams.",
    "Burnt ochre paint with bronze trim and unpainted metal on the wing tips.",
    "Slate navy paint with white pinstripes and a matte finish.",
    "Deep forest green paint, a grey underside and riveted panel borders.",
    "Oxblood red paint with brass accents around the cockpit and vents.",
    "Pale silver-white paint with dark graphite trim and a glossy nose.",
    "Sand and olive paint with heavy weathering on the lower hull.",
    "Bright steel-blue paint with yellow cautionary edges on the wings.",
    "Dark gunmetal paint with cream panel borders and a bare aluminium engine section.",
    "Off-white and rust paint with copper trim along the spine.",
)
DESIGNS = (
    "Hazard-stripe panels along the wing leading edges.",
    "Angular dazzle blocks in two tones across the upper hull.",
    "Scorch marks and burnt panels around the engine section, with a few patched panels.",
    "A clean two-tone split along the spine, with a crisp dividing line.",
    "Fine pinstripe trim tracing the panel seams.",
    "Dust camouflage: soft blotches over the top surfaces.",
    "Maintenance livery: grey primer patches over several panels.",
    "A single thin stripe down the centreline and a contrasting band across the wing tips.",
    "Worn overlay with bare metal showing on the wing tips and vents.",
    "Stencilled geometric panel blocks with a bold cut-out shape on the flank.",
)
CIVILIAN_BASE = (
    "This civilian variant was painted and trimmed by a different shipyard, so it does not match the "
    "factory colours. Keep the panel layout, UV islands, cockpit, vents and existing markings in place. "
    "Apply this shipyard's paint and trim: "
)


def defaults(ship):
    return {"name": NAMES.get(ship, str(ship)), "count": 3,
            **{role: ship in ships for role, ships in ROLES.items()}}


def slots(plan):
    names = ["skin"]
    names.extend(f"skin{number}" for number in range(1, plan["count"]))
    names.extend(f"skin{role}" for role in ROLES if plan[role])
    return names


def folder_key(root):
    return hashlib.sha256(str(root.resolve()).encode()).hexdigest()[:16]


def base_at(folder):
    matches = sorted(p for p in folder.glob("*") if p.is_file() and p.name.lower() == "skin.png")
    if len(matches) > 1:
        raise ValueError(f"{folder}: multiple files match skin.png")
    return matches[0] if matches else None


def original_for(root, ship):
    saved = WORKSHOP / folder_key(root) / "originals" / str(ship) / "skin.png"
    return saved if saved.is_file() else base_at(root / str(ship))


def open_image(path):
    with Image.open(path) as image:
        return image.convert("RGBA")


def fit(image, tier, ratio_size=None):
    width, height = ratio_size or image.size
    scale = tier / max(width, height)
    return image.resize((max(1, round(width * scale)), max(1, round(height * scale))),
                        Image.Resampling.LANCZOS)


def check_aspect(original, image):
    width, height = original.size
    incoming_width, incoming_height = image.size
    if abs(incoming_width / incoming_height / (width / height) - 1) > 0.015:
        raise ValueError(f"Atlas aspect ratio differs from the source ({original.size} vs {image.size}).")


def prompt_for(ship, name, slot, attempt=0):
    role_styles = {
        "skinpolice": ("Police scheme: light blue-grey paint with a slightly darker blue-grey trim on the panel "
                       "seams and one cobalt recognition stripe along each side of the hull."),
        "skinimperial": "Imperial fleet scheme: matte ivory and charcoal angular camouflage, with restrained gold blocks.",
        "skinfederal": "Federal fleet scheme: matte slate blue and grey block camouflage with restrained white blocks.",
        "skinpirate": "Pirate scheme: mismatched muted salvage paint, subtle wear, no emblems or skulls.",
    }
    if slot == "skin":
        style = ("Remaster the existing factory paint faithfully. Keep the original colours, hues, tones and "
                 "paint layout of every panel as they are. Only sharpen the detail and clean up the texture.")
    elif slot in role_styles:
        style = role_styles[slot]
    else:
        # Each ship starts from its own yard and design (stable hash), then every skin takes the next
        # one, so the skins of one ship never repeat a yard or design.
        base = hashlib.sha256(f"{ship}".encode()).digest()
        # Each regeneration (attempt) moves to the next yard and design.
        number = int(slot[4:]) + attempt
        yard = SHIPYARDS[(base[0] + number) % len(SHIPYARDS)]
        design = DESIGNS[(base[1] + number) % len(DESIGNS)]
        style = CIVILIAN_BASE + yard + " Add this design on top: " + design
    if attempt and slot != "skin":
        style += (" This is a fresh take: arrange the paint and trim differently from any earlier "
                  "attempt, and do not reuse the previous colours.")
    allowed = []
    if ship == 14:
        allowed.append("the exact word SOS on the escape pod")
    if slot == "skinpolice":
        allowed.append("the exact word POLICE in bold capital letters on the upper hull and wing panels")
    lettering = "Remove all existing and invented text, words, numbers, glyphs, logos and lettering."
    if allowed:
        lettering += " The only exceptions are " + " and ".join(allowed) + "."
    return (
        f"Edit the attached UV atlas for FFERS ship {ship} ({name}). Return only the flat PNG atlas "
        "as an image, ideally 2048 pixels on its longest side with the original aspect ratio. "
        "Keep the exact canvas framing, UV island boundaries, positions, orientation, padding and layout. "
        "Keep cockpit glass, existing vents, engines, panel boundaries and cutouts in place. "
        "Use clean, fine surface detail and restrained wear. Do not invent vents, hatches, geometry, "
        f"or a rendered 3D view. {style} {lettering} {NO_TRIBAL} {NO_NEW_ART}"
    )


def legacy_paths(folder):
    paths = []
    for path in folder.iterdir():
        if path.name.lower() == "model.toml":
            paths.append(path)
        elif path.is_file() and path.suffix.lower() == ".png" and LEGACY.fullmatch(path.stem):
            paths.append(path)
    skins = folder / "skins"
    if skins.is_dir():
        paths.extend(path for path in skins.iterdir() if LEGACY.fullmatch(path.name))
    skinpack = folder / "skinpack"
    if skinpack.is_dir():
        paths.extend(path for path in skinpack.rglob("*.png")
                     if LEGACY.fullmatch(path.stem))
    return sorted(paths)


def generate_livery(original, prompt, api_key):
    import requests

    atlas = fit(open_image(original), 2048)
    # The API canvas must align to 16 pixels and fit within a 3:1 ratio.
    width, height = (max(688, (side + 15) // 16 * 16) for side in atlas.size)
    left, top = (width - atlas.width) // 2, (height - atlas.height) // 2
    canvas = Image.new("RGBA", (width, height))
    canvas.paste(atlas, (left, top))
    buffer = io.BytesIO()
    canvas.save(buffer, format="PNG")
    response = requests.post(
        "https://api.openai.com/v1/images/edits",
        headers={"Authorization": f"Bearer {api_key}"},
        files={"image[]": ("uv-atlas.png", buffer.getvalue(), "image/png")},
        data={
            "model": "gpt-image-2.6-flare",
            "size": f"{width}x{height}",
            "quality": "high",
            "output_format": "png",
            "prompt": prompt + " Keep the exact supplied canvas and any transparent padding.",
        },
        timeout=(15, 300),
    )
    if not response.ok:
        try:
            detail = response.json().get("error", {}).get("message", "")
        except ValueError:
            detail = ""
        raise RuntimeError(f"OpenAI image edit failed (HTTP {response.status_code}). "
                           + detail.replace(api_key, "[redacted]"))
    outputs = response.json().get("data", [])
    if not outputs or not outputs[0].get("b64_json"):
        raise RuntimeError("OpenAI returned no image.")
    image = open_image(io.BytesIO(base64.b64decode(outputs[0]["b64_json"])))
    if image.size != canvas.size:
        raise ValueError(f"OpenAI returned {image.size}; expected {canvas.size} for this UV atlas.")
    return image.crop((left, top, left + atlas.width, top + atlas.height))


def gpu_upscale(image, base, weight):
    import requests

    base = base.rstrip("/")
    url = urlsplit(base)
    if url.scheme not in ("http", "https") or url.hostname not in ("localhost", "127.0.0.1", "::1"):
        raise ValueError("Enter the local ComfyUI URL, for example http://localhost:7821.")
    with requests.Session() as session:
        session.trust_env = False

        def call(method, path, **kwargs):
            response = session.request(method, base + path, timeout=60, **kwargs)
            response.raise_for_status()
            return response

        # Same four ComfyUI nodes as the existing workshop's upscale-only graph.
        buffer = io.BytesIO()
        image.convert("RGB").save(buffer, "PNG")
        filename = hashlib.sha256(buffer.getvalue()).hexdigest() + ".png"
        uploaded = call("POST", "/upload/image", files={
            "image": (filename, buffer.getvalue(), "image/png")
        }).json()
        source = "/".join(filter(None, (uploaded.get("subfolder"), uploaded["name"])))
        graph = {
            "1": {"class_type": "LoadImage", "inputs": {"image": source}},
            "2": {"class_type": "UpscaleModelLoader", "inputs": {"model_name": weight}},
            "3": {"class_type": "ImageUpscaleWithModel", "inputs": {
                "upscale_model": ["2", 0], "image": ["1", 0]}},
            "4": {"class_type": "SaveImage", "inputs": {
                "images": ["3", 0], "filename_prefix": "FFERS/ship-skin-remaster"}},
        }
        job = call("POST", "/prompt", json={"prompt": graph}).json()["prompt_id"]
        deadline = time.monotonic() + 900
        while time.monotonic() < deadline:
            result = call("GET", f"/history/{job}").json().get(job, {})
            if result.get("status", {}).get("status_str") == "error":
                raise RuntimeError(f"ComfyUI upscale failed for job {job}. Check its queue history.")
            outputs = result.get("outputs", {}).get("4", {}).get("images", [])
            if outputs:
                data = call("GET", "/view", params=outputs[0]).content
                return open_image(io.BytesIO(data))
            time.sleep(2)
        raise TimeoutError(f"ComfyUI upscale timed out for job {job}.")


def material_maps(source, height_source):
    # Derive only shallow relief from the source. Reuse it across paint schemes.
    gray = ImageOps.grayscale(source)
    if height_source is None:
        detail = ImageChops.subtract(gray, gray.filter(ImageFilter.GaussianBlur(2)), offset=128)
        height = detail.point(lambda value: 128 + (value - 128) // 4)
    else:
        height = ImageOps.grayscale(height_source)
    left = height.crop((0, 0, height.width - 1, height.height))
    right = height.crop((1, 0, height.width, height.height))
    top = height.crop((0, 0, height.width, height.height - 1))
    bottom = height.crop((0, 1, height.width, height.height))
    red = Image.new("L", height.size, 128)
    green = red.copy()
    red.paste(ImageChops.subtract(left, right, offset=128))
    green.paste(ImageChops.subtract(bottom, top, offset=128))
    return {
        "height": height,
        "normal": Image.merge("RGB", (red, green, Image.new("L", height.size, 255))),
        "roughness": gray.point(lambda value: 155 - value // 8),
        "metallic": Image.new("L", height.size, 24),
        "ao": Image.new("L", height.size, 255),
        "emissive": Image.new("RGB", height.size),
    }


def write_ship(stage, folder, original, imports, gpu, weight, progress):
    manifest = ['mesh = "model.x"']
    source = open_image(original)
    source_alpha = source.getchannel("A")
    opaque_source = source_alpha.getextrema() == (255, 255)
    source_rgb = source.convert("RGB")
    geometry = fit(source, 2048)
    authored = {}
    for kind in KINDS[1:]:
        candidates = sorted(folder.glob(f"skin_{kind}.png"))
        if kind == "ao":
            candidates += sorted(folder.glob("ambient occlusion.png"))
        if candidates:
            candidate = open_image(candidates[0])
            check_aspect(source, candidate)
            mode = "RGB" if kind in ("normal", "emissive") else "L"
            authored[kind] = candidate.convert(mode)
    height_source = fit(authored["height"], 2048) if "height" in authored else None
    materials = material_maps(geometry, height_source)
    materials.update(authored)
    material_cache = stage / "_maps"
    for tier in TIERS:
        (material_cache / str(tier)).mkdir(parents=True)
        for kind, texture in materials.items():
            fit(texture, tier, source.size).save(material_cache / str(tier) / f"{kind}.png")
    for slot, path in imports.items():
        progress(f"{folder.name} · exporting {slot}")
        image = open_image(path)
        check_aspect(source, image)
        generated_alpha = image.getchannel("A")

        def finish_albedo(texture, tier):
            rgb = fit(texture.convert("RGB"), tier, source.size)
            if opaque_source:
                # Reuse the original RGB wherever the generated edit is transparent.
                # This also prevents 4K upscaler bleed from filling those gaps.
                return Image.composite(rgb, fit(source_rgb, tier), fit(generated_alpha, tier, source.size))
            rgb.putalpha(fit(source_alpha, tier))
            return rgb

        master = finish_albedo(fit(image, 2048, source.size), 2048)
        master.save(stage / f"{slot}.png")
        if gpu and max(image.size) < 4096:
            # Keep every pixel from the approved atlas up to the 2K working size.
            upscale_input = finish_albedo(image, min(2048, max(image.size)))
            high = gpu_upscale(upscale_input, gpu, weight)
            check_aspect(source, high)
            high = finish_albedo(high, 4096)
        elif max(image.size) >= 4096:
            high = finish_albedo(image, 4096)
        else:
            high = fit(master, 4096, source.size)
        for tier in TIERS:
            relative = Path("skins") / slot / str(tier)
            destination = stage / relative
            destination.mkdir(parents=True)
            albedo = high if tier == 4096 else fit(master, tier, source.size)
            if not opaque_source:
                albedo.putalpha(fit(source_alpha, tier))
            albedo.save(destination / "albedo.png")
            manifest.extend(("", f'[skins.{slot}.maps."{tier}"]'))
            for kind in KINDS:
                if kind != "albedo":
                    shutil.copyfile(material_cache / str(tier) / f"{kind}.png", destination / f"{kind}.png")
                manifest.append(f'{kind} = "{(relative / (kind + ".png")).as_posix()}"')
    (stage / "model.toml").write_text("\n".join(manifest) + "\n", encoding="utf-8")


def apply_ship(root, ship, imports, gpu, weight, progress, *, prepared=None):
    folder = root / str(ship)
    original = original_for(root, ship)
    if original is None:
        raise ValueError(f"Ship {ship} has no source skin.")
    scope = WORKSHOP / folder_key(root)
    saved = scope / "originals" / str(ship) / "skin.png"
    saved.parent.mkdir(parents=True, exist_ok=True)
    # Keep the stage and rollback moves on the asset volume.
    with tempfile.TemporaryDirectory(prefix=".ship-remaster-", dir=root) as temporary:
        stage = prepared if prepared is not None else Path(temporary) / "export"
        if prepared is None:
            write_ship(stage, folder, original, imports, gpu, weight, progress)
        if not saved.exists():
            shutil.copyfile(original, saved)
        backups = scope / "backups" / str(ship)
        backups.mkdir(parents=True, exist_ok=True)
        backup = Path(tempfile.mkdtemp(prefix=time.strftime("%Y%m%d-%H%M%S-"), dir=backups))
        moved = []
        installed = []
        try:
            existing = []
            for path in legacy_paths(folder):
                if path.is_dir():
                    existing.extend(child for child in path.rglob("*") if child.is_file())
                else:
                    existing.append(path)
            for path in existing:
                target = backup / path.relative_to(folder)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(path, target)
                rollback = Path(temporary) / "rollback" / path.relative_to(folder)
                rollback.parent.mkdir(parents=True, exist_ok=True)
                path.rename(rollback)
                moved.append((path, rollback))
            output = [stage / f"{slot}.png" for slot in imports]
            for slot in imports:
                output.extend(path for path in (stage / "skins" / slot).rglob("*.png") if path.is_file())
            output.append(stage / "model.toml")
            for path in output:
                target = folder / path.relative_to(stage)
                target.parent.mkdir(parents=True, exist_ok=True)
                path.rename(target)
                installed.append((path, target))
        except BaseException:
            for path, target in reversed(installed):
                target.rename(path)
            for path, rollback in reversed(moved):
                rollback.rename(path)
            raise
    return backup


def save_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(value, indent=2), encoding="utf-8")
    temporary.replace(path)
