# Game art source

`assets/` is the editable source for the textures, models and sounds the game
uses. Debug builds read these files directly. FFED3D references keep their
original lookup names, with project cabins and numbered textures resolved
from their own subfolders. Release packaging writes them to
`asset.bin` beside the game with `ffe-tools pack-assets`; Markdown and local
working folders are left out.

`assets/new/` is an intake and processing folder only. The game and release
packer never read from it. When an item there is used, copy or export the finished
asset into its runtime folder under `assets/` and keep the source in `new/` for
processing. For example, station textures live in `Interiors/`, the replacement
alert sound lives in `Sounds/alerts/`, and the current dashboard image lives in
`Dashboard/glass/`.

`assets/ffed3d/<model-number>/` is the ship layout described in the
[model and texture layout](../README.md#model-and-texture-layout). The
packer includes the authored maps declared in `model.toml` and local X meshes
without an identical original in the FFED3D installation. The installation
supplies its own unchanged meshes. Other directories under
`assets/ffed3d/`, such as `Textures/`, retain the legacy reference-overlay
behavior and are compared with the sibling FFED3D installation.

| Folder | What | Made by |
|---|---|---|
| `Dashboard/glass` | The current glass dashboard console and controls | `tools/bake-dashboard.py` |
| `Sounds/weapons` | Modern's pulse, beam and ECM sounds, converted from MP3 to mono 16-bit WAV at 22,050 Hz | David Dumais Audio, chosen by the owner |
| `Sounds/interface` | Modern's button, selection and new-message clicks, converted from MP3 to mono WAV | SoundShelf Studio, chosen by the owner |
| `Sounds/docking` | Modern's docking and landing power-down, converted from MP3 to mono WAV | a Freesound community upload, chosen by the owner |
| `Sounds/undercarriage` | Modern's gear up and gear down, converted from MP3 to mono WAV | made by the owner, mixed from free sounds and the owner's recordings |
| `Cities/buildings` | Settlement modules and shared facade maps | Source-detail OBJ and a kit manifest |
| `Props` | Vehicles, street furniture, dwellings and settlement freight | Per-model OBJ and TOML, with optional `lod/low.obj` and shared source maps |
| `Cargo` | Station containers, doors, vents and interior fittings | Per-model OBJ, TOML and material maps |
| `ffed3d` | Numbered ship slots and skins | Original FFED3D X meshes and tiered skin maps |
| `Interiors/fixtures`, `Interiors/materials` | Station fixtures and paired surface maps | `tools/bake-interiors.py` and the owner |
| `Materials` | Ground, snow, rock and metal surfaces | CC0, see its README |
| `Scenery` | Trees, bushes and rocks | Original X mesh per manifest, with shared atlases in `Scenery/textures` |
| `Textures/cabins`, `Textures/ffed3d`, `Textures/interface` | Cabin backdrops, numbered overrides and targeting icons | the owner |

The game-ready files in `Dashboard/`, `Interiors/`, `Sounds/` and `Textures/`
are the files to edit and ship. Local FFED3D references in `ffed3d/` are
handled separately as described above. Old model folders and baked atlas images are archived under
`assets/new/legacy-layout/`. Check that a licence allows publishing each
project asset before adding it (`docs/THIRD_PARTY.md`).
