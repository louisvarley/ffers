# Built-in engine features

Classic enables missile launcher immunity, swept missile collision, turret
movement while paused, the fixed laser sight, ECM against NN500 missiles,
autopilot braking with retro thrust and gravity, mission fixes, and autosaving
on docking or starport landing.

Modern enables all the features below, including the eight Classic features.
Station list scrolling and Accurate Earth are built into both modes.

The original request numbers remain as references to the deviation log.
The launcher page and individual feature preferences were retired on
2026-12-09. Existing config files still load and their enhancement keys are ignored.

## The items

### Combat & missiles

- `enhancement-1` — **Turrets turn while time is paused.** When time is paused the
  turrets currently cannot turn; make them turn while paused.
- `enhancement-2` — **Missiles ignore their launcher's collision on launch.**
  Disable ray-collision for the missile against its own launcher.
- `enhancement-6` — **Missiles: swept (continuous) collision detection.** Missiles
  do little damage at close range (tunnelling: a fast projectile steps past a thin
  target between two collision checks). Swept collision would fix it without
  changing any saved state.
- `enhancement-8` — **ECM can disable NN500 missiles.** Currently the NN500 series
  cannot be stopped by ECM.
- `enhancement-13` — **Fixed laser sight.** In the first-person views (front,
  rear and the two turrets) draw the laser as a clean line from the foot of the
  view to the reticle — the default Saker's look — instead of the beam from the
  gun mount. The line is drawn in the fitted laser's own colour (the beam model's ray:
  red, orange, white, yellow, blue or green by laser type). The external (third-person)
  view is unchanged.

### Autopilot

- `enhancement-3` — **Offset waypoint around intervening bodies.** Before each leg,
  test the flight path against the collision spheres of nearby bodies and add an
  offset waypoint if it hits one.
- `enhancement-4` — **Braking accounts for retro thrust + gravity, step-independent.**
  The current stopping distance is calculated without the weaker retro thrust and
  the planet's gravity, so the outcome changes with time acceleration and the
  autopilot can crash on approach. Calculate the braking point from actual retro
  thrust minus local gravity, independent of the time step. (Check the JJFFE source.)
- `enhancement-5` — **Collision test against every body in range.** Test collisions
  against every body in range, not just the current reference body.
  The deepest penetration wins among stations, planets and moons, but a
  starport in reach always comes first: its scan already tests its planet's
  terrain with the port as a sibling. Choosing the planet there sent the
  autopilot's 1x pad descent into bare terrain and a rough landing without
  services (owner report at Reorte, 2026-11-27).

### Mission fixes

- `enhancement-7` — **Mission fixes** (from Jades' known-issues list; check which
  are already fixed before implementing):
  - Assassination kills not credited (Rast/Innitu destroyed after hyperspacing or
    in deep space).
  - Hitch-hiker mission marked incomplete / contradictory messages.
  - Early Federal and Imperial medals never appear (both v1.06 versions).
  - Hidden deadline at Alioth (~30 Dec 3252) not stated — safest fix is UI-only:
    show the deadline in the briefing, leave the mission logic alone.
  - Blocked docking bays (Thargoid station, Polaris shuttle) — make the occupying
    NPC launch/move off when the player is waiting.
  - YES/NO buttons stop responding in the Thargoid station (accelerated time) —
    block time acceleration or queue input while a mission dialogue is open.
  - Missing assassination targets (starport full) — reserve a slot for mission NPCs.

**What was already right:** the medal *award* path is source-correct
(F307's bit test, statement 53's side/points/medal and `Career::award_medal`
all match `ffe.asm:24395-24628`), and the broken-mission data fixes from
`gameplay-42` (missions 78, 55, 20, 83 and 81) remain always-on and separate
from this toggle. The port also never dropped a mission NPC for a full
starport (`Action::Departure` ignored bays), so the original's "missing
target" could not happen — but the target also never occupied a bay. The
runtime fixes add the missing behaviours; the Alioth item is the only
UI-only change and names the date without touching mission state. See
EXP-046.

### Combat display

- `enhancement-9` — **NPC relative speed.** When an NPC is selected, show its
  relative speed along with its hull and shield.
