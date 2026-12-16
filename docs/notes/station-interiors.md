# Dynamic station interiors (plan)

Status: **steps 1 to 4 implemented 2026-12-07 (EXP-095, EXP-097, EXP-098,
EXP-100); step 5, variation between stations, 2026-12-08 (EXP-113).** Owner
request: sharper bay art, a door that does not close on the ship, working screens
with adverts, and interiors that change with faction and tech level, as a Modern
enhancement. Owner rule for anything we build: it must look 3D, with real depth
and relief like FFED3D's bay, not flat textured boxes.

## What was wrong

Seen in headless Modern renders of the launch, docking and docked stages with
the local FFED3D art (an approximation of the in-game camera, not play).

| Problem | Cause | Now |
|---|---|---|
| Blurry, blocky bay | Every full-colour texture was resampled to 512 x 512 (`ffe_render::MAP_SIZE`); the bay skin (model 233) is a 2048 x 2048 atlas. The resampler also skipped texels. | Fixed |
| Door closes on the ship | FFED3D's entrance tunnel (model 227) is an airlock: its inner door shuts as the outer one opens, and in the lift it stands in front of the cockpit. | Fixed |
| A whole texture sheet where a door should be | The lift's door leaves (models 234, 236) are mapped to a whole image, which for 234 is the full atlas. | Fixed: a door texture of our own |
| Blank screens | The screens are model 235. Its FFED3D skin is a plain light panel, with no per-advert variants. | Fixed with the enhancement on (welcome spot); plain panels without it |
| Flat grey lift cabin, and black around it in parts of the docking sequence | The cabin is our own plain box (`modern3d::lift_cabin`) and does not close the scene. | Fixed with the enhancement on; unchanged without it |

## Part A: fixes to plain Modern (no toggle), done

1. **Sharpness.** Station interior skins larger than 512 are kept at 2048 in a
   second, four-layer map array (`ffe-render/src/large_maps.rs`, about 90 MB of
   video memory, allocated when first used), sampled anisotropically. Every
   full-colour map is now averaged down before filtering, so none skips texels.
2. **Doors** (`ffe-rs/src/modern_doors.rs`, lift scenes only). The tunnel's inner
   airlock door is left out; the cage's door covers that place. The door leaves,
   and the shut door of the wait frame, show a 2048 x 1024 texture drawn by the
   game (`modern_door_art.rs`): frame, bolts, louvres, braces, seam and warning
   stripes, shaded as relief. A darker copy is used under FFED3D's close lamps.

## Part B: `station_interiors` enhancement (Modern only, off by default)

Built so far (`enhancements/station_interiors/`): the toggle, the kit (`kit.rs`),
the lift and cage (`lift.rs`), the bay (`bay.rs`), the styles (`style.rs`) and
the spots on the screens (`welcome.rs`, `adverts.rs`). The surfaces are painted by
the game (`art.rs`, below) unless `assets/Interiors` replaces them
([editable-art](editable-art.md)). Not built: drones, signs and moving gantries,
drones, the notice spot.

Display only: same lift stages and timing, no game random numbers, nothing saved.
Off draws today's art. Thargoid stations are left alone.

### B1. Our own interior kit

Every part is modelled in relief (recessed panels, ribs, trusses, pipes, ledges,
framed doors and screens) with surface maps, to match or better the depth of
FFED3D's bay.

Replace models 227 and 233-236 with geometry built in code: bay (floor, pad,
walls, roof trusses, gantries, pipes, crates, screens, signs), lift, corridor and
doors, all sized round the camera's path. Tiled materials give far more detail
than one atlas, and the doors are ours, so they cannot cross the cockpit. Used at
orbital stations and in starports' underground bays.

### B2. Variation between stations (done, EXP-113)

`style.rs` picks a station's look from the system's allegiance, tech level (backward
under 80, advanced from 170), danger (lawless from 5 of 7) and population, with the
station's seed choosing where there is a choice. The same station always looks the
same. No game random numbers are used and nothing is saved.

