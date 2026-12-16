#!/usr/bin/env python3
"""Search, preview and download free 3D models and textures.

Sources: Sketchfab (models, API key), Poly Haven (models and textures, CC0) and
ambientCG (textures, CC0). Standard library only; Pillow is used only to build
contact sheets when it is installed.

Keys are read from the git-ignored `.env` at the repo root (or the environment).
Raw downloads and preview images are written OUTSIDE the repository, to
`../ffers-art-source/`, as CLAUDE.md requires. Each download gets a `meta.json`
with the author, licence and source URL, so credit can be kept.

Examples:
    python tools/asset-fetch/fetch.py search "brick wall" --kind texture --sheet
    python tools/asset-fetch/fetch.py search "spaceship" --kind model --source sketchfab --license cc0 by
    python tools/asset-fetch/fetch.py download polyhaven brick_wall_001 --resolution 2k
    python tools/asset-fetch/fetch.py download sketchfab <32-hex-uid>
"""

from __future__ import annotations

import argparse
import datetime as dt
import io
import json
import os
import re
import shutil
import sys
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from dataclasses import asdict, dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ART_SOURCE = ROOT.parent / "ffers-art-source"
PREVIEWS = ART_SOURCE / "previews"
USER_AGENT = "ffers-asset-fetch/1.0"
# Licences accepted without an override. NC and ND terms would block shipping derived art.
ALLOWED_LICENSES = ("cc0", "by")
SOURCES = ("sketchfab", "polyhaven", "ambientcg")
MAX_COUNT = 24


@dataclass
class Hit:
    source: str
    id: str
    kind: str  # "model" or "texture"
    name: str
    author: str
    licence: str
    url: str
    thumb: str | None = None
    extra: dict = field(default_factory=dict)


# ---------------------------------------------------------------- configuration

def load_env(path: Path) -> dict[str, str]:
    values: dict[str, str] = {}
    if not path.is_file():
        return values
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        values[key.strip()] = value.strip().strip('"').strip("'")
    return values


def setting(name: str) -> str | None:
    return os.environ.get(name) or load_env(ROOT / ".env").get(name)


# ---------------------------------------------------------------- HTTP helpers

def get_bytes(url: str, headers: dict[str, str] | None = None, timeout: int = 120) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, **(headers or {})})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        raise SystemExit(f"HTTP {error.code} from {url.split('?')[0]}")


def get_json(url: str, headers: dict[str, str] | None = None):
    return json.loads(get_bytes(url, {"Accept": "application/json", **(headers or {})}).decode("utf-8"))


def save_url(url: str, destination: Path, headers: dict[str, str] | None = None) -> None:
    destination.parent.mkdir(parents=True, exist_ok=True)
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, **(headers or {})})
    with urllib.request.urlopen(req, timeout=600) as response, destination.open("wb") as out:
        while chunk := response.read(1 << 20):
            out.write(chunk)


def safe_extract(archive: Path, target: Path) -> None:
    root = target.resolve()
    with zipfile.ZipFile(archive) as zf:
        for member in zf.infolist():
            if not str((target / member.filename).resolve()).startswith(str(root)):
                raise SystemExit(f"Unsafe path in archive: {member.filename}")
        zf.extractall(target)


# ---------------------------------------------------------------- Sketchfab

SKETCHFAB_API = "https://api.sketchfab.com/v3"


def sketchfab_auth() -> dict[str, str]:
    key = setting("SKETCHFAB_TOKEN")
    if not key:
        raise SystemExit("Set SKETCHFAB_TOKEN in the repo's .env file.")
    return {"Authorization": f"Token {key}"}


def sketchfab_licence(info: dict) -> str:
    license_info = info.get("license") or {}
    label = (license_info.get("label") or license_info.get("slug") or "").lower()
    if not label:
        return ""
    if label.startswith("cc0") or "public domain" in label:
        return "cc0"
    if not label.startswith("cc") and "by" not in label:
        return label
    parts = ["by"]
    for word, tag in (("noncommercial", "nc"), ("noderivatives", "nd"), ("sharealike", "sa")):
        if word in label:
            parts.append(tag)
    return "-".join(parts)


