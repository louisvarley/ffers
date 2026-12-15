# ffers

**ffers** is a native Rust reimplementation of **Frontier: First Encounters** (Elite 3, 1995). It
runs on modern Windows, Linux and macOS, and it comes with two engines for one game:

- **Classic** plays and looks like the 1995 original, for purists: 320x200, the original palette,
  font, cockpit and models.
- **Modern** is the same game polished into what it could have been: high-resolution models and
  textures, lit planets with towns and weather, new sound, a glass cockpit and a set of
  quality-of-life features.

Both engines run the same simulation, read the same game files and share saves. You can switch
between them in the launcher at any time.

## From Classic to Classic and Modern

The first ffers releases, up to v0.9.29, had only Classic. That work came first because everything
else depends on it. The game rules are ported from the recovered JJFFE 2.8a7 source and checked
against the running original, and the Classic renderer draws the original's model programs the
way the original did.

From the start the plan was two engines on that one base. Classic stays faithful for people who
want the game as it was. Modern takes the same simulation and gives it the presentation and polish
a 1995 PC could not. The Modern engine uses the models and textures of
[FFED3D-AJ](#ffed3d-and-andy-jones) and draws them with its own renderer, which needs a graphics
card. It is optional: Classic is the default, and Modern downloads its art only when you ask.

### What has changed since the Classic-only builds

- **Modern engine.** FFED3D-AJ's ships, stations and planets, drawn at your screen's resolution and
  aspect ratio, with lighting, shadows, atmosphere and widescreen.
- **Living planets** (Modern). Populated worlds have towns, cities and starport towns laid out
  street by street to suit the system's technology, economy and policing. Airless and icy worlds
  have colonies of linked glass domes. There are farms, mines, solar farms, refinery flares, air
  traffic, street lights and lit windows at night, plus clouds, rain, snow, dust and lightning.
- **Accurate Earth** (both engines). Earth has its real continents and cities.
- **Station interiors** (Modern). The docking bay and lift are built in relief, with their own
  lamps, signs and screens showing adverts at the station's own prices. Launching and docking are
  each one continuous scene through the station's door.
- **Glass cockpit** (Modern). A redrawn dashboard, laser gunsight, velocity markers and a fuel bar
  that counts the fuel in your hold.
- **Elite Dangerous hyperspace.** The drive charges and the ship lines up on its destination, then
  the stars streak past to a countdown and new sounds. A planned route is flown one jump at a time.
- **Enhanced galaxy map.** A flat, readable map with route planning across several jumps, system
  details on hover and mission markers.
- **Living galaxy** (Modern). NPCs have names, jobs and real journeys between systems. Pirates,
  police, bounty hunters and navies act on their own, and you hear their radio chatter.
- **Crew and comms.** Crew hiring and a roster, ship registrations and flight communications.
- **Docking queue** (Modern). A busy station queues your docking request and calls you when a bay
  frees.
- **Holographic videos** (Modern). The CD's videos play as holograms over the station view.
- **New sound** (Modern). New weapon, interface, docking and undercarriage sounds, and ambient
  sound: the cockpit, stations, starports, wind, rain and thunder.
- **Fixes in both engines.** Missiles, the ECM, autopilot braking, several broken missions and more
  (see [Built-in features](#built-in-features)). Every ship refuels itself from the fuel in its hold,
  and every starting location comes with a navigation computer and an autopilot.
- **Launcher.** Picture tiles drawn from your own game files, Classic, Modern and Custom controls,
  the art pack download, the optional shareware download and automatic updates.
- **Intro.** The First Encounters intro, or a built-in Frontier-style flight to Earth.

[docs/DEVIATIONS.md](docs/DEVIATIONS.md) records every way ffers differs from the original and why.

## Download

Get the latest build from the [Releases page](https://github.com/louisvarley/ffers/releases/latest).

| Platform | File | Notes |
|---|---|---|
| Windows 10/11 x64 | `ffers-<tag>-Windows-x64.zip` | Unzip anywhere. Updates itself. |
| Linux x86_64 | `ffers-<tag>-x86_64.AppImage` | `chmod +x` it and run. Sound uses ALSA. |
| macOS | `ffers-<tag>-macOS.zip` | Unsigned: right-click the app, choose Open. Sound uses CoreAudio. |

`SHA256SUMS.txt` on each release lists the checksum of every file.

## What you need

The original game's files. Nothing from the game is in this repository or in any ffers download.
Either:

- **use your own copy.** Put your installed game folder (the one holding `FIRSTENC.EXE`) in a
  folder called `game` beside the launcher. Supported releases are the floppy **English 1.02**
  (the version most players have) and the CD **English 1.01**, whose `DATA` folder also holds the
  game videos. [docs/GAME_FILES.md](docs/GAME_FILES.md) lists the recognised files and checksums. A
  raw BIN/CUE image or a patch installer will not work, so install the game first. Your game
  folder is only ever read, never changed; or
- **let the launcher download the Elite Club shareware.** This is the 1995 game, floppy 1.06. If
  it finds no game files, the launcher offers to download it and packs it into `game.bin` beside
  the launcher. Nothing downloads unless you agree.

For **Modern** you also need the FFED3D-AJ art pack (about 1.05 GB) and a graphics card. The
launcher offers the download and installs only the art files, into `ffed3d` beside the launcher.
It also copies the archive's game videos into `FMVs`, so you get the videos without the CD.

## Run it

- **Windows:** unzip and run `ffelauncher.exe`.
- **Linux:** `chmod +x ffers-<tag>-x86_64.AppImage && ./ffers-<tag>-x86_64.AppImage`.
- **macOS:** open `ffers.app` (the first time: right-click, Open, Open). If macOS says the app is
  damaged, run `xattr -dr com.apple.quarantine ffers.app`.

On the first launch the launcher checks your game files and renders the music into `music.bin`
(about 100 MB, made from the game's own music with a bundled sound bank). This happens once.

## The launcher

The launcher checks your game files, remembers your choices and starts the game.

- **Play:** choose **Classic** or **Modern** and press Play. Each tile is a picture the game draws
  from your own files. Modern is greyed out until the art pack is installed.
- **Settings:**
  - **General:** your game files, the art pack and the videos; where a new game starts; and the
    intro (First Encounters, Frontier or none).
  - **Display:** the game mode, the window, and Classic's rendering (Software, the default, or
    Hardware), video filters and scanlines.
  - **Game options.**
  - **Controls:** Classic, Modern or your own Custom bindings.
- **About:** the verification report, your folders, the last game log and updates.

More detail: [docs/notes/launcher.md](docs/notes/launcher.md).

### Updates

The launcher checks GitHub for a newer release when it opens (you can switch this off in About).
When it finds one, it shows the release notes and the size and asks you. If you agree, it downloads
the package for your system, verifies it against its checksums, replaces the program and restarts.
Every file the release ships is added or replaced. Your game files, saves, recordings, music pack,
art pack and settings are never touched, and a failed update is undone.

- **Windows:** the zip's programs and documents are replaced in place.
- **Linux:** the AppImage file you started is replaced (its folder must be writable).
- **macOS:** `ffers.app` is replaced (its folder must be writable; the old copy is removed at the
  next start). If you started the launcher from a build folder with cargo, or from a package that
  a host launcher such as RecompLauncher manages, it offers the release page instead.

The check sends only the request itself: no identifiers and no game information.

## Controls

Three schemes, chosen in the launcher's Settings > Controls or on the in-game Advanced Options page.
The control scheme is separate from the engine, even though both use the names Classic and Modern.

- **Classic** (default): the original's keys. Hold the right mouse button to steer; Enter and right
  Shift set the speed; A/Z pitch, `,`/`.` yaw and `[`/`]` roll.
- **Modern:** W/S and the arrow keys.
- **Custom:** your own bindings for keyboard, game controller or joystick.

The full key tables are in [docs/CONTROLS.md](docs/CONTROLS.md).

## Built-in features

Each engine comes with its own set of features. **Classic** keeps to the original but includes the
eight fixes marked below. **Modern** includes every feature in the table. In both engines the mouse
wheel scrolls the station lists, Accurate Earth is on (`--accurate-earth off` turns it off), and
several missions the original shipped broken are fixed
([docs/notes/broken-missions.md](docs/notes/broken-missions.md)).

| Category | Feature | In Classic | What it does |
|---|---|---|---|
| Combat | Combat Targeting Computer | | A dashboard button listing every ship within 500 km; click one to target it. The selected ship's readout shows its registration and commander. |
| | NPC relative speed | | The selected ship's readout also shows its speed relative to you. |
| | Edge target indicator | | An arrow at the screen edge points to an off-screen target. |
| | Fixed laser sight | Yes | First-person views draw the laser as a clean line from the bottom of the view to the reticle. |
| | Turrets turn while paused | Yes | Turrets keep tracking their target while time is paused. |
| | Missiles ignore their launcher | Yes | A missile no longer hits the ship that fired it. |
| | Missiles use swept collision | Yes | A fast missile cannot step past a thin target. |
| | ECM stops NN500 missiles | Yes | The ECM stops NN500-series missiles as well as the standard models. |
| | Modern weapon sounds | | New sounds for the pulse lasers, beam lasers and ECM; a beam's sound plays for as long as it fires. |
| Flight | Velocity markers | | The velocity marker shows in every first-person view, with a retrograde marker opposite it to aim at when braking. |
| Autopilot | Route around planets | | Adds a waypoint when the direct path would hit a nearby body. |
| | Brake with retro thrust and gravity | Yes | Approaches no longer overshoot into the ground. |
| | Collision test against every body | | Collisions are tested against every body in range; a starport's pads always come first. |
| Missions | Mission tracker | | Your most urgent contract stays at the top of the flight view (destination, jumps, time left), and every contract's destination is marked on the enhanced galaxy map. |
| | Mission fixes | Yes | Assassination kill credit, hitch-hiker completion, early medals, the hidden Alioth deadline, blocked docking bays, and dialogues under accelerated time. |
| Navigation | Enhanced galaxy map | | A clearer galaxy map with multi-jump route planning, system information, and markers for Sol and your current location. |
| | Elite Dangerous hyperspace | | The drive charges and the ship lines up on its destination, then the stars streak past to a countdown and new sounds. |
| Stations | Station interiors | | The docking bay and lift are built in relief, with lamps, signs and advert screens; launch and docking are one scene through the station door. |
| | Docking queue | | A refused docking request waits with the station and is granted when a bay frees. |
| | Market price guide | | Each price is marked cheap, dear or near the galactic average; point at a commodity to see the average. |
| | Autosave on docking | Yes | Saves to its own Autosave slot each time you dock or land at a starport. |
| | No crew requirement | | Larger ships can launch without their full crew. |
| | Holographic videos | | The CD's videos play as holograms over the station view. |
| Living galaxy | Living galaxy | | Named NPCs with jobs and real journeys between systems, added on top of the original's traffic. |
| | Persistent NPCs | | Each save remembers every NPC in a `.galaxy.json` file beside it. |
| | NPC conflict | | Pirates, police, bounty hunters and navies act on their own; ships flee, dump cargo and remember you. |
| | Radio chatter | | Radio messages about things that actually happened, within radio range. |
| World | Living planets | | Towns, cities, domed colonies, industry, traffic, lights and weather on populated worlds. |
| | Modern ambience | | Ambient sound for the cockpit, stations, starports, wind, rain and thunder. |

The full definitions are in [docs/notes/enhancements.md](docs/notes/enhancements.md).

## Where your files go

| What | Where |
|---|---|
| Saves, launcher and game settings, the last game log | `saves/` |
| Recorded sessions | `recordings/` |
| The rendered music pack | `music.bin` |
| The downloaded shareware game files | `game.bin` |
| The FFED3D-AJ art pack, for Modern | `ffed3d/` |
| The game videos copied from the art pack | `FMVs/` |

On Windows these sit beside the program, and on Linux beside the `.AppImage`. On macOS they sit
beside `ffers.app` if that folder already holds `game` or `saves`, otherwise in
`~/Library/Application Support/ffe-rs`. Delete `music.bin` to have the music rendered again.

## Building from source

You need the [Rust toolchain](https://rustup.rs) (1.85 or later) and your installed game in
`game\`. On Linux also install `libasound2-dev` and `pkg-config`. The programs keep their crate
names: the game is `ffe-rs` and the launcher is `ffe-launcher`.

| How | What it does |
|---|---|
| `launcher.bat` | Builds and opens the launcher (Windows). |
| `play.bat` | Builds the game and starts it on `.\game` (Windows). Errors stay on screen. |
| `tidy.bat` | Frees disk space by deleting cached build output (`-Preview` lists it first, `-Deep` also clears all of `target\`). Never touches your game, saves or music. |
| `cargo build --release --locked -p ffe-rs -p ffe-launcher` | Builds both programs into `target/release/` on any platform. Run `ffe-launcher`. |
| `target\release\ffers.exe --root .` | Runs the game directly. `--game <folder>` picks another game folder. |

Main command-line options (`ffe-rs --help` lists them all):

```
ffe-rs [--game DIR] [--root DIR] [--ffed3d DIR] [--videos DIR]
       [--start 0..5|sol] [--skip-intro] [--load SAVE.json]
       [--intro first-encounters|elite-ii|none] [--elite-ii DIR] [--accurate-earth on|off]
       [--record FILE] [--replay FILE [--replay-exit]] [--prepare-music] [--dev]
ffe-rs --help | --version
```

`--dev` (or `FFE_DEV=1`) turns on the developer keys: Ctrl+F11 screenshot, Ctrl+F12 model viewer,
Ctrl+Shift+F12 station model lab. Every run can record input to `recordings/`, and
`replay.bat recordings\FILE` plays one back exactly.

`ffe-tools` inspects and converts a game installation without changing it:

```
ffe-tools inspect-game   [--game DIR]          recognise the release and check every file
ffe-tools export-images  --game DIR --out NEW  every bitmap as PNG
ffe-tools export-media   --game DIR --out DIR  the CD videos and stills into FMVs\
ffe-tools build-data     --game DIR --out NEW  the content cache the local tests read
ffe-tools inspect-data   --data FILE           verify a content cache
ffe-tools model-census   [--game DIR]          which model programs the port executes
ffe-tools pack-assets                          pack assets into asset.bin
```

### Model and texture layout

Edit the loose files under [assets](assets/README.md). Debug builds read the
folders directly. Release packaging uses the same paths inside `asset.bin`,
built with `cargo run -p ffe-tools -- pack-assets --assets assets --out asset.bin`.

```text
assets/
  ffed3d/<number>/model.toml
  ffed3d/<number>/model.x
  ffed3d/<number>/skins/<skin-name>/<tier>/<map>.png
  Cities/buildings/models.toml
  Cities/buildings/piece-*/model.obj
  Props/<name>/model.toml
  Props/<name>/mesh.obj
  Props/<name>/lod/low.obj
  Props/_sources/<shared-kit>/
  Cargo/<name>/model.toml
  Cargo/<name>/model.obj
  Scenery/<name>/model.toml
  Scenery/<name>/model.x
  Scenery/textures/<atlas>/albedo.png
  Interiors/fixtures/<name>.png
  Interiors/materials/<name>/{colour,surface}.png
  Materials/<name>/{colour,surface}.png
  Textures/cabins/CABIN<n>.png
  Textures/ffed3d/tex<n>.png
  Textures/interface/<name>.png
  Dashboard/glass/
  Sounds/<purpose>/
  new/Originals/
  new/legacy-layout/
```

Use source-detail OBJ for settlement props and station fittings. Keep the OBJ's
MTL and textures alongside it or in its shared kit. The optional `library`
field points to a shared directory under `Props/_sources/`. The city kit shares
its facade maps through `Cities/buildings/models.toml`. The runtime and packer
use these folders for city pieces, props, containers and station fittings.
Original FFED3D and scenery meshes use the X format. The packer includes
manifest-declared skins and local numbered meshes that differ from the
FFED3D installation. The installation supplies its own unchanged meshes.
Scenery shares the plant and rock atlases across its model folders. Interior
and shared terrain materials retain their existing paired colour and packed
surface maps. The authoring archive under `assets/new/` stays outside the
release pack. `new/legacy-layout/` preserves replaced model and texture files.

A settlement prop manifest can declare a second, artist-supplied OBJ with
`low_mesh`. Fittings, dwellings and settlement freight use it for distant
views at the settlement detail boundary, around 450 m with chunk padding.
With one mesh, static props use the same original geometry wherever the
prop is visible. Moving cars can use `low_mesh` at their existing vehicle
detail thresholds. Keep both meshes
aligned to the same origin, orientation and overall footprint. Give the low
OBJ its own same-stem MTL if it needs one. The packer validates the declared
mesh paths.

```toml
mesh = "mesh.obj"
low_mesh = "lod/low.obj"
placement = [4.0, 6.0, 0.0] # Width and depth reference, then bottom height in metres

[texture_tiers."1024"]
albedo = "textures/1024/albedo.png"

[texture_tiers."4096"]
albedo = "textures/4096/albedo.png"
ao = "textures/4096/ao.png"
```

Object manifests can also declare shared `maps` and `material_maps` keyed by
material name. Settlement prop atlases use albedo, AO and emissive maps.
Station interiors bind their authored albedo, AO, normal and roughness
or packed smoothness through the interior material. The station loader selects
the highest authored tiers and the renderer uses mipmaps as those surfaces
move farther from the camera.

A ship manifest may have no skins. Use `skin` as the default, numbered skins
for civilian variants, and `skinpolice`, `skinpirate` and `skinmilitary` for the
matching roles. The model viewer cycles skins with **V**. Ships with the legacy
FFED3D layout can still read their INI files.

```toml
mesh = "model.x"

[skins.skin.maps."2048"]
albedo = "skins/skin/2048/albedo.png"

[skins.skin.maps."4096"]
albedo = "skins/skin/4096/albedo.png"
normal = "skins/skin/4096/normal.png"
height = "skins/skin/4096/height.png"
```

Use the longest side to choose a tier and keep the original image dimensions.
Supported tiers are 512, 1024, 2048 and 4096. Other ship map roles include
roughness, metallic, AO and emissive. Each skin needs at least one albedo.
Map selection stays within one skin. Ships and authored settlement prop textures
target 4K within 40 m of the camera, 2K within 100 m, 1K within 200 m and 512
beyond that. The player ship and ship previews request the highest tier.
GPU texture limits and the available large layers bound the displayed albedo
resolution. The player ship gets first priority for those layers. Ship
companion maps use the renderer's 512-pixel material layers. The archive
keeps the authored resolutions.

### Tests

```powershell
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check
```

Tests that need the original content are `#[ignore]`d and read a local cache. Build one with
`ffe-tools build-data --game game --out .cache\w.bin`, then run
`FFE_WORLD_CACHE=.cache\w.bin cargo test -p ffe-rs -- --ignored`.

### Packages and releases

| Script | Produces |
|---|---|
| `tools\package.ps1 [-Name N]` | The Windows zip: both programs, the project's own art (`asset.bin`), documents, licence texts and a checksum list. |
| `tools/package-appimage.sh <name>` | The Linux AppImage. |
| `tools/package-macos.sh <name>` | The macOS app, zipped. |

Releases are automatic. Every push to `main` that changes the program runs the **Release**
workflow ([.github/workflows/release.yml](.github/workflows/release.yml)). It picks the next
version, builds every package on its own platform, smoke-tests the game and publishes a GitHub
release with all the downloads and a checksum list.

- **Version rule** (`tools/next-version.py`): the first release uses the Cargo version as it is;
  after that the latest tag gets a patch bump. Put `#minor` or `#major` in the commit message for a
  larger bump.
- Pushes that change only documents, the dashboard or licence files do not release.
- **Run workflow** (Actions tab) builds all packages as downloadable artifacts without releasing;
  tick *publish* to release from there.
- Releasing commits to `main`, so if `main` is protected, let `github-actions` push to it.

The **CI** workflow checks formatting, clippy and the tests on Windows, Linux and macOS.

### Repository layout

```
crates/ffe-core/      deterministic simulation: RNG, physics, models, galaxy, traffic, markets,
                      missions, settlement planning
crates/ffe-rs/        the game: Classic and Modern engines, window, input, sound, saves
crates/ffe-render/    the Modern GPU renderer
crates/ffe-content/   the verified content cache read from the game files
crates/ffe-convert/   bounds-checked decoders for the executable, the asset files and FFED3D models
crates/ffe-audio/     HMP music and effect playback
crates/ffe-launcher/  the launcher, with its downloads and update check
crates/ffe-tools/     the command-line tools above
assets/       the project's own art and sounds, packed as asset.bin
tools/                packaging scripts and reference oracles
docs/                 status, decisions, formats and per-subsystem notes (see docs/README.md)
.github/workflows/    CI and the release packaging
```

[docs/README.md](docs/README.md) maps the documentation; [CLAUDE.MD](CLAUDE.MD)
holds the owner's decisions and scope.

## FFED3D and Andy Jones

This project owes a great deal to **FFED3D** and **FFED3D-AJ**. The Modern engine uses their models
and textures, and much of the inspiration for this port came from them. The launcher downloads the
FFED3D-AJ art pack only when you ask, and installs only its art files.

Andy Jones, known as AndyJ, built FFED3D-AJ and kept developing it until his death in July 2022,
aged just 50. He kept this game alive for many of us who love it. I like to think that ffers does
it some justice and keeps it going a little longer.

Rest in peace, Andy.

## Legal

An unofficial preservation and reimplementation project, not endorsed by the original or community
authors. Players supply their own game files or download the shareware release; no original or
derived game data ships with ffers. The Rust code is MIT-licensed (`LICENSE`), covering only the
new code, not the game, FFED3D-AJ's art or other third-party assets. The bundled sound bank, the
project's own art and sounds, and every linked crate keep their own licences
(`THIRD_PARTY_LICENSES.txt` in each package). The synthesiser crates are LGPL-2.1 and linked
statically; [docs/LGPL.md](docs/LGPL.md) explains how to relink with your own copy. See
[docs/LEGAL.md](docs/LEGAL.md) and [docs/TAKEDOWN.md](docs/TAKEDOWN.md).