| Part | Rule |
|---|---|
| Colours | By faction: Federation blue, Empire ivory and bronze, Alliance green, Independent gunmetal and amber. Backward is darker, advanced brighter. Lawless has red accents and dimmer, warmer lamps |
| Door | Heavy when backward or lawless, clean when advanced; between, painted (half), heavy or clean (a quarter each) |
| Floor | Backward: half plain, half tread. Advanced: three quarters panelled. Between: one in five panelled |
| Walls | Backward: half cast. Advanced: three quarters smooth. Otherwise riveted |
| Wear (0-7, grime and rust) | 5, 2 or 0 by tech, plus 1 at danger 2 or more, plus 1 if lawless, plus 0 or 1 |
| Screens | One at population 2 or less, or backward and 5 or less; otherwise two |
| Freight amount | Four steps by population |
| Freight type | Lawless: arms cases. Backward: rough. Advanced: fine. Otherwise mixed |
| Screen frames | Two stations in three above backward with population 4 or more |
| Vents | The end wall's two rows hold 8, 6 or none each, a third of stations each; with none, the side walls and the lift have none either |

The warning stripes stay yellow and black everywhere. The doors, screen frame, vent
and floor panel are bought models (`tools/bake-cargo.py`); without
`Cities/cargo.bin` the painted forms are drawn. The doors are stretched to the
opening.

### B2a. Hall shapes, signs, wear and planters (done, EXP-115)

| Part | Rule | Code |
|---|---|---|
| Hall shape | Population 2 or less: compact (two in three) or vault. 7 or more: hangar (wide, with a crane), tower (tall, with walkways) or hall. Between: hall, vault, hangar or compact. Half of Imperial stations are vaults | `bay.rs` (`Hull`), `style.rs` |
| Signs | A faction notice on the gallery rail; a bay number and a caution sign hung near the way in. The station's name board was removed (owner, 2026-12-09) | `signs.rs` |
| Faction banners | None if lawless or backward; one pair at small stations, two otherwise; free ports have one pair or none | |
| Sprayed paint | Lawless stations, and some very worn backward ones: hung sheets and the walls | |
| Wear 3 and up | Deck stains and lamps that stutter; from 4, loose cable; steam from the big pipe (all at 6 and up, half below); from 5, most have a shorting box throwing sparks | `effects.rs` |
| Planters with trees | Never lawless or at wear 4 and up. Two in three Alliance stations, half of advanced ones with population 5 or more, a quarter of busy middle ones | `garden.rs` |

Signs are lettered in code into one 512 x 512 picture per station. The trees and
bushes are `Scenery`'s; without that art there are no planters. The moving parts
are built each frame from the view's clock and the station's seed; the rest of the
bay is kept between frames. Leaves and paint are cut out by their alpha (interior
surface kind 8). Not built: parked ships, freight by economy, drones.

### B3. Screens and adverts

The adverts are drawn live by the game, not stored as video files, so names,
ships and prices are those of the place. Built (`channel.rs`, `welcome.rs`,
`adverts.rs`). Every spot lasts 14 s and each ship, commodity and story is its own:

| Spot | In a round | Content | Data |
|---|---|---|---|
| Welcome | left screen, every 4th spot | "Welcome to <station>", system, faction emblem, the station turning over its planet | station and system records |
| Ship | up to 3 | A hull on sale turning on a stand, a sales line, the price, hold, guns and missiles | the yard's stock and `shipyard::row` |
| News | up to 3 | Journal name, headline and the story's opening beside a turning globe | the journals' current issues |
| Goods | up to 3 | A banner line, the goods, price per tonne, tonnes in stock, a stack of containers | this station's market |
| Hydrogen fuel | 1 | "Today's price" on a seven-segment board beside a hydrogen storage tank marked H | this station's market |

- Two screens run half a round apart, so they never show the same item. The left
  (or only) screen returns to the welcome every fourth spot. Rounds after the first
  are shuffled. No game random numbers are used.
- Up to six of the dearest hulls that have FFED3D models take turns in the ship
  spots. FFED3D has none for several large ships (Griffin, Panther, Puma, Lynx,
  Anaconda, Python among them), so those are not advertised. Only where no art is
  installed at all are ships shown from the game's own shapes.