- `enhancement-10` — **Combat Targeting Computer.** Adds a dashboard button for
  seeing local ships and auto targeting them. The port-only button (the project's
  `assets/Icons/npc-targeting.png`) takes the console slot of the escape-capsule icon at
  (237,174), the system map's zoom-out button, so it lines up with the dashboard;
  F12 and X still launch the escape craft. It opens the navigation computer's
  own list style over the flight view for all NPC ships within 500 km: grey
  marker bitmaps and names, nine rows in each of two columns, no separate
  screen. Names are red for pirates/hostiles, blue for non-hostile police and
  green for neutrals; clicking a row locks that ship, returns to the flight
  view and puts a red square round it (the ship's marker turns red in the
  list). `enhancement-11`'s off-view arrow is a smooth solid arrow with a dark outline.
  A selected ship's readout (top right) also shows its registration (`Reg:`,
  F703's `+0x124` or F791 kind 0x12 from its seed) and its commander (`Cmdr:`).
  The commander is the living galaxy identity's own (`enhancement-21`). For the
  original's traffic it is an F791 first-or-full name made from the ship's seed;
  this is presentation only and draws no game random number. Without the Radar
  Mapper readout or `enhancement-9`, the panel shows the type line with these two.
- `enhancement-11` — **Edge target indicator.** An arrow/bar showing the direction
  to the target when it is out of view.

### Galaxy map

