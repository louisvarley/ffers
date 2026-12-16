# Editable game art

`assets/` is the source folder for the textures, models and sounds the game uses.
The game reads it directly in debug builds. Editable cabins live in
`Textures/cabins/`, numbered texture overrides in `Textures/ffed3d/`, and
numbered models and skins in `ffed3d/<number>/`. The
[asset layout](../../assets/README.md) lists the runtime folders.

Project art in the main `assets/` tree takes precedence over reference copies.
For an FFED3D texture being redrawn, copy it to the matching path under
`assets/ffed3d/` and edit that copy. Debug uses it when no project file at the
same path exists in `assets/`. If one does exist, edit that project file because
it takes precedence. The release packer compares reference copies with the
sibling `ffed3d/` install, omits byte-identical copies, and includes changed
files at their FFED3D paths unless a project file already supplies that path.
If reference copies exist but the sibling install is missing, packaging stops
rather than risking shipping unchanged FFED3D files. The local reference folder
is ignored by Git.

Release builds bundle curated game assets into `asset.bin`; they do not read the
source folders at run time. Local working inputs in `assets/new/`,
`assets/upscaled/`, `assets/found_assets/` and saved dashboard variants are not
bundled.

| Folder | Replaces | Read by |
|---|---|---|
| `assets/Interiors/` | enhancement-27's door, surfaces, stripes and lamp lens | `station_interiors/art.rs` |
| `assets/Dashboard/glass/` | the glass dashboard's still console and key glyphs | `glass_dash.rs` (`Art`) |
| `assets/Dashboard/console/` | FFED3D's `Textures/panelicons` sheets | `art_source.rs` (path alias) |

The first two are written out from the game's own art, keeping any file already there:

```powershell
$env:FFE_EXPORT_DIR="assets"; cargo test --release -p ffe-rs --lib export_editable_art -- --ignored --nocapture
```

The glass console that ships is `assets/Dashboard/glass/console-flight.png`;
`console-pages.png` is optional. Export a repaint to `assets`
(`FFE_EXPORT_DIR=assets`), then review the changed file.

The `console` sheets are copies of files FFED3D or the owner supplied. Keep
unchanged FFED3D copies under `assets/ffed3d/`; do not commit them. Interior pictures are used up to 2048 a
side; every surface but the door is held at the size of the largest. The glass
dashboard's moving parts (radar, gauges, lever, scan screen, text) stay in code.

A copy of every interior picture in use, the bought models' included, is written
(never over a file) by this, with full paths in both variables:

```powershell
$env:FFE_ART_ROOT="$PWD"; $env:FFE_EXPORT_DIR="$PWD\assets\new\interiors"; cargo test --release -p ffe-rs --lib export_interior_textures -- --ignored --nocapture
```

## ambientCG interior surfaces

`python -I tools/bake-interiors.py FOLDER` turns four ambientCG 1K PNG zips (CC0:
MetalPlates006, DiamondPlate008A, Metal009, Metal027) into the ten surface files of
`assets/Interiors/materials/<name>/` as `colour.png` and `surface.png`.
The release packer reads the same files.
