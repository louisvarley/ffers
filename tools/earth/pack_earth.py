#!/usr/bin/env python3
"""Pack the real Earth's land mask and land heights into crates/ffe-core/assets/earth.bin.

Run with `python -I tools/earth/pack_earth.py LAND_ZIP TILE_DIR OUT [PREVIEW_DIR]`:

  LAND_ZIP  Natural Earth `ne_50m_land.zip` (public domain, naturalearthdata.com).
  TILE_DIR  the 256 Terrarium tiles of zoom 4, named `X_Y.png`, from
            https://s3.amazonaws.com/elevation-tiles-prod/terrarium/4/X/Y.png
            (Mapzen/AWS Terrain Tiles: SRTM, GEBCO, ETOPO1 and others; see
            docs/DATA_SOURCES.md for the attributions).
  OUT       the packed file.

File layout (little endian), read by `ffe_core::earth`:

  "EAR1"
  u16 mask_width, u16 mask_height, u16 height_width, u16 height_height
  u32 mask_bytes, then the land mask by rows from the north: each row is the
      lengths of its alternating runs, sea first, as LEB128 varints, until the
      row's width is covered
  u32 height_bytes, then the land heights by rows from the north, one byte per
      sample: 0 is sea, 1..=255 is `round(sqrt(metres) * 255 / sqrt(8900))`
      (land is at least 1). A 0 byte is followed by a varint count of zeros.

Both grids are equirectangular: column `c` is longitude `(c + 0.5) / width * 360
- 180`, row `r` is latitude `90 - (r + 0.5) / height * 180`.
"""
import io
import math
import struct
import sys
import zipfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

MASK_W, MASK_H = 4096, 2048
HEIGHT_W, HEIGHT_H = 2048, 1024
TOP = 8900.0


def read_polygons(zpath):
    zf = zipfile.ZipFile(zpath)
    name = next(n for n in zf.namelist() if n.endswith(".shp"))
    data = zf.read(name)
    pos = 100
    rings = []
    while pos < len(data):
        _, words = struct.unpack(">ii", data[pos : pos + 8])
        body = data[pos + 8 : pos + 8 + words * 2]
        pos += 8 + words * 2
        kind = struct.unpack("<i", body[:4])[0]
        if kind == 0:
            continue
        assert kind == 5, kind
        parts, points = struct.unpack("<ii", body[36:44])
        starts = list(struct.unpack(f"<{parts}i", body[44 : 44 + 4 * parts])) + [points]
        xy = np.frombuffer(body, "<f8", points * 2, 44 + 4 * parts).reshape(points, 2)
        for a, b in zip(starts, starts[1:]):
            rings.append(xy[a:b])
    return rings


def land_mask(rings):
    mask = np.zeros((MASK_H, MASK_W), dtype=bool)
    for ring in rings:
        pix = [
            ((lon + 180.0) / 360.0 * MASK_W - 0.5, (90.0 - lat) / 180.0 * MASK_H - 0.5)
            for lon, lat in ring
        ]
        image = Image.new("1", (MASK_W, MASK_H), 0)
        ImageDraw.Draw(image).polygon(pix, fill=1, outline=1)
        mask ^= np.array(image, dtype=bool)  # even-odd: holes (the Caspian) cut out
    return mask


def tiles(tile_dir):
    side = 16 * 256
    full = np.zeros((side, side), dtype=np.float32)
    for x in range(16):
        for y in range(16):
            rgb = np.array(Image.open(Path(tile_dir) / f"{x}_{y}.png").convert("RGB"), dtype=np.float32)
            full[y * 256 : (y + 1) * 256, x * 256 : (x + 1) * 256] = (
                rgb[..., 0] * 256.0 + rgb[..., 1] + rgb[..., 2] / 256.0 - 32768.0
            )
    return full


def sample_heights(full):
    """Bilinear samples of the mercator tiles at the equirectangular centres."""
    side = full.shape[0]
    lon = (np.arange(HEIGHT_W) + 0.5) / HEIGHT_W * 360.0 - 180.0
    lat = 90.0 - (np.arange(HEIGHT_H) + 0.5) / HEIGHT_H * 180.0
    lat_c = np.clip(lat, -85.0511, 85.0511)
    x = (lon + 180.0) / 360.0 * side - 0.5
    y = (1.0 - np.log(np.tan(np.radians(lat_c)) + 1.0 / np.cos(np.radians(lat_c))) / math.pi) / 2.0 * side - 0.5
    x0 = np.clip(np.floor(x).astype(int), 0, side - 2)
    y0 = np.clip(np.floor(y).astype(int), 0, side - 2)
    fx = np.clip(x - x0, 0, 1)[None, :]
    fy = np.clip(y - y0, 0, 1)[:, None]
    a = full[np.ix_(y0, x0)]
    b = full[np.ix_(y0, x0 + 1)]
    c = full[np.ix_(y0 + 1, x0)]
    d = full[np.ix_(y0 + 1, x0 + 1)]
    return (a * (1 - fx) + b * fx) * (1 - fy) + (c * (1 - fx) + d * fx) * fy


def varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def pack_mask(mask):
    out = bytearray()
    for row in mask:
        change = np.flatnonzero(np.diff(row.astype(np.int8))) + 1
        edges = [0, *change.tolist(), MASK_W]
        runs = [b - a for a, b in zip(edges, edges[1:])]
        if row[0]:  # rows begin with a sea run, which may be empty
            runs.insert(0, 0)
        for run in runs:
            out += varint(run)
    return bytes(out)


def pack_heights(q):
    out = bytearray()
    for row in q:
        zeros = 0
        for value in row.tolist():
            if value == 0:
                zeros += 1
                continue
            if zeros:
                out += b"\x00" + varint(zeros)
                zeros = 0
            out.append(value)
        if zeros:
            out += b"\x00" + varint(zeros)
    return bytes(out)


def main():
    land_zip, tile_dir, out = sys.argv[1:4]
    preview = Path(sys.argv[4]) if len(sys.argv) > 4 else None
    mask = land_mask(read_polygons(land_zip))
    metres = sample_heights(tiles(tile_dir))
    # Land of the half-size grid: any of its four mask cells is land.
    small = mask.reshape(HEIGHT_H, 2, HEIGHT_W, 2).any(axis=(1, 3))
    # South of the tiles' reach (the pole cap) is the ice sheet's plateau.
    metres[-3:, :] = np.maximum(metres[-3:, :], 2800.0)
    q = np.where(small, np.clip(np.rint(np.sqrt(np.maximum(metres, 1.0)) * 255.0 / math.sqrt(TOP)), 1, 255), 0).astype(np.uint8)
    mask_bytes = pack_mask(mask)
    height_bytes = pack_heights(q)
    with open(out, "wb") as f:
        f.write(b"EAR1")
        f.write(struct.pack("<4H", MASK_W, MASK_H, HEIGHT_W, HEIGHT_H))
        f.write(struct.pack("<I", len(mask_bytes)) + mask_bytes)
        f.write(struct.pack("<I", len(height_bytes)) + height_bytes)
    print(f"land {mask.mean() * 100:.1f}% of the grid; mask {len(mask_bytes)} B, heights {len(height_bytes)} B")
    if preview:
        preview.mkdir(parents=True, exist_ok=True)
        Image.fromarray((mask * 255).astype(np.uint8)).resize((2048, 1024)).save(preview / "mask.png")
        shade = np.where(small, (q.astype(np.float32) / 255.0) ** 1.0 * 255.0, 0).astype(np.uint8)
        Image.fromarray(shade).save(preview / "heights.png")


if __name__ == "__main__":
    main()