- `enhancement-12` — **Enhanced galaxy map.** Replaces the original's 3D star map
  with a flat, easier-to-read top-down starfield (stars lower in the galaxy are
  drawn smaller for a depth cue), and adds: right-drag pan, middle-wheel zoom,
  hover notes for a system, pointer lines from the
  middle of the view to Sol and to the player's own system (with the distance
  when it is off view), `Home`/`C` recentre, and multi-step routes. **A click on a
  star selects it and adds it to the route; a second click takes it off again**
  (`X` does the same for the selected star). **A star beyond one jump gets a plotted
  course:** the computer finds the most efficient stars to hop through (the least
  fuel, then the fewest jumps, then the shortest, preferring inhabited and quieter
  stops; as far as the fuel aboard allows, with a 40-jump guard on the search) and adds
  them as numbered stops, leaving the view where it is; clicking the star again takes
  the stops it plotted off with it. The route is drawn as rings and a line from the current system through each
  waypoint, a leg the range or the fuel cannot cover in red, with a total
  distance and fuel line (red when it cannot be flown). **The arrow keys pan the
  map** (Shift slows them, as on the 3D map), as does the right-drag; the wheel,
  Page Up/Down and `+`/`-` zoom. **Hovering a star says** whether anyone lives
  there (a green "Populated" or a red "Unpopulated", with its faction) and, for a
  populated one, its government, economy, allegiance and population (the line reads
  "Government:", not the original's "Government Type:"), its tech level ("Tech Level: 5"
  on a 1-13 scale of the equipment steps; a span such as "Tech Levels: 2-3" would show
  if a system's ports differed, but the data holds one tech byte per system), its major
  then minor imports and exports (F843's economy page, read off the stock flags), and how
  dangerous it is to arrive in. When the text is longer than the panel it scrolls slowly
  down a pixel every 0.2 s (a 2 s pause at the top, a pause at the end, then
  again; moving to another star restarts it). **What the jump needs is pinned to the
  bottom of the panel, in green, with a gap above it**: "Fuel Required: 2t"; for a star
  beyond one jump the course is plotted there and then and it says "3 jumps, 3t of fuel";
  "Out of range" stays in red, only when the fuel aboard cannot pay for it ("need 25t,
  have 20t") or no chain of stars reaches it; the console panel names the selected star's
  danger too. `H` flies the whole
  route **as one jump**: every leg is checked first, the legs' jump times run
  together as a single transit, and the tunnel and the hyperspace sound last for
  the distance flown (2.5 s + 0.22 s per light year + 0.5 s per extra leg, up to
  20 s), where the original plays about 0.1 s a light year. The extra time is
  more tunnel at the original's speed, not a slower one: the opening and closing
  frames play once and the swirl between them repeats. A single selected star
  with no route keeps the original `H`/Enter jump (with the same lengthening).
  The hyperspace icon and `H` follow a flyable course: with a valid route marked
  (open on the map or left when it closed) the icon shows and `H` flies it, even when
  the star the map points at is out of range; an unflyable route says which leg and
  why (a leg longer than the drive reaches, or the fuel the whole course needs against
  the hold). The map draws every star in view at any zoom (it used to draw only the
  nine sectors around the centre). Far out, stars that land on the same few pixels
  are merged into one dot per cell - the largest stands for the cell, and the cell
  widens until the map keeps at most 700 dots - the dot glow is left off once there
  are more than 400, and the projected list is kept while the centre and zoom hold,
  so a still view does not walk dozens of sectors every frame. The course does not
  plan refuelling stops: when the hold is short it says so.
  Danger is the system record's patrol byte, the value F688 draws a new arrival's
  pirate groups from (`RND(patrol * 4)` groups): none is "Safe", 1-2 "Low", 3-4
  "Moderate", 5 and over "High".

### Station screens

- `enhancement-14` — **Mouse-wheel scrolling in station lists.** The wheel scrolls
  the market, shipyard, outfitting and the other station lists a row a notch
  (wheel up shows earlier entries, as the up arrow does), and the keyboard row
  stays on screen. The arrows themselves are not part of the toggle: both move
  one entry, as the original's F355(±1) does (the port's down arrow used to page
  a whole window, so a few clicks ran to the end of the market).
- `enhancement-27` — **Station interiors** (Modern only). The game builds the
  docking lift and the bay itself, in relief, with its own door and surface
  textures and lamps that leave highlights (EXP-109), in place of FFED3D's. The bay's screens show a welcome spot naming the station, system
  and faction, with the station turning over its world, then adverts for the
  dearest ships on sale that have FFED3D models, the lowest-priced legal goods and
  hydrogen fuel, at the station's own prices, with headlines from the journals;
  the two screens never show the same item. A launch and a docking are each one
  scene: the lift's tunnel runs on to the station's outer door. Launching, it
  opens ahead and you fly out; docking, you come through it as the station takes
  hold, level out and glide to the lift. This replaces the original's views of
  the station's model while the door opens and while the ship aligns
  ([station-interiors.md](station-interiors.md)). Each station's colours, door,
  floor, walls, wear, freight and number of screens follow the system's faction,
  tech level, danger and population (EXP-113), as do the hall's shape, its signs
  and banners, signs of wear and planters (EXP-115). Thargoid stations are left alone.
- `enhancement-28` — **Holographic videos** (Modern only). The CD's videos are
  projected over the finished Modern frame at the place the original draws them:
  cleaned up, enlarged smoothly, tinted blue, with drifting scanlines, a halo,
  flicker and a projector beam, unfolding as a clip starts and folding away as
  it ends. The 3-D view stays behind them. Timing, sound, the early end on a key
  or click and the "Video" option are unchanged. Only the player's own clips are
  used; nothing is made or stored. It needs Modern's own window presentation
  (Windows); the software presenter shows the videos as before (EXP-111).
- `enhancement-29` — **Modern weapon sounds** (Modern only). The 1MW pulse laser,
  the 5MW pulse laser, every beam laser and the ECM (standard and naval) use the
  owner's new sounds by David Dumais Audio (`assets/Sounds/weapons/`, shipped
  in `asset.bin`) instead of `laser1`, `laser2`, `ecm` and `necm`. Pulse shots and ECM
  bursts are one-shot samples on the effect mixer's voices, so quick shots overlap as
  the original's do. A beam fires every frame it is held, so its sound is one looping
  layer that keeps playing while any beam fires and fades out 0.15 s after the last
  shot. The same cues as before trigger them (the player's shot and a laser hitting
  the player); the effects switch and volume apply; a clip that is missing leaves its
  cue on the original sample (EXP-123). The button and selection clicks
  (`Sounds/interface/click.wav`, SoundShelf Studio) replace the `bip` sample, keeping
  the "Icon beeps" switch; new messages (`Sounds/interface/message.wav`, SoundShelf
  Studio) replace `bong` (EXP-124). A docking or landing transition plays the
  power-down (`Sounds/docking/power_down.wav`, a Freesound community upload) in place
  of `airopen`; the airlock door keeps its sample (EXP-125). The undercarriage motor
  plays the owner's gear up or gear down clip for the new state (`Sounds/undercarriage`)
  in place of `airopen` (EXP-126).
- `enhancement-30` — **Docking queue** (Modern only). When traffic control
  refuses a docking or landing request because it is busy or every bay is
  taken, the request stays with that station. As time runs (the time
  acceleration keys) it is asked again, and when a ship leaves and a bay
  frees, clearance is granted and announced with traffic control's message
  and the clearance music, dropping time to 1x. Asking again, cancelling,
  docking, landing or leaving the system drops the queued request. Off (and
  in Classic), the original's refusal stands and the player asks again by
  hand, as F655 expects.

### Modern ambience (2026-12-10)

- `enhancement-31` — **Modern ambience** (Modern only). The owner's ambient
  recordings (`assets/new/sounds`, converted to mono WAV in
  `assets/Sounds/ambient/` and `Sounds/thunder/`, shipped in `asset.bin`)
  play as looping beds on their own mixer layers: the engine's hum in flight
  (its level and playback rate follow the thrust, as the original's 0x10 bed
  does), an
  orbital station's hum while docked or in its docking/launch stages, an open-air
  starport's ambience while at one, and the local weather's wind and rain in an
  atmosphere (their levels follow the same cloud field the sky and rain particles
  use; both are silent in space). A lightning strike's thunder is now one of the
  four supplied claps, chosen by the strike's key, in place of the synthesized
  sample (which remains the fallback when a clap is missing). Each bed fades in
  and out with its level and stops when the feature is off; effects volume and
  the "Sound effects" switch apply (EXP-125).

### Modern boost (2026-12-12)

- **Boost** (Modern only; part of Modern's flight, no separate toggle). Hold
  **Tab** in free flight: the engine runs past its set-speed request at full
  forward thrust (integrated uncapped) up to a ceiling of half the set speed
  above it (at least 20,000 units, at most 250,000), and the turn tightens by
  1.35. Letting go returns to the original step, whose cap brakes the ship back
  to the set speed. The engine hum rises and the exhaust flames burn yellow and
  longer. The boost plays a roar: the owner's `Sounds/engine/boost.wav` when
  present, else a synthesized one. On a pad Tab still launches (EXP-126).

### Hyperspace

- `enhancement-15` — **Elite Dangerous Hyperspace** (the launcher's name; earlier
  "Streaking hyperspace"). While a jump runs, the view shows the
  stars and dust streaking past (in the manner of Elite Dangerous) instead of the
  original's tunnel, over the player's space colour (Modern: near-black, EXP-093): the view that was showing (its
  stars, nebula and bodies) stretches into streaks and rushes outwards as the speed
  gathers over 2.2 s, with more stars fading in among them, while space brightens round
  a black hole in the middle; through the cruise the hole grows a little and the
  brightness and streaks dim; over the last 2.2 s they slow, and a bright flash brings
  the new system, whose stars and nebula draw in from the edges and settle over 2 s as
  the flash clears and the field fades (the departure in reverse). H first charges the
  drive for 5 s, with "CHARGING" over a red `XXX.XXX` countdown (H again cancels); once
  the jump is up to speed, "ARRIVAL IN" counts down to the exit. The jump plays for
  7 s plus 0.35 s a light year (half a second more a leg on a route), between 9 and
  45 s; the game time the jump takes is unchanged. Its sound is the
  owner's three clips (`hyperspace_sound`): the ramp up plays as the charge starts (its
  first 5 s are the charge's lead-in, then its rise is the 2.2 s speed-up; a cancelled
  charge stops it), the ramp down is timed to end with the jump (its fall is
  the 2.2 s slow-down), and the drone fills the gap, fading in over the last second of
  the ramp up and out over the first second of the ramp down. The clips are the owner's
  own WAV files (`assets/Sounds/hyperspace/`, shipped in `asset.bin`); should one
  be missing or fail to decode, the original sample repeats as before. Off, the original tunnel, sound
  and timing are kept.
  **The ship lines up first, and a route is flown a star at a time.** While the drive
  charges, the ship turns itself (up to about 29 degrees a second, easing off as the nose closes
  in, so a 20 degree correction takes about two seconds and a half turn about seven; the
  player's controls ignored, as under the autopilot) to the destination's heading, and the jump waits for
  both the 5 s charge and the nose to be within 1.5 degrees ("ALIGNING TO <STAR>" replaces "CHARGING"
  while the nose is still coming round; H cancels). The heading is the galaxy's direction from the star
  being left to the destination, read in the system frame (so the way back is the opposite
  heading); stars at one point get a direction picked from the two system codes. A heading
  that would point straight at a planet, station or the star (within 12 degrees of its
  edge) is tilted clear, by an amount and axis picked from the same two codes. Nothing
  here reads the game's random numbers (`jump_heading`). **A marked route no longer runs
  together as one transit:** the ship jumps to the first star and stops, lines up on the
  next and jumps again, with the charge and the countdown each time; a mis-jump, a refused
  jump or a leg the fuel can no longer pay for ends the route where the ship is. A single
  destination jumps as before, after lining up.

### Ideas from modern games (2026-11-26)

- `enhancement-16` — **Velocity markers** (launcher group Flight). F1112's velocity
  marker (bitmap 98, the direction the ship is moving) is drawn in every
  first-person view (front, rear and both turrets), not only the front, and a
  retrograde marker (the same ring turned a quarter, open at the top and bottom, in white) sits opposite it: point the nose there to brake. Both stay inside F1112's own bounds and are not drawn when off
  the view; the retrograde one is not drawn when the ship is still.
- `enhancement-17` — **Mission tracker** (group Missions). The most urgent active
  contract (earliest deadline) is shown at the top of the flight view, centred
  between the shields/hull text and the target's readouts: "Mission: <place>,
  <system>" and then the jumps (a straight-line count at the drive's range, or "In
  system") and the time left to the end of the deadline day ("3d 04h left",
  "Overdue" in red). A military photograph or bombing that has been carried out is
  tracked back to the system it was accepted in. On the enhanced galaxy map every
  active contract's destination has an amber diamond and a "Mission: <system>"
  label, or an amber arrowhead at the edge pointing to it when off view; clicking
  the star plots a course there as any star does.
- `enhancement-18` — **Autosave on docking** (group Stations). Each docking with an
  orbital station and each landing at a starport writes `saves/autosave.json`, the
  same save the save key writes, replacing the last autosave. "autosave" is a
  reserved save name, and the load and delete lists put it straight after the
  quick save. A dead commander is never saved. The log says "Game saved
  automatically." (or why it failed).
- `enhancement-19` — **Market price guide** (group Stations). After each price the
  market draws a green down arrow when the price is more than 10% below the
  commodity's galactic average, an orange up arrow when it is more than 10% above,
  and a grey dash in between; the average and the difference ("$12.3  +15%") of
  the commodity under the pointer (the selected one while the pointer is off the
  list) show at the lower left above the cargo block, following the pointer row by
  row (`station::list_row_at`, `MarketView::hover`). The average is the
  commodity's base price (`DATA_006169`): F619's price with no supply variance in a
  danger-0 system, whose 0.5 multiplier cancels F619's doubling. Dangerous systems,
  local supply and the black market's doubling move a market off it.
- `enhancement-20` — **No crew requirement** (group Stations). The original refuses
  a launch (0x9938, "You cannot launch without the correct number of crew.")
  unless the crew hired equals the ship's requirement, the hull's crew word less
  the commander. On, the ship launches with any crew count. Hiring from the
  bulletin board, the F8 crew roster, dismissal and the weekly wages are unchanged.

### Living galaxy (2026-11-27)

- `enhancement-21` — **Living galaxy** (group Living galaxy, four toggles plus
  two values). Ships become persistent people (`crates/ffe-rs/src/living/`):
  every identity has a commander, a registration, a profession (trader,
  freighter, liner, miner, smuggler, pirate, bounty hunter, police, navy),
  wealth, a criminal record and bounty, a reputation with the player, morale,
  hull and fuel, and a journey (origin, destination, cargo). A galaxy-wide
  roster lives on game-clock timestamps, so time acceleration and save/load
  gaps only move the clock: a trader that left for Lave is found at Lave.
  Systems away from the player run as an event queue (departures to real,
  inhabited neighbours, arrivals, trading, fuel scooping, statistical piracy,
  arrests and bounty claims, ejection and rescue); the player's system gets
  real ships linked by `NpcShip::life`. The director has its own random
  stream, saved with it. The original's F688 traffic still spawns as it always
  did and counts toward the density; mission ships, contract targets and
  script ships are never chosen or changed.
  - **Living galaxy** (`living_galaxy`): the whole thing. Off: nothing runs.
  - **Persistent NPCs** (`living_persistent`): the roster is saved beside each
    save as `<save>.galaxy.json`, stamped with the save's clock; a missing or
    stale sidecar (an older build saved over it) reseeds the galaxy.
  - **NPC conflict** (`living_conflict`): pirates attack traders (with a
    mayday and a demand), victims dump cargo, flee or abandon ship, police
    answer distress calls and launch backup when outnumbered, bounty hunters
    chase wanted ships, rival navies warn and then fight at borders, smugglers
    run from patrols, escorts break off when their freighter is lost; pirates
    may demand the player's cargo (jettisoning enough makes them leave), and
    police inspect a player carrying illegal goods (a fine, or a fight if the
    player runs). NPCs remember being shot, helped or paid off.
  - **Radio chatter** (`living_radio`): every line is caused by an event
    (clearance requests, departures, maydays, warnings, demands, thanks,
    ejections), limited per ship, overall and against repeats; it does not
    stop time acceleration. Each line has a range from the speaking ship to
    the player (`living::Reach`): ship-to-ship talk (threats, warnings,
    ejections, bounty claims) within 50 km; traffic control (docking requests,
    departures, a patrol launching, navy warnings) within 500 km; maydays
    across the system; and lines said to the player (demands, inspections,
    thanks) always. A line out of range is not heard and spends none of the
    limits, so arriving in a system no longer brings a far port's docking
    calls.
  - **Living ships give way to the player** (`Navigator::living_gives_way`).
    The extra traffic fills bays and holds a station's single traffic channel
    (an arrival's clearance lasts eight game hours while it flies in), so the
    player was refused far more often. When the player asks to dock (D key or
    either autopilot path) or to launch and is refused, a living ship holding
    the channel on its approach gives up its clearance and asks again later;
    when every bay is taken, a living ship in a bay is sent out to free it.
    Ships already touching down or launching, the original's traffic and
    mission ships are never moved. The same helper gives the autopilot paths
    `enhancement-7`'s full-station fallback, which only the D key had.
  - Traffic is fixed (owner, 2026-12-08): the normal density and at most 40
    ships in the player's system (`DENSITY`, `MAX_SHIPS`). The former
    `living.density` and `living.max_ships` settings are ignored.
  - In Modern, nearby surface ports stage local traders in their spare bays
    and cycle them through the live landing and launch AI. Parked ships appear
    on their assigned pads. Ambient traffic leaves one player slot and one
    additional slot while a mission is active. A pad the player already holds
    counts as the player slot. Ships make their next departure when an
    occupied port needs to restore the reserve. Large freighters use orbital
    stations. At the player's docked port, a clearance produces a paired
    request and Control reply. The player uses the same wording, and the
    docking reply gives the one-based number of the assigned pad.
  - "Surrender or die" (F377) to a living ship is its choice: a frightened
    civilian cuts its drive and dumps its cargo, anyone else refuses.
  - Debug: `--dev` with Ctrl+I shows the locked ship's identity, journey,
    cargo, morale, record, reputation and why it was spawned; `--living-dump`
    prints the roster and recent events to stderr on each system entry.

### Living planets (2026-12-02)

- **Modern, 2026-12-08 (EXP-108).** Towns and sealed colonies have the colony
  pack's landing zones, and settlements have solar farms of two panel designs,
  large fields on airless worlds (`town_plan/fittings.rs`, `domes.rs`).
- **Modern, 2026-12-08 (EXP-106).** Towns, cities and starport towns are laid out
  in blocks (`town_plan/blocks.rs`): cross streets close the side streets, and the
  ground inside each block is split into lots for gardens, courts, works yards
  and a few parks.
- **Modern, 2026-12-07 (EXP-096).** Traffic flies in two-way rings and spokes
  above the roofs, not on the roads. A starport keeps its own buildings, yards
  and pads and the planner fills the ground between them; copied port blocks and
  whole-tile paving are gone. Lamp light falls only under lamps. This replaces
  the hover traffic and grown port towns described below.
- **Modern, 2026-12-06 (EXP-080, EXP-081).** Worlds with no air or only ice get a
  colony of linked domes (`town_plan/domes.rs`) with homes and works under the
  glass and only gas storage, solar panels and pads outside. Places with air
  gain tank farms and equipment (`town_plan/fittings.rs`) from the storage tank
  and colony packs. This replaces the roads, bunkers and drones described below
  for such worlds.
- **Modern, 2026-12-05 (EXP-077).** Settlements are now planned on their ground
  (`ffe_core::town_plan`): a branching road network in place of the grid
  described below, districts, farms, mines, landing pads, hover traffic, drones
  and lamps, all suited to the system's technology, economy and policing
  (`ffe_core::planet`). Bought vehicle, container, lamp and drone models are
  baked by `tools/bake-props.py` into `asset.bin`.
- **Modern, 2026-12-04.** The Hardware Modern engine now draws this differently from the
  description below: every solid world of a populated system is settled (those without
  a starport far less), the ground is generated paving, roads, pads and fields, airless
  worlds have domed colonies, lots use the modular pieces from `asset.bin`, and
  starports grow into towns (EXP-073).
- `enhancement-25` — **Living planets** (launcher group Living galaxy, one toggle that works on its own). Populated
  planets grow settlements round their starports, made from the system's
  population band (the byte the map's People page prints as "Less than 1,000" up to
  "More than 10 Billion"; `ffe_core::settlement`). Display only: the original's
  random numbers, objects and saves are untouched, and nothing in play changes.
  - [Procedural surface ports](procedural-ports.md) describes the port plan,
    art sources and local GPU sample worlds.
  - **What is built.** Only a planet or moon with an open-air starport is settled.
    Each starport gets a city beside it (the biggest class the band allows), and
    most of the rest cluster in the regions round the ports. A class runs outpost,
    hamlet, village, town, city, metropolis; the band sets the count (1 for band 1,
    about 320 on an Earth-sized world at band 9, fewer on small moons) and how big
    the biggest may be. Band 0 builds nothing.
  - **What it looks like.** Streets on a grid over paving; downtown towers of
    three tiers, ten-sided drum towers and towers with a mast and beacon, ribbed
    with window bands (some lit, some dark glass) that stand taller towards the
    centre (up to about 760 m in a metropolis, 280 m in a city, 70 m in a town);
    mid-rise blocks round them, then houses, sheds and silos at the edge; civic
    domes near the middle of bigger places; farmland round the small places where
    the climate is green or dry (colours by climate); and a landing pad beside the
    large ones. The outline wanders instead of being a circle, the first city is
    built ahead of the starport's launch direction, and distance fades the colour
    into the air. An airless world has sealed domes and metal bunkers.
    Every settlement is made from the planet's own seed, so it is the same on every
    visit, and each is turned by its own seed so streets do not all run one way.
  - **On the real terrain.** Each settlement measures the Modern ground under it
    (a smoothed height field, 200 samples a frame) and the drawn ground is
    levelled to that field (EXP-075). A part on open water is left out, so a
    coastal city ends at the shore. Plants keep off what is built. Settlements
    are made when the player is within 300 km of the surface.
  - **Drawing.** Each face is back-face culled, clipped to the near plane, lit by the
    star and filled flat through the frame's own depth-keyed queue, so a ship in
    front of a tower is drawn over it. A part under a pixel, beyond 60 km or behind
    the planet's horizon is left out, and at most 1,400 of the nearest are drawn.
  - **Not done.** Surface traffic and flying cars, platform cities on water
    worlds and roads between settlements.

## Implementation convention

The game selects the feature set from the active graphics engine at the frame
boundary through settings::Enhancements::for_graphics. Baseline regression
tests can still construct an all-off set.


### Implemented

| Item | Where | Behaviour when off |
|---|---|---|
| `enhancement-27` `station_interiors` | `enhancements::station_interiors`, `screen::Screen::station_interiors`, `modern3d.rs` facility pass, `main.rs` lift block | the lift scene submits FFED3D's models as before |
| `enhancement-28` `holographic_video` | `enhancements::holographic_video`, `modern_present.rs`, `main.rs` video block | the clip is stamped into the 320 x 200 page as JJFFE's F120 does |
| `enhancement-29` `weapon_sounds` | `sound::{WeaponSounds, GameAudio::set_weapon_sounds}`, `ffe_audio::mixer::{PULSE_LOW_SAMPLE, PULSE_HIGH_SAMPLE, ECM_SAMPLE}`, mixer layer 3, `main.rs` frame start | `laser1`/`laser2`/`ecm`/`necm` play as F930 and F935 ask |
| `enhancement-30` `docking_queue` | `navigation::{Navigator::request_clearance_at, Navigator::tick_traffic}`, `main.rs` clearance messages | a refusal leaves no queued request; the player asks again by hand as F655 expects |
| `enhancement-31` `ambient_sounds` | `sound::{AmbientSounds, Ambient, GameAudio::set_ambience}`, `main.rs` ambient beds, `screen::{weather_rain, weather_wind}` from `modern_rain`/`modern_scene`, mixer layers 4 to 8 | the synthesized thunder stays, no ambient beds play, and the owner's clips are not read |
| Boost (Modern's flight) | `original_flight::{set_boost, boosting}`, `main.rs` Tab input and `ambient_beds`, `screen::boost`, `screen::ship_flames::boost_flames`, `sound::boost`, mixer `BOOST_SAMPLE` | Classic has no boost: Tab is the original launch action, the set speed and turn are the original's, and the exhaust is unchanged |
| `enhancement-1` `turrets_paused` | `main.rs` paused frame, `camera::turret_aims_when_paused` | paused input block is skipped exactly as before |
| `enhancement-2` `missile_launch` | `ffe_core::missile::TickOptions::ignore_launcher`, `main.rs` missile tick | off keeps F575's launcher skip in F718's point contact test (the original path, so `M` flies); on also keeps the launcher out of `enhancement-6`'s swept ray |
| `enhancement-9` `npc_speed` | `combat_computer::relative_speed_line`, `screen::Screen::target_speed` | no extra readout line |
| `enhancement-7` `mission_fixes` | `mission_fixes` module, `navigation::{request_clearance,reserve_script_bay,script_ship_id}`, `scripts::{next_ship_id,apply,expand_at}`, `screen::draw_profile`, `main.rs` system/view/dialogue boundaries | no id serial, no bay eviction, no F1125 pulse, three medals, no deadline text, `Full` stays `Full`, acceleration unchanged, departures get no bay |
| `enhancement-10` `npc_labels` | `combat_computer::{npc_labels, label_colour, npc_button, npc_row, close_on_leave}`, `main.rs` NPC button/list, `screen::{npc_button,npc_list_open,draw_npc_list}` | no button and no list; `l` is the original text-label toggle, no target changes |
| `enhancement-11` `edge_indicator` | `targeter::edge_indicator`, `screen::Screen::edge_indicator` | no arrow pixels; F1100's text forms unchanged |
| `enhancement-12` `enhanced_galaxy_map` | `enhanced_map` module, `screen::{EnhancedGalaxy, draw_enhanced_galaxy}`, `main.rs` map open/input/draw/route | the original 3D `GalaxyMap` path is unchanged; the flat map, route and Sol pointer are only built when the toggle is on |
| `enhancement-13` `laser_sight` | `screen::{Screen::fixed_laser, first_person_view}`, `main.rs` | off keeps F1776's beam from the gun mount; on draws a fixed foot-to-reticle sight line in the front, rear and turret views only |
| `enhancement-15` `hyperspace_streaks` | `hyperspace_streaks` module, `navigation::{Transit::real_seconds, Navigator::stretch_transit_to}`, `screen::Screen::hyperspace_streaks`, `main.rs` jump/sound/draw | F1066's tunnel (model 0xa5) and the original transit length; nothing of the streak field is drawn |
| `enhancement-16` `velocity_markers` | `screen::{Screen::velocity_markers, draw_retrograde_marker}`, `combat::velocity_marker` | F1112's marker in the front view only, no retrograde marker |
| `enhancement-17` `mission_tracker` | `mission_tracker` module, `enhanced_map::mission_marks`, `screen::{Screen::mission_tracker, draw_mission_tracker}`, `main.rs` flight HUD and map scene | no tracker lines and no map marks; the contracts are only read |
| `enhancement-18` `autosave` | `saves::{save_auto, auto_path, AUTO_SAVE}`, `main.rs` docking (`Traffic::Docked`) and starport landing | no file is written; `autosave` stays a reserved name |
| `enhancement-19` `market_average` | `trade::{galactic_average, trend, percent_text}`, `screen::{MarketRow::average, draw_market_averages}` | the market rows are drawn as before |
| `enhancement-20` `no_crew` | `ship_identity::launch_refusal`, `main.rs` launch paths (F381's request, F1056's pad launch) | the launch is refused with 0x9938 unless the crew count equals the requirement |
| `enhancement-21` living galaxy | `living::{Director, bridge::Living, sidecar}`, `main.rs` (the frame hook, the save/load hooks, F377, Ctrl+I), `navigation::{add_living_ships, inhabited_neighbours}`, `messages::Source::Radio` | off: `living` stays `None` and nothing is spawned, saved or drawn from the shared pair |
| `enhancement-14` (always on since 2026-11-25) | `station::DockState::{scroll_by, arrow, wheel}`, `main.rs` docked-screen input | the wheel always scrolls station lists (it is no longer a toggle); the arrows are the original's one-row F355(±1) either way |

`enhancement-10` also closes its list and drops the ship selected through it
(`nav.ship_lock`/`nav.missile_lock`) when the player leaves flight, opens a page,
changes the view the list was opened in, or clicks the button again. Locks the
player already had are left alone, and the teardown is gated on the toggle.