def sketchfab_thumb(model: dict) -> str | None:
    images = (model.get("thumbnails") or {}).get("images") or []
    sized = sorted((img for img in images if img.get("url")), key=lambda img: img.get("width", 0))
    for img in sized:
        if img.get("width", 0) >= 200:
            return img["url"]
    return sized[-1]["url"] if sized else None


def sketchfab_search(query: str, count: int, licences: tuple[str, ...]) -> list[Hit]:
    params = {"type": "models", "q": query, "downloadable": "true",
              "count": str(count), "sort_by": "-likeCount"}
    if licences:
        params["licenses"] = ",".join(licences)
    data = get_json(f"{SKETCHFAB_API}/search?{urllib.parse.urlencode(params)}", sketchfab_auth())
    hits = []
    for model in data.get("results", []):
        hits.append(Hit(
            source="sketchfab", id=model["uid"], kind="model",
            name=model.get("name", ""), author=(model.get("user") or {}).get("username", ""),
            licence=sketchfab_licence(model),
            url=f"https://sketchfab.com/3d-models/{model['uid']}",
            thumb=sketchfab_thumb(model),
            extra={"faces": model.get("faceCount")},
        ))
    return hits


def sketchfab_download(uid: str, target: Path, licences: tuple[str, ...], force: bool) -> dict:
    info = get_json(f"{SKETCHFAB_API}/models/{uid}", sketchfab_auth())
    if not info.get("isDownloadable"):
        raise SystemExit(f"{uid}: the author has not made it downloadable.")
    if sketchfab_licence(info) not in licences and not force:
        raise SystemExit(f"{uid}: licence '{sketchfab_licence(info) or 'unknown'}' is not in "
                         f"{list(licences)}. Nothing was downloaded; use --force to override.")
    link = get_json(f"{SKETCHFAB_API}/models/{uid}/download", sketchfab_auth())
    archive = (link.get("gltf") or link.get("source") or {}).get("url")
    if not archive:
        raise SystemExit(f"{uid}: no download link returned.")
    zip_path = target / "download.zip"
    save_url(archive, zip_path)
    safe_extract(zip_path, target)
    zip_path.unlink()
    user = info.get("user") or {}
    username = user.get("username") or ""
    return {"name": info.get("name"), "author": user.get("displayName") or username,
            "author_url": f"https://sketchfab.com/{username}" if username else "",
            "licence": sketchfab_licence(info), "url": f"https://sketchfab.com/3d-models/{uid}"}


# ---------------------------------------------------------------- Poly Haven

POLYHAVEN_API = "https://api.polyhaven.com"
POLYHAVEN_MAPS = ("Diffuse", "nor_gl", "Rough", "AO", "Displacement", "arm")


def polyhaven_search(query: str, count: int, kind: str) -> list[Hit]:
    listing = get_json(f"{POLYHAVEN_API}/assets?t={kind}s")
    words = [w for w in re.split(r"\W+", query.lower()) if w]
    hits = []
    for asset_id, asset in listing.items():
        haystack = " ".join([asset_id, asset.get("name", ""), *asset.get("tags", []),
                             *asset.get("categories", [])]).lower()
        if words and not all(w in haystack for w in words):
            continue
        hits.append(Hit(
            source="polyhaven", id=asset_id, kind=kind, name=asset.get("name", asset_id),
            author=", ".join(asset.get("authors", {}).keys()), licence="cc0",
            url=f"https://polyhaven.com/a/{asset_id}", thumb=asset.get("thumbnail_url"),
            extra={"max_resolution": asset.get("max_resolution")},
        ))
    hits.sort(key=lambda h: -listing[h.id].get("download_count", 0))
    return hits[:count]


POLYHAVEN_TYPES = {0: "hdri", 1: "texture", 2: "model"}


def polyhaven_download(asset_id: str, target: Path, resolution: str, fmt: str) -> dict:
    info = get_json(f"{POLYHAVEN_API}/info/{asset_id}")
    kind = POLYHAVEN_TYPES.get(info.get("type"))
    if kind == "hdri":
        raise SystemExit(f"{asset_id}: HDRIs are not downloaded by this tool.")
    files = get_json(f"{POLYHAVEN_API}/files/{asset_id}")
    if kind == "model":
        main = files["gltf"][resolution]["gltf"]
        save_url(main["url"], target / f"{asset_id}.gltf")
        for rel, item in (main.get("include") or {}).items():
            save_url(item["url"], target / rel)
    else:
        for name in POLYHAVEN_MAPS:
            if name not in files:
                continue
            entry = files[name].get(resolution, {}).get(fmt)
            if entry:
                save_url(entry["url"], target / f"{name}_{resolution}.{fmt}")
    return {"name": info.get("name", asset_id), "author": ", ".join(info.get("authors", {})),
            "licence": "cc0", "url": f"https://polyhaven.com/a/{asset_id}"}