- The goods are the three lowest-priced legal goods in stock, hydrogen left out.
  This is the lowest price, not the best bargain against the average, so in Sol
  it is always water, minerals and liquid oxygen.
- Illegal goods are never advertised. A spot with no data is skipped.
- Reading changes nothing: `Navigator::hulls_on_sale` and `market_now` leave the
  station boards and saved markets as they were, and `scripts::headlines` expands
  the journals' text over a copy of the flight and puts back what it writes to
  the navigator (`tests/station_adverts.rs`, local).
- News is shown whether or not the commander subscribes to the journal.

Not built: faction notices.

### How the screens are drawn

- `ffe_render::Renderer::render_screen` renders a small scene and a layer of
  lettering into a mipped 1024 x 512 texture (`ffe-render/src/screens.rs`); faces
  with `FaceTexture::screen` show it. The texture holds two such pictures, one
  above the other, and each bay screen shows its own.
- Each screen is redrawn at up to 30 Hz, only in frames that draw the bay. In the
  game window the pictures are drawn on their own thread, one at a time.
- The sky and world are built once per station. FFED3D station models are kept on
  the GPU and only turned.
- Most station types have no FFED3D model. Their likeness is assembled from the
  game's model and sub-models (`modern_station::station_hull`), curves followed;
  circles are left out, so some round parts are missing.
- The font is a bold system font (Bahnschrift on Windows), else the bundled
  Ubuntu Light.

The bay's geometry is kept and only moved each frame. Docked, headless at
1600 x 1000 on the development PC, a frame fell from about 30 ms to 17 ms mean
(median about 16 ms), measured before the finer texture array was added. A later
run of the same benchmark read about 26 ms both before and after EXP-115, with
another program using the graphics card; the 17 ms figure has not been
reproduced. Not measured in the game window.

Sound: captions only at first. A spoken voice-over would need either a local
speech synthesiser or recordings, and is a separate decision.

### The way out: one scene from the lift to space (done, EXP-105)

The original shows the lift, then the station's own model from inside while the
outer door opens, then flight. With the toggle on, one tunnel is drawn through
all three (`station_interiors/exit.rs`):

- It is the lift's own tunnel carried on to an outer door, on the station's
  docking axis, and it turns with the station.
- The door is shown shut with red lamps through the lift stages, then opens as the
  game's door word opens it, and its lamps turn green.
- The lift stages carry the cockpit 197 m along it while the ship stays at the
  launch seat. While the door opens the last lift pose is held.
- A station whose docking face is far from the seat (Mars High, about 1.9 km) has
  its tunnel end there; flight makes up the 197 m evenly. Most stations' faces are
  only 90 to 200 m past the seat; their tunnel is 650 m from the cage's origin and
  is flown at the ship's own speed, so the cockpit is in it a little after the
  ship is clear of the real hull.
- The station's model is not drawn while the eye is inside the tunnel. An eye
  outside it (an external view) sees the station as usual.
- Only for orbital stations. Thargoid stations and surface ports are unchanged.
  A save loaded part way out shows the station's model.

Cost: 16,000 to 20,000 triangles and about 0.5 ms to build a frame.

### The way in: docking as one scene (done, EXP-107)

Every station tried (models 72 to 78 and 80) catches a docking ship about 23 m
short of its entrance slot, then holds it for the original's aligning time
(about 9 s), shown from outside, before the lift appears round it. With the
toggle on:

- At the catch the cockpit has just come through the outer door of a tunnel 450 m
  from the cage's origin (`exit::ARRIVAL`).
- Over the aligning time the view comes level with the lift (in the first third,
  from however the ship was rolled or off the axis) and glides in, coming to rest
  at the lift's own first pose with its door shut ahead.
- The lift stages then run as before, with the tunnel behind them: the outer door
  shuts behind while the lift door opens, and the turn shows it shut.
- The view is the front view from the catch, where the original keeps the chosen
  view until the lift appears.
