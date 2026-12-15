# Station interiors art

The Modern station enhancement reads the PNGs in this folder as overrides.
Replace a PNG and restart the game to see it. Removing an override restores
the built-in artwork.

| Path | Surface |
|---|---|
| `fixtures/door.png` | Painted door leaves meeting along the middle row |
| `fixtures/hazard.png` | Yellow and black warning stripes |
| `fixtures/lamp.png` | Lamp lens |
| `materials/plate/` | Walls |
| `materials/deck/` | Floors and landing pad |
| `materials/steel/` | Pipes and rails |
| `materials/cast/` | Ribs and frames |
| `materials/paint/` | Wall panels and freight paint |

Each material has `colour.png` and `surface.png`. The colour is tinted by the
station theme. Mid grey (140, 140, 140) preserves the theme colour. The surface
map stores relief in red and green and roughness in blue. A value of 128 gives
flat relief. Keep the edges tileable.

`tools/bake-interiors.py` writes these material pairs from the ambientCG CC0
sets MetalPlates006, DiamondPlate008A, Metal009 and Metal027.
Station containers, purchased doors, vents and other model fittings are in
[Cargo](../Cargo/). Superseded texture pairs are in
`assets/new/legacy-layout/Interiors/`.