# ---------------------------------------------------------------- ambientCG

AMBIENTCG_API = "https://ambientcg.com/api/v2/full_json"


def ambientcg_search(query: str, count: int) -> list[Hit]:
    params = {"type": "Material", "q": query, "limit": str(count), "include": "previewData"}
    data = get_json(f"{AMBIENTCG_API}?{urllib.parse.urlencode(params)}")
    hits = []
    for asset in data.get("foundAssets", []):
        preview = asset.get("previewImage") or {}
        thumb = preview.get("256-PNG") or preview.get("128-PNG") or preview.get("64-PNG")
        hits.append(Hit(
            source="ambientcg", id=asset["assetId"], kind="texture",
            name=asset.get("displayName", asset["assetId"]), author="ambientCG",
            licence="cc0", url=f"https://ambientcg.com/view?id={asset['assetId']}", thumb=thumb,
        ))
    return hits


def ambientcg_download(asset_id: str, target: Path, resolution: str, fmt: str) -> dict:
    params = {"type": "Material", "id": asset_id, "include": "downloadData"}
    data = get_json(f"{AMBIENTCG_API}?{urllib.parse.urlencode(params)}")
    match = next((a for a in data.get("foundAssets", []) if a["assetId"] == asset_id), None)
    if match is None:
        raise SystemExit(f"{asset_id}: not found on ambientCG.")
    wanted = f"{resolution}-{fmt}".upper()
    downloads = match["downloadFolders"]["default"]["downloadFiletypeCategories"]["zip"]["downloads"]
    link = next((d for d in downloads if d.get("attribute") == wanted), None)
    if link is None:
        raise SystemExit(f"{asset_id}: no {wanted} download.")
    zip_path = target / link["fileName"]
    save_url(link["downloadLink"], zip_path)
    safe_extract(zip_path, target)
    zip_path.unlink()
    return {"name": match.get("displayName", asset_id), "author": "ambientCG", "licence": "cc0",
            "url": f"https://ambientcg.com/view?id={asset_id}"}


# ---------------------------------------------------------------- commands

def run_search(args: argparse.Namespace) -> None:
    count = min(max(args.count, 1), MAX_COUNT)
    sources = SOURCES if args.source == "all" else (args.source,)
    licences = tuple(args.license or ())
    hits: list[Hit] = []
    for source in sources:
        if source == "sketchfab" and args.kind in ("model", "any"):
            hits += sketchfab_search(args.query, count, licences)
        elif source == "polyhaven" and args.kind in ("model", "texture", "any"):
            for kind in (("model", "texture") if args.kind == "any" else (args.kind,)):
                hits += polyhaven_search(args.query, count, kind)
        elif source == "ambientcg" and args.kind in ("texture", "any"):
            hits += ambientcg_search(args.query, count)
    hits = [h for h in hits if not licences or h.licence in licences]
    if not hits:
        print("No matches. Try other words, another --kind, or --license without a filter.")
        return
    for index, hit in enumerate(hits, 1):
        print(f"[{index}] {hit.source}:{hit.id}  {hit.kind:7} {hit.licence or '?':8} "
              f"{hit.name!r} by {hit.author or '?'}")
        print(f"     {hit.url}")
    if args.sheet:
        sheet = contact_sheet(hits)
        if sheet:
            print(f"\nContact sheet (numbers match the list above): {sheet}")
    if args.json:
        print(json.dumps([asdict(h) for h in hits], indent=2))


def fetch_thumb(hit: Hit) -> Path | None:
    if not hit.thumb:
        return None
    suffix = Path(urllib.parse.urlsplit(hit.thumb).path).suffix or ".jpg"
    path = PREVIEWS / hit.source / f"{hit.id}{suffix}"
    if not path.exists():
        try:
            save_url(hit.thumb, path)
        except (SystemExit, urllib.error.URLError, OSError):
            return None
    return path


