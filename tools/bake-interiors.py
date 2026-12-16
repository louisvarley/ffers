#!/usr/bin/env python3
"""Make the station interiors' surfaces from ambientCG's CC0 material downloads.

    python -I tools/bake-interiors.py FOLDER_WITH_THE_ZIPS [OUT_FOLDER]

Reads the 1K PNG zips named below and writes the colour and surface pairs the game
looks for in `assets/Interiors/materials` (the default OUT_FOLDER).
Delete a written file to get the game's own picture back. Needs numpy and Pillow.
"""

import io
import pathlib
import sys
import zipfile

import numpy as np
from PIL import Image

SIZE = 512
# The grey that leaves a theme's colour as it is.
MIDDLE = 140.0

# name: (ambientCG material, colour contrast, relief strength, mean roughness,
# polish: how much brighter the glossier parts are, which is what makes tread show,
# part: 2 takes a quarter of the source, so its pattern comes out twice the size).
# The roughness means are those of the game's own surfaces, so the lamps keep
# their balance.
SURFACES = {
    "plate": ("MetalPlates006", 1.0, 0.8, 0.50, 0.0, 1),
    "deck": ("DiamondPlate008A", 1.6, 1.7, 0.50, 2.0, 2),
    "steel": ("Metal009", 2.0, 1.0, 0.34, 0.0, 1),
    "cast": ("Metal027", 0.8, 1.0, 0.65, 0.0, 1),
    "paint": ("Metal027", 0.45, 0.6, 0.42, 0.0, 1),
}


def without_blotches(values):
    """Take out the broad light and dark, which would not meet at a crop's edges."""
    down = np.fft.fftfreq(values.shape[0])[:, None]
    across = np.fft.fftfreq(values.shape[1])[None, :]
    low = np.exp(-(across**2 + down**2) * (2 * np.pi * 60) ** 2 / 2)
    return values - np.real(np.fft.ifft2(np.fft.fft2(values) * low)) + values.mean()


def read(folder, material, kind, mode, part):
    with zipfile.ZipFile(folder / f"{material}_1K-PNG.zip") as archive:
        data = archive.read(f"{material}_1K-PNG_{kind}.png")
    image = Image.open(io.BytesIO(data)).convert(mode)
    if part > 1:
        # A whole number of the pattern's repeats, so the crop still tiles.
        if kind != "NormalDX":
            flat = without_blotches(np.asarray(image, np.float64))
            image = Image.fromarray(byte(flat))
        image = image.crop((0, 0, image.width // part, image.height // part))
    return np.asarray(image.resize((SIZE, SIZE), Image.Resampling.BOX), np.float64)


def byte(values):
    return np.clip(np.round(values), 0, 255).astype(np.uint8)


def bake(folder, material, contrast, relief, roughness, polish, part):
    grey = read(folder, material, "Color", "L", part)
    gloss = read(folder, material, "Roughness", "L", part) / 255.0
    shade = 1.0 + (grey / grey.mean() - 1.0) * contrast + (gloss.mean() - gloss) * polish
    colour = byte(shade * MIDDLE)

    # DirectX normals, as the game wants them: green points down the picture.
    normal = read(folder, material, "NormalDX", "RGB", part) / 127.5 - 1.0
    normal /= np.linalg.norm(normal, axis=2, keepdims=True)
    lean = np.clip(normal[..., :2] * relief, -1.0, 1.0)

    rough = np.clip(gloss - gloss.mean() + roughness, 0.08, 1.0)

    surface = np.dstack(
        [byte(lean[..., 0] * 127 + 128), byte(lean[..., 1] * 127 + 128), byte(rough * 255)]
    )
    return Image.fromarray(np.dstack([colour] * 3), "RGB"), Image.fromarray(surface, "RGB")


def main(arguments):
    if not 1 <= len(arguments) <= 2:
        raise SystemExit(__doc__)
    folder = pathlib.Path(arguments[0])
    root = pathlib.Path(__file__).resolve().parent.parent
    out = pathlib.Path(arguments[1]) if len(arguments) == 2 else root / "assets" / "Interiors" / "materials"
    out.mkdir(parents=True, exist_ok=True)
    for name, settings in SURFACES.items():
        colour, surface = bake(folder, *settings)
        material = out / name
        material.mkdir(exist_ok=True)
        colour.save(material / "colour.png", optimize=True)
        surface.save(material / "surface.png", optimize=True)
        print(f"{name}: {settings[0]}")


if __name__ == "__main__":
    main(sys.argv[1:])