- The change at the catch is from the station's dark entrance to the lit tunnel.

## Surfaces and lighting (done, EXP-109)

Five materials, each a 512 x 512 pair made in code on first use (`art.rs`): grey
shading that the theme's colour tints, and relief with roughness.

| Material | Where | One repeat |
|---|---|---|
| Riveted plate | walls, end walls, back wall | 18 m |
| Tread plate | decks and the landing pad | 10 m |
| Brushed steel | rails, pipes, fittings | 6 m |
| Cast metal, chipped | ribs, beams, frames | 7 m |
| Paint | wall panels, markings, freight | 10 m |

Shading (`interior_colour` in `ffe-render`) applies to these faces only:

- A low even light in place of the former full light, so the lamps make pools.
- Each of the frame's lamps (up to 16) gives diffuse light and a highlight set
  by the material's roughness and how metallic it is.
- Corners where walls, deck and roof meet are shaded at the vertices (`Kit::hollow`).
- Warm light at the cabin's door and the control room; the outer door's lamps
  colour what is round them.

There are no cast shadows or reflections of the scene.

The light bars and the lamps over the screens are fittings with a housing, a lit
lens and a soft halo (`Kit::strip`, `screen_lamp`); the screen lamps also throw
beams. Interior surfaces are held in their own texture array at up to 2048
(`ffe-render/src/large_maps.rs`, `FINE_MAP`), all at the size of the largest.

## Containers and boxes (done, EXP-110)

`tools/bake-cargo.py` reduces the bought container and box packs to
`assets/Cities/cargo.bin`. The bay stows them at fixed places (`bay.rs`), the
commodity adverts show a single container, one style for each kind of goods, and the fuel
advert shows the upright container with nothing lettered on it (`adverts.rs`). The
blue box and the yellow-brown box of the packs are not used (owner, 2026-12-08). Without the file the built-in crates
and tank are drawn.

## Textures

Nothing blocks the work. Image files could replace the painted surfaces later.
Same form as `assets/Materials`: tileable 1024 x 1024 PNG, `-colour` plus
`-surface` (normal X, Y in red and green, roughness in blue). ambientCG CC0 sets
are suitable and already used there.

| File stem | What | Used by |
|---|---|---|
| `bay-panel-white` | clean painted wall panels | Federation |
| `bay-panel-worn` | scratched, rusty steel panels | low tech, Independent |
| `bay-panel-dark` | dark composite panels | high tech |
| `bay-panel-warm` | tan or green painted panels | Alliance |
| `bay-stone` | polished stone or marble | Empire |
| `bay-brass` | brushed brass or gold trim | Empire |
| `bay-deck` | deck or tread plate floor | all |
| `bay-grate` | metal floor grating | all |
| `bay-corrugated` | corrugated sheet | low tech |
| `bay-pipe` | painted pipe and duct metal | all |

Images with transparency (not tiled):

| File stem | What | Size |
|---|---|---|
| `emblem-federation`, `-empire`, `-alliance`, `-independent` | original faction emblems | 1024 x 1024 |
| `decal-hazard`, `decal-markings`, `decal-grime` | stripes, bay numbers and arrows, stains | 2048 x 512 |
| `brands` | sheet of 8 invented company logos | 2048 x 1024 |
| `advert-sky-1` to `-4` | optional advert backdrops; otherwise rendered in game | 2048 x 1024 |

Props: crates, containers and drones can come from the packs already in
`assets/new`; only pieces used may ship.

## Order of work

| Step | Delivers | Check |
|---|---|---|
| 1 (done) | Part A: sharp textures, doors fixed | renders before and after; door test |
| 2 (done) | Toggle, interior kit, one theme | all stages rendered; off is unchanged |
| 3 (done) | Screens, render-to-texture, welcome spot | renders; frame time measured |
| 4 (done) | Ship, goods and fuel spots | prices equal the shipyard and market screens (`tests/station_adverts.rs`, local) |
| 5 | All themes and materials | one render per faction and tier |

Each step updates `DEVIATIONS.md` and, for the toggle, `notes/enhancements.md`.