def contact_sheet(hits: list[Hit], cell: int = 256) -> Path | None:
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        print("Pillow is not installed; contact sheet skipped (individual previews are in "
              f"{PREVIEWS}).")
        return None
    cols = min(4, len(hits))
    rows = (len(hits) + cols - 1) // cols
    sheet = Image.new("RGB", (cols * cell, rows * (cell + 24)), (24, 24, 24))
    draw = ImageDraw.Draw(sheet)
    for index, hit in enumerate(hits):
        x, y = (index % cols) * cell, (index // cols) * (cell + 24)
        path = fetch_thumb(hit)
        if path:
            try:
                with Image.open(path) as image:
                    image = image.convert("RGB")
                    image.thumbnail((cell, cell))
                    sheet.paste(image, (x + (cell - image.width) // 2, y + (cell - image.height) // 2))
            except OSError:
                pass
        draw.text((x + 4, y + cell + 4), f"[{index + 1}] {hit.name[:34]}", fill=(230, 230, 230))
    out = PREVIEWS / "last-search.png"
    out.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out)
    return out


def run_download(args: argparse.Namespace) -> None:
    if args.source == "sketchfab" and not re.fullmatch(r"[0-9a-f]{32}", args.id):
        raise SystemExit("Sketchfab ids are 32 hex characters.")
    target = ART_SOURCE / args.source / args.id
    if target.exists() and any(target.iterdir()) and not args.force:
        print(f"Already downloaded: {target} (use --force to fetch again)")
        return
    licences = tuple(args.license) if args.license else ALLOWED_LICENSES
    target.mkdir(parents=True, exist_ok=True)
    try:
        if args.source == "sketchfab":
            meta = sketchfab_download(args.id, target, licences, args.force)
        elif args.source == "polyhaven":
            meta = polyhaven_download(args.id, target, args.resolution, args.format)
        else:
            meta = ambientcg_download(args.id, target, args.resolution, args.format)
    except BaseException:
        if not any(target.iterdir()):
            target.rmdir()  # leave no empty folder behind a refused or failed download
        raise
    if meta["licence"] not in licences and not args.force:
        shutil.rmtree(target)
        raise SystemExit(f"Licence '{meta['licence']}' is not in {list(licences)}; files removed.")
    if not meta.get("author") and not args.force:
        shutil.rmtree(target)
        raise SystemExit("The source gave no author name, so the credit cannot be recorded; files removed.")
    meta.setdefault("author_url", "")
    credit = f'"{meta["name"]}" by {meta["author"]} ({meta["licence"].upper()}), {meta["url"]}'
    (target / "meta.json").write_text(json.dumps({
        "source": args.source, "id": args.id, **meta, "credit": credit,
        "retrieved": dt.date.today().isoformat(),
    }, indent=2), encoding="utf-8")
    print(f"Saved {args.source}:{args.id} -> {target}\nCredit: {credit}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)

    s = sub.add_parser("search", help="search one or all sources")
    s.add_argument("query")
    s.add_argument("--kind", choices=("model", "texture", "any"), default="any")
    s.add_argument("--source", choices=("all",) + SOURCES, default="all")
    s.add_argument("--license", nargs="+", metavar="SLUG", help="e.g. cc0 by")
    s.add_argument("--count", type=int, default=12, help=f"results per source (max {MAX_COUNT})")
    s.add_argument("--sheet", action="store_true", help="also build a contact sheet PNG to view")
    s.add_argument("--json", action="store_true", help="print the results as JSON too")
    s.set_defaults(run=run_search)

    d = sub.add_parser("download", help="download one asset by source and id")
    d.add_argument("source", choices=SOURCES)
    d.add_argument("id")
    d.add_argument("--resolution", default="2k", help="textures: 1k, 2k, 4k, 8k (default 2k)")
    d.add_argument("--format", default="jpg", help="textures: jpg or png (default jpg)")
    d.add_argument("--license", nargs="+", metavar="SLUG", help="accepted licences (default cc0 by)")
    d.add_argument("--force", action="store_true", help="re-download, or keep a non-accepted licence")
    d.set_defaults(run=run_download)

    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
