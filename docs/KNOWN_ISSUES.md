# Known issues

Policy (owner decision, 2026-10-20): **JJFFE 2.8a7 is the gameplay baseline;
verified bugs may be fixed.** Characterize the defect, add a regression test,
and record the intentional deviation in [DEVIATIONS.md](DEVIATIONS.md).
Default fixes are permitted; not every fix requires an opt-in toggle.
Enhanced graphics options remain presentation-only and never fix gameplay.

The previously studied FFED3D tree contains many `FIX:`/`ANISO` changes.
These are **not** automatically part of the selected separate JJFFE baseline.
The table below is historical comparison evidence, not a list of approved
changes. Reconfirm any suspected defect against JJFFE before treating it as a
port task. See [CLAUDE.MD](../CLAUDE.MD).

---

## 1. Historical FFED3D behaviour vs DOS 1.02 (not the selected baseline)

These are explicit changes in `ffe.asm`/the C++ modules. They are **not** bugs in the port; they are differences from the original DOS release.

| Area | Reference change | Source marker | Notes |
|---|---|---|---|
| Lasers | Laser invulnerability changes | `FIX: Laser invulnerability` (15387, 49257, 82125) | Affects damage windows, including docking. |
| Equipment price | “incorrect tech prices” | `FIX` (29251) | Shop price formula. |
| Collision | Collision radius | `FIX` (38375) | Affects collisions/landing. |
| Missiles | Missile retardation | `FIX` (38534) | Missile physics. |
| FOR | Linear FOR switch velocity | `FIX` (41000) | Frame-of-reference transitions. |
| Autopilot | Acceleration fudge | `FIX` (41172) | Autopilot behaviour. |
| Smoke | Mispositioned smoke | `FIX` (48827) | Presentation timing/position. |
| Combat | Combat velocity fudge | `FIX` (49299, 51998) | Velocity handling. |
| Pulse lasers | Pulse laser non-limitation | `FIX` (49683) | Fire rate/capacity. |
| Hyperspace AI | AI time travel during HS | `FIX` (50131) | AI timing. |
| Orbits | Orbital drift | `FIX` (62299) | Long-term orbital positions. |
| Binaries | Binary light / over/under adjustment | `FIX` (65628, 66497, 66516) | Star/planet lighting and orbits. |
| Starports | Starports below ground | `FIX` (66283) | Station placement. |
| Asteroids | Asteroids run out | `FIX` (69361) | Asteroid spawn/lifetime. |
| Hyperspace | Player hyperspace time-travel | `FIX` (69426) | Time accounting. |
| Calendar | Groundhog day | `FIX` (70432) | Date rollback. |
| Missiles | Ray-collision disabled | `ANISO BUGFIX` (72632) | Missile collisions. |
| Cargo | Cargo space not lost | `ANISO bugfix` (73056) | Cargo capacity on destruction. |
| Cabin | Cabin temp related to game time | `ANISO FIX` (77067) | Atmospheric heating. |
| Turrets | Turrets cannot turn when paused | `ANISO bugfix` (78838) | Pause behaviour. |
| Turning | “limit turning speed?” / AI turning | `ANISO` (40065, 40128, 40143) | Turning-rate model. |
| Pirates | No instant snap to player | `ANISO` (41141) | AI approach. |
| Missiles | Max thrust 120g instead of 60 | comment at `F601` | Missile performance. |
| Start | “Frontier 3500” extended universe | `FUNC_000829`, `DATA_ExtendedUniverse` | Alternate start; disables hand-coded missions/journal and uses C++ overrides. |

**Action:** preserve the selected JJFFE behavior except tested, documented
fixes. Do not silently import these FFED3D modifications.

---

## 2. Confirmed/suspected defects in the reference or original

These are logged as-is. They are not fixed by default.

1. **`FUNC_000930` damage path** — `ffe.asm:71792` comment: “calculate damage! BUG HERE”. The comment does not describe the defect; Phase 1/3 must characterise it and decide whether a trace-visible bug exists.
2. **`F381`** — `ffe.asm:82126` comment: “Unfixed - actual bug in F381”. Related to laser/docking invulnerability; needs characterisation.
3. **3D system map crash** — `ffe.asm:96427` comments out a test that “crashed in 3d system map”. A known crash path in the original UI; reproduce/record before fixing.
4. **Save/load edge cases** — the compressed/scrambled save is a defined subset; corrupt/truncated files may not fail cleanly in the reference. The port must fail cleanly (error, no panic) while preserving valid-file compatibility. This is a robustness fix, not a simulation change.
5. **Journal parsing** — the `MISSION.DAT` bit-permutation/offset table is only partially documented in the notes; the exact entry count and trailing bytes are not confirmed. Treat as a Phase 2 verification item, not a known game bug.
6. **Starport/collision edge cases** — the reference fixes “starports below ground” and collision radius; other placement/collision edge cases may remain. Phase 1 traces should include near-surface/landing cases.
7. **Time rollback/date** — the reference fixes “groundhog day”; other calendar/hyperspace time-accounting edge cases (e.g. time accel + save/load) should be traced.
8. **AI freeze/pause** — turrets cannot turn when paused (reference fix); other pause interactions (autopilot, missiles, station traffic) are untested.
9. **Input focus** — the reference uses DirectInput; losing focus/reacquiring devices can drop keys/buttons. The port must handle focus robustly; default bindings must still match.
10. **Audio device loss** — DirectSound buffers can be lost; the reference restores them. The port's audio backend must handle device changes without changing trigger timing.
11. **Large time steps** — the physics code caps accelerations and uses shift-based time scaling; extreme time acceleration can produce different paths. This is part of the reference; trace it rather than “fix” it.
12. **Window/aspect** — FFED3D's 16:10 `aspectfix`, 640×400 software buffer, TTF font and linear filtering are deviations from DOS, not bugs. Classic will not inherit them.

---

## 3. Phase 0 study-build limitations (not product bugs)

- The study binary uses VS 2026, NASM 3.02, a D3DX9 NuGet package, Wine `d3d9.h`, a DirectInput shim, `#pragma pack(1)`, and a splash bypass. It is not a faithful 2010 build.
- Scripted input is not working yet; the splash was bypassed for the smoke test. Full gameplay/saves/audio were not exercised.
- The reference build links the debug CRT in Release and disables optimisation; performance numbers from it are not representative.
- The source has no licence; the binary is not distributed.

---

## 4. Port-phase gaps (to be closed)

**Historical.** The list below was written in October 2026, when the playable was
a synthetic prototype. Most of it is out of date: the game now runs the source
flight model, the imported models, the station, trade and journal screens, music
(rendered by the launcher) and native JSON saves. What is genuinely still open is
recorded below and in the subsystem notes; the items that remain true today are
no legacy commander import (`persist-1`), no direct BIN/CUE ingestion, and a
station velocity that is not ported (below). Read the list as history, not as
the current state.

- An experimental native window now runs launch/fly/dock/trade/save/reload.
  It is **not faithful First Encounters**: synthetic wireframe station, stars,
  floating-point prototype flight, fixed one-item market and safety resets.
  V0.2 uses original cabin0, console artwork and main font in a 320x200 logical
  view with 4:3 correction. Functional original HUD/buttons/scanner, dynamic
  palette, full FF-code text and world/models are still absent. The green scanner
  contact is prototype math, not original scanner behavior. Other UI characters
  outside printable ASCII display as `?`; full diagnostics go to stderr.
  V1 caches can be inspected but must be rebuilt to v2 for the new font.
  V0.4 extends F4 with actual declared root triangle/quad outlines and single-face
  inspection (cache v4); v3 keeps its points-only lab. These catalogue all physical
  face records, including alternate branches, not a full program execution.
  V0.5 adds exact normal visibility/lighting and a diagnostic normal-filtered
  outline view (cache v5), not branch execution or shaded pixels.
  Original integer projection (F1479) and live vertex slots are verified (v0.10);
  v0.11 composes them with the depth commands/groups in
  `model_execute::execute_live`. No complete station command execution or
  submodels yet.
  V0.7 executes a verified bounded command subset on composed synthetic programs.
  V0.8 verifies the standalone original depth-key calculation; v0.9 adds separately
  verified depth-command resolution and flat group ordering. Actual station streams
  now advance past opcode 6 and stop at the next unsupported command (point/text/
  submodel/other transform). Nested child-model queues and real primitive storage
  remain absent.
  The lab still catalogues faces, not executor output. Arithmetic/bit-branch/material
  helpers are verified;
  integer trig and Q31 basis rotation are now verified standalone helpers (v0.6),
  with packed angle operands and pure local-basis rotation commands also verified.
  Base/object-relative and vertex-defined transforms remain unimplemented.
  Normal/LOD visibility predicates and branch outcomes are verified independently,
  composed in the bounded executor, not a complete station command interpreter.
  Test values are not live animation
  state. Gameplay still uses the synthetic cube. Unsupported vertex operations
  fail explicitly; the interpreter is not yet suitable for arbitrary game models.
  See EXP-001 through EXP-004 and the actual short tests in [README.md](../README.md).
  No audio, combat, planets, hyperspace, time acceleration, old saves, remapping,
  persisted settings or image packs. F5 creates a new numbered snapshot; no
  autosave or quit prompt. Failed writes can leave an invalid newest snapshot;
  F9 reports errors rather than silently loading an older one. Explicit cache
  creation is still required before launch. No faithful gameplay goldens yet.
- Rust inspection, partial content cache and first RNG/clock/counter primitives
  exist; no complete faithful simulation or renderer yet. Inspector validates exact journal/cabin hashes
  but only presence/basic shape for audio and counts for optional media.
- Local JJFFE startup smoke and selected new-game state traces exist, with
  differential RNG/timer vectors. The bounded 400-frame scenario validates 238
  game-clock transitions, not flight, docking, trading or save/load. Full state/
  pointer normalization, faithful pacing, input scheduling and clock wrap remain absent.
- Partial `data.bin` builder/reader imports 345 images, two raw texture blocks,
  main font (v2), two station vertex programs (v3), two root command streams (v4),
  two station normal blocks (v5), sine quarter-wave table (v6), low palette,
  cabins and PCM effects. Submodels, gameplay tables, additional fonts, journal,
  music/CD conversion, complete cache and automatic startup conversion remain absent.
- Repeatable bounded startup framebuffer hashes exist, not gameplay goldens.
- Floppy 1.02/CD 1.01 embedded table layouts match JJFFE bytes in both real inputs.
  Upper palette colours remain runtime state; no colour-guessed embedded image
  export or automatic upscale eligibility. The cabin-only preview export is
  unchanged. This is not full original-game asset/gameplay support.
  Patch-output fingerprints remain unverified.
  Direct BIN/CUE ingestion is deferred.
- No mod system yet (Phase 8).
- Windows/Linux Rust CI jobs configured for formatting, strict clippy, synthetic
  tests and release tool builds; not remotely executed during local development.
  No game packaging yet. Repository-hygiene checks exist.

---

## Modern cities by day and night (2026-12-04)

- The far procedural skyline is plain untextured boxes by day; only night gives them windows.
- A few untextured starport blocks stay black at night.
- Checked on the Hope start only. Street lamp pools and lightning were not seen in a still picture.

## Modern towns and domed colonies (2026-12-04)

- Towns, generated ground and domes are a picture only: they have no collision.
- Dome colonies (2026-12-06) were seen on the moon at the Ross 154 start in the
  test renderer only, not in play, and not round a starport on a real such world.
- Houses inside the domes did not show in the test renderer when it left out the
  local atmosphere; they show with it, as the game runs.
- The glass, tubes, tanks and panels have no collision.
- Under a port's own large dome on the frozen start the ground is dark green
  art that does not suit snow.
- On a murky-atmosphere world a town is very dim from the air.
- Reported 2026-12-08, not reproduced: bulletin board entries cannot be pressed
  after loading a save.
- Modern undercarriage (EXP-103) was checked on the Falcon only; some ships may
  still show an old flat shape or no visible wheels.
- Dome glass (EXP-101) reflects computed sky and ground tones only: no ships,
  buildings or terrain. Far-side struts are not drawn, and a dome is not drawn
  from inside.
- The raised-deck clearance applies to domed colonies in Modern only; an ordinary
  town may still have buildings under a wide port deck.
- At night the Hope pad ground near the ship is almost black.

## Modern spaceport ground and stand-ins (2026-12-04)

- Round a starport the drawn ground is levelled to the deck; outside the deck it
  differs from the ground the game collides with, so a ship set down there can
  look sunk or floating. Checked on the Hope port only.
- Model 272 (a tile of separate towers, no FFED3D art) is not drawn. The game
  may still treat its towers as solid; not tried in flight.
- Other port parts without FFED3D art still draw as plain boxes.

## Modern: Earth city ports stood in water (fixed 2026-12-05)

The original's coarse height field puts Paris, London, New York and others
below its own sea line. Modern now raises the drawn land round a starport
(`modern_terrain/coast.rs`). Paris still sits in a hollow with steep banks.

## Elite II intro (2026-12-06)

- With **Accurate Earth** off, Earth comes out sand with a pink sky in Classic.
  That is how the original draws it: Sol's Earth is planet model 129, whose
  surface programme gives a thick brown haze, and fans describe the original
  Earth as a featureless brown ball (frontierastro.co.uk/Earth/earth.html). With
  it on (the default) Earth uses model 128 and the real map; see EXP-082.
- The two ship stand-ins were chosen by appearance. The ship followed is First
  Encounters model 56; the ones after it are model 23 at four times the size.
- Engines burn by scene (off for landing and the pad), not on Elite II's own
  timing, and the blue glows Elite II drew at them are gone with its ships.
- In Modern with the FFED3D art, ships seen from their unlit side in space are
  nearly black.
- The original's title and credit lettering overlay is not shown.
- Only the one DOS release the loader knows by hash is accepted.
- Modern, 2026-12-07: the surface scenes stand on a generated ground (`modern_terrain/staged.rs`), not Earth's measured relief, so the land far from the port is gentle rolling country; the intro's hills are height in that ground, drawn by the game's terrain, and look smooth from a distance. The laser's beam is drawn only where the intro draws one: the scene where a shot strikes the ground shows its scorch, not the beam. Pirate Eagle exhausts are long, as the game draws an Eagle at full thrust. The carrier in the closing battle (First Encounters model 71) is blown out white from some angles.
- Built-in Frontier intro (`screen/flyby.rs`), 2026-12-09: checked in test renders
  only, not watched in the game window. In Modern the closing turn shows the ship
  as a dark shape from its unlit side; the freighter's FFED3D model is a plain
  block; Earth keeps a thin atmosphere rim. In the test renderer ground shots draw
  at about 15 to 40 ms a frame, with single stalls of up to about 0.35 s when
  something is first loaded.
- Modern, fixed 2026-12-14 (EXP-130): a ship's FFED3D art is now anchored to its
  collision sphere, so the Courier no longer sinks into its pad and the Saker no
  longer floats off Hope's. The intro still poses its ships by hand.
- Modern, 2026-12-07 (EXP-099): hyperspace clouds and explosions were checked in stills only. A cloud bends only the sky and its stars, not planets, ships or stations behind it. A blast over another world's air, seen from outside it, is drawn as in space. Ground and buildings hide a blast or cloud only near the world whose air or ground the view is in; it is tested by depth at the front of the fireball, so it does not cut softly through a hill. With glass in view, thin lines and lamps behind a blast are drawn over it.
- Checked in rendered frames from a local test, not watched in the game window.
  The launcher's Intro row has not been looked at on screen.

## Modern raised port parts (2026-12-06)

- The plinths under control towers are drawn (EXP-079), but only the Mars one
  has been looked at.
- Models 379-381 and 414 stand raised at Fortress Saskatoon and Old Curie with
  nothing found under them; they have not been looked at on screen.

## 5. How to add an issue

Use a short ID, affected subsystem, exact source reference, baseline/build,
reproduction steps, expected vs observed, and planned correction. Add a failing
test first and record any intentional behavior change; default fixes are allowed.

## Hope start frame against the executed original (2026-11-17, parity-07)

`FFE_START_KEY=0x39 jjffe-smoke --game-frame 260 0xff` (the default Hope start; with
no key set the harness starts a different system) against `ffe-rs --start 0
--skip-intro --capture-start <dir>`, frame 10 (frame 0 is mid-fade). The port's shot
is 640 x 480 (sample x * 2, y * 2.4) and the harness writes 6-bit palette values
(multiply by 4), so compare palette indices, not pixels. Text, HUD, buildings, towers,
the star and the ground now agree. What differs:

- **Sky gradient and clock.** The original's frame reads 12:00:02, the port's 12:00:00;
  the atmosphere's palette entries move with the time, so the horizon band differs.
  Capture both at the same clock before reading anything into it.
- **Scanner stalk.** The port draws a tall stalk at the scanner's centre: nine
  pirate-group ships (masses 20-134) sit 27.7-28.1 km from the pad, inside the
  scanner's range. In the original those ships are in the root frame (parent 114, at
  about 1e15 mm: F702's far orbit), so F275's same-frame filter drops them and the
  scanner shows one white dot (the starport's body). `docs/notes/npc.md` records the
  port's anchor orbit as a scaled stand-in for F702 so that pirates can reach the
  player (PAR-15: the port's AI cannot fly the original's distances). Matching the
  scanner means either that or hiding contacts the original would not have in the
  player's frame. Done 2026-11-17 (owner): a pirate-group ship farther than F931's hit
  range (8.4 km) from the player is kept off the scanner (EXP-022); the stand-in
  placement itself is unchanged. The original's one white dot (about 8 px right of
  the centre) is still not drawn: the port's only contact there is the starport,
  which F275 skips.
- **Red-roofed object** at about (52-65, 76-82): not the model-44 bay ship. That ship
  has parent 91 and offset (0, 23812, -1), the bay slot of an orbital station, so it is
  not visible from the pad. The object is still unidentified.
- **Bay-ship places.** The original's six bay ships are in three places (parents 91,
  102 and 108, four of them in 108); the port's are in five, with the same models.
  The models match slot for slot, the places do not, which points at F700's place
  draw or order (PAR-16).

## F1476 state shared between vertex jitter and other code (decided 2026-10-23)

The original's vertex opcodes 7/8 draw from F1476 (`DATA_008818`/`DATA_008820`),
whose state other game code also reads (about 35 routines, among them the
physics, agent and system-generation code). Rendering therefore affects
non-rendering behaviour in the original.

**Owner decision (2026-10-23): isolate drawing.** The port keeps the jitter
state in the vertex cache, owned by the caller, so presentation never disturbs
the simulation. The simulation keeps its own stream with the original's
generator. Consequence: replays and saves behave the same whatever is on
screen, but outcomes that depend on how many numbers drawing consumed (combat
rolls, agent behaviour) will not match the original roll for roll. Recorded in
`docs/DEVIATIONS.md`.


## Station velocity: ported, but the playable does not switch frames with it

`ffe_core::frames` handles rotating frames (F1677, F572, F573) and, since
2026-11-27 (gap-23), an orbital station's own velocity (F595 through
F1533/F866: the look-ahead of `0x82c00` tics shifted right by ten), which the
caller supplies in `Bodies::orbital` (`Navigator::station_velocity`).
`ffe_core::collision` now covers every path of F569/F570: the distance and frame
switching, complex shapes (`+0x14c` negative; F576, F579-F583), terrain
(F581/F1876), F575's soft landing and crash/bounce tail (`DATA_008699`,
`DATA_008700`; F953's damage amount is returned) and F578's response to touching
another body. A touch needs the models' records and statistics (`Shapes::model`,
F1538); without them the scan returns `None`. One path still returns `None`: a
complex shape whose terrain stream ends between the planet's inner and outer
radii (`DATA_008707` 0xff) falls into F575's sphere placement, which reads
F577's squares from a local the F576 path never set (the original reads
uninitialised stack). Note that F577's far branch (distance beyond 2^30 units)
tests the sum of the bodies' outer radii (`+0x138`), not the collision radii
(`+0x140`) that its near branch uses (a JJFFE "FIX" applied to one branch only),
so a planet's atmosphere counts as contact at long range; the port keeps this.
Near an orbital station the playable now runs this code too: inside the
station's hull radius the ship is put in the station's spinning frame for the
tick (`OriginalFlight::step_station`) and F569 scans the station's collision
stream, so a soft touch in the station region (`0x20 | 0x40`) is F1021/F1024's
docking or no-clearance case and a hull strike is F575's crash and bounce. The
port's old corridor test and "pushed clear" teleport are gone. The scan uses the
station's spun rows (F866) and the ship co-rotates with the station frame
(F572). The playable does not switch into the station's frame through
F604/F605 with F595's velocity: the navigator carries the ship with the
station's orbital motion instead (its frame following), and
the launch starts at F1088's seat but waits for the door in the lift stages
rather than parked at the seat (PAR-10).

## Frames of reference: one gap left (2026-11-28, updated 2026-12-01)

Since 2026-11-28 every ship, missile, chaff and effect object rides the frame
F606 chooses for it (`+0x56`), and the bodies are placed on every frame. Of the three
differences from the source that were open then:

- **Velocity conversion on a frame change: fixed (2026-12-01).** A ship or
  missile that F606 moves into another frame now gains the old frame's velocity
  and loses the new one's (F604/F605), so its true motion is kept
  (`Navigator::frame_change`, `NpcShip::convert_velocity`). Frame velocities come
  from the bodies' own motion between placements, a ship's or the player's
  velocity in its frame plus its frame's. Not converted, by design: an object's
  first frame (it is spawned relative to its frame), an effect (it never changes
  frame after that), and a ship on the simple orbit model, which rebuilds its
  velocity from its speed each tick.
- **The autopilot's final leg being slow: not a difference.** From F741's point
  about 4 km out the leg takes about 140 s at 1x, and the executed original takes
  the same: its `--flight dock` capture runs from frame 1090 to the clearance at
  frame 7660, 6,570 frames of 1,043 tics, 138 s, and the port follows that capture
  frame by frame (`launch_replay.rs`, "the autopilot approach follows the original
  frame by frame", worst difference 0.2% of the leg).
- **The player's own frame still keeps the port's rule** (`Navigator::choose_frame`:
  the landed body, the docking station, the world whose atmosphere it is in, the
  autopilot target on its final leg, else a station within 200 km or a world
  within 50 radii), which docking was tuned against, rather than F606. Switching
  it means converting the player's velocity at every change as well and
  re-tuning the docking approach, and the player's velocity is converted by
  nothing today, so a frame the player enters carries it by that body's motion on
  top of its own velocity. It stays open until it can be played against the
  original.

## Laser beams: the port drew them at the wrong scale (found 2026-11-17, corrected 2026-11-19)

**Owner report (2026-11-19):** lasers "fire in all directions" at every start and
with every laser type, in the cockpit and in the external view. A screenshot of
the Eagle's external view showed a short red line leaving the nose at an angle.

**Cause.** `Screen::draw_beam` drew F1776's beam (model 0x9c) at the *firing
ship's* scale 8 instead of the model's own scale 17. That is 512 times too small:
the beam model's vertices are in position units at scale 17 (its ray ends at
`0x40 << 17`, F931's whole `0x7fffff` range, times `+0xe6 / 0x10000`), so at scale
8 the ray was a stub a few ship-widths long that just pointed along the nose,
whichever way the external camera looked at it. The 2026-11-17 "fix" that
introduced this rested on a probe that never drew the beam (below).

**What the original does** (executed JJFFE 2.8a7, `tools/reference`, 2026-11-19):

- F1776 copies the player object and changes only the model. The copy's `+0x7e`
  (the render shift F1680/F1683 add to the model's scale) is **0** for the player at
  the shot, read from the running original together with `+0xe6 = 0xffff` (a
  miss). So the beam is drawn at model 156's own scale 17.
- The Eagle (ship 23) front view: a solid wedge from the crosshair to both lower
  corners with a thin white ray down the middle: **13,206 red pixels** for the 1MW
  pulse and the 1MW beam (code `0xa0` draws the same), the same wedge in yellow for
  the 20MW beam (`0xb3`), and a cyan wedge about three times the size for the mining
  laser (`0xc6`, 41,746 pixels) and the Thargoid laser. The Eagle's gun (`1300`) is
  behind its eye (`1500`), which is why it is a wedge.
- The Saker (ship 31) front view: the same colours as a one-pixel-wide ray from the
  crosshair to the foot of the view, **286 pixels**, rows 79..157. The gun
  (`2200`) is ahead of the eye (`1800`).
- External view: a short red (yellow, ...) tick at the nose and, for the mining
  laser, a teal bulb there; nothing else, because the ray runs away from a camera
  behind the ship. The port now draws the same tick and bulb.
- The rear view draws the same wedge/ray mirrored in the rear camera.

**Why the earlier probe saw nothing.** `FFE_FIRE_AT` calls F931 at the end of a
frame. JJFFE's "FIX: Laser invulnerability" loop at the end of F149
(`ffe.asm:15045`) then clears the object's draw flag (`+0x151` bit 1) and calls F931
again, which a pulse laser's refire delay refuses, so F1536 never reaches F1776.
(A beam laser has no refire delay and re-fires.) A player's shot comes in through
the key handler *after* F149 and before the draw, so it is drawn. The harness now
holds Space through that path: `FFE_SPACE_FROM=<frame>[ FFE_SPACE_TO=<frame>]`,
with `FFE_LASER_CODE=<code>` to fit a laser in all four mounts and
`FFE_PRINT_E6=1` to print the shot words (`tools/reference/headless.c`,
`tools/reference/README.md`). Frame 702 after `FFE_SPACE_FROM=700` is the shot's one
drawn frame.

**Also corrected from F931/F1776** (`ffe.asm:69550-69740`, `111336-111476`):

- The gun position is worked out from the ship's own rows for every mount, then a
  turret's rows are turned for the aim. The port used the turned rows, so a turret
  gun swung round the ship with the aim.
- The rear mount negates the forward row but multiplies the rear gun word
  (`stats +0x24`, positive in the data: Eagle `800`, Saker `1900`) by the *un*negated
  row in F931, and by the negated word and negated row (a double negation) in
  F1776. Both put the gun `+forward * word` **ahead** of the centre with the ray
  going backwards. The port put it behind. F1776 negates only the forward row for
  the rear (not the right row as the rear camera does), so the drawn basis is
  mirrored.

**Checked against the original** (`tests/eagle_beam.rs`,
`tests/combat_view.rs::f1776_model_156_draws_in_front_and_external_cameras`,
`tests/combat.rs`): the Eagle wedge is within 1% of the original's pixel count
with the same apex, colour and reach; the Saker front ray is pixel-for-pixel the
original's (286 changed pixels, same rows and spans); the colours for the pulse,
beam, mining laser match; the Eagle's external tick and the mining bulb match.

**Still different (recorded, not asserted):**

- With the muzzle behind the camera (the Eagle's front view; every rear view) the
  original's wedge edges move a few pixels as the gun word changes (left edge at
  row 140: 31 at gun `1300`, 24 at `1400`); the port's barely move. The Eagle's
  front wedge is also skewed a little (left edge at row 140: port 24, original 31;
  right edge: port 297, original 315). With the gun ahead of the eye the two agree
  to 1-3 pixels (gun `1700`). Not traced further: the cause is in the model's
  billboard/near-plane handling for an object behind the observer.
- The Saker's rear ray starts at row 108 in the port and row 114 in the original and
  is one pixel to the right.
- NPC ships' shots are not drawn at all (`Screen::beam` is the player's only). In
  JJFFE F149's loop clears the draw flag right after an NPC's F931, so a pulse
  laser's NPC shot is invisible in the reference too and only beam lasers show;
  not ported.

## Hit flash timing and the model-0xa1 glow (found 2026-11-17, parity-01 audit)

F938 (`ffe.asm:70122`) is ported in full for the player: shield recharge, hull
auto-repair, laser heat cooling, F929's thrust energy and the `+0x10e` hull line
countdown all match the source. Two ship-hit visuals in the draw loop F1536
(`ffe.asm:91262-91340`) are not the original's yet:

- **Model 0x9d flash length.** The original draws it once: F1536 clears
  `+0x151 & 1` as it draws, so the flash lasts one drawn frame. The port holds it
  for `FLASH_SECONDS` = 0.25 s (`ffe_core::npc`). Not changed: one frame at the
  port's 60 Hz presentation would be much shorter than the original's, and the
  original's frame time has not been measured.
- **Model 0xa1 glow.** While `+0x14f != 0` (and `+0x151 != 0`) F1536 first draws
  a copy of the ship as model `0xa1` with random orientation (F1533, `MatBuildYZT`
  with two F1530 draws). `+0x14f` is set to 2 (F935, `ffe.asm:69995/70009`) or 7
  (`ffe.asm:70080`) and counted down by F938's whole-second events, which clear
  `+0x151` bits `0x60` at zero. The port draws no model 0xa1 and does not carry
  `+0x14e`/`+0x14f` for NPCs. Its RNG draws would also shift the shared stream.
  Needs a run of the original with a ship hit to see when it appears before porting.

## Takeoff climb drift: fixed (2026-11-17, parity-04)

`tests/takeoff_replay.rs` (original `--flight takeoff 900`, Ross 154) showed the
port's climb 1.2% slow in speed, its altitude 1% low and F1031's clear 2 frames
early (428, original 430). The cause was the frame: the original keeps the ship in
the planet's **rotating** frame (`+0x57`; here the planet's rows are
diag(-1, 1, -1)), while the port's pad world integrated it in the planet-linear
frame, whose x and z signs are flipped. F601 floors
`(row >> 16) * (tics >> 3) >> 15` per axis, and flooring a negative row differs by
one unit from flooring its negation, so each frame the port added x -11.6757 and
z +0.9979 where the original adds -11.7755 and +0.8981 (0.0998 each; the original's
climb velocity is exactly F601's thrust-only integration, and gravity was not the
cause).

Fixed: `OriginalFlight::begin_pad_takeoff` now turns the ship and the starport into
the planet's rotating frame once (F572), `step_pad` integrates there (thrust,
gravity, the fraction accumulators, the collision scan), and the linear view the
rest of the port reads (`player.motion`, `absolute_position`) is derived from that
state after every frame (`pad_state`/`pad_publish`); `move_pad_bodies` only moves
the planet, so a parked ship turns with it without a carry. The climb's velocity
now equals the original's to within 1 unit per axis through frame 430 and the clear
is one frame early (429; the altitude at the clear is within 0.1%). The replay test
asserts both.

Free flight after the clear (frame 430 on) was up to 1.25% slow (velocity z 3974
against 4018 at frame 500), and that was **not** the frame: `step_scan` ran F1520
on the ship's rows after every frame to take out its landing margin, and the
port's F1519 normalises to 0.992 of unit length (the constant `0x3f800000`), so
the rows it rebuilt came out at 0.985 and the thrust fell 1.5% from the first
frame after the clear (the thrust words were 5700 against the original's 5844
at frame 431). The original only runs F1520 when F611's drift counter goes
negative, which the tick already does. `step_scan` now divides the margin out
instead. The replay's velocity is within 1 unit per axis through frame 899 (z
20370 at frame 899 in both) and the largest speed difference is 0.18%; the test
asserts under 0.5%. The ship still returns to the system frame at the clear while
the original keeps it a child of planet 111; with this fix that has no visible
effect on the speed.

Checked to the harness's 2000-frame limit (parity-05, 17 November): the original
never changes frame in that run (the ship is 2.4 km up, the trace is continuous),
so neither the frame selector the port inhibits (`switch_delay`/`reference_counter`)
nor a pad return is exercised by it, and nothing there contradicts the inhibition.
The clear is one 32-unit altitude quantum early (the port's altitude is 251104 at
frame 429, the original's 251072; F1031's region edge is between them). Past frame
1300, at set speeds in the millions, the lateral velocity drifts by under one unit
a frame (port x 1880 against the original's 1490 at frame 1999 while z agrees within 0.1%): sub-unit
accumulator rounding in a regime ordinary play does not reach.

`tools/reference/headless.c` prints, on stderr only, the player's thrust words,
limits and rows for frames 161-176, 200, 260 and 426-436 when `FFE_PLAYER_DUMP` is set (the
stdout trace and its hashes are unchanged).

## Living planets: what is not there (2026-12-02)

`enhancement-25` (docs/notes/enhancements.md). Still open:

- **Water worlds get nothing.** A planet whose terrain is all at or below sea level has no settlements; a platform city would be the answer.
- **Roads stop at the settlement.** There are no roads between places.
- **Levelled ground is a picture.** Modern levels the drawn ground under a town; the game still collides with the unlevelled ground, so a ship set down in or beside a town can look sunk or floating by some metres (1.4 to 3.5 m of smoothing on the three Hope settlements measured).
- **Airless worlds.** Without air the ground and the buildings do not share depth, so a building behind a hill is still drawn over it. Not seen on a real airless world.
- **Seen only in stills and a replay.** Not flown by hand at speed.
- **Rivers** look like flat dark strips and can end abruptly.
- **Snow** follows latitude only, not altitude.
- **Water** shows a faint speckle at middle distance.
- **Ground on worlds without a starport** is estimated until measured.
- **Some places fall short.** One Earth mining village got no mine yard; some outlying sites fall in the sea and lose parts; building pads are uniform squares.
- **Not explained.** The Moon around Apollonius City looked dark at every date tried; older port-town blocks look pale from about 14 km.
- **Machines.** Vehicles fly fixed sky lanes and do not avoid one another; van, freight, police and utility vehicles and farm and courier drones are simple shapes.
- **Untested.** Whether a settlement's layout changes with the surface detail setting.

## Modern cities after stage 1 (2026-12-07)

- The local test `purchased_buildings_reach_the_modern_surface_frame`
  (`planet_life_view`, `--ignored`) fails its 400,000-vertex budget. It failed
  at the last commit too (707,487); with the town now built on the port's
  formerly bare ground it is about 1.13 million, 923,000 of it bought houses
  and props. The budget has not been raised; instancing is stage 2.
- Stage 2 (2026-12-07): the first frame of a city still takes about 0.1 s, and
  in the window its buildings fill in over the next few frames.
- At 1920 x 1080 on an RTX 3090 the benchmark's median frame is about 30 ms with
  or without the city, so 60 FPS is not reached in the test renderer; the time
  is mostly the port's own parts (about 27,000 triangles rebuilt each frame), the
  ground and the sky. The window has not been timed.
- City meshes are lit flat at night, and the port's main hall is very dark
  beside a bright pad (stage 3).
- The bought car is boxy, and flying cars are small and sparse in wide views.
- Seen in a test harness at the Hope port only. Not played.

## Modern graphics (open, 2026-12-04)

- The Elite Dangerous hyperspace tunnel looks brighter than in Classic (the
  renderer's automatic exposure brightens it by up to 1.7 times).
- Over that tunnel the red countdown is hard to read, and the speed and
  destination readouts stay on screen where Classic hides them.
- Low passes over a procedural city run at about 41 FPS on an RTX 3090.

## Accurate Earth (2026-12-06)

- The sea floor is made up from the distance to the coast, not surveyed.
- The map is 4096 x 2048 (about 10 km a cell), so small islands, lakes and
  narrow straits are missing or blocky close to the ground; terrain below the
  map's detail is the original's noise.
- Starports are moved a few km inland where the real city is on the coast
  (Sydney, San Francisco, New York); the map cannot hold a harbour.
- Modern's orbit globe shows a soft blue halo along coasts, and the desert and
  forest bands step where the map's latitude belts meet.
- Classic from very close in uses model 128's own lit haze, which whitens the
  middle of the disc; the original terrain does the same on that model.
- Not flown by hand: landing and collision near London are covered only by the
  engine sharing the same height function as the picture.

## Factory, slum and housing models (2026-12-06)

- The platform and road pack (`sci-fi-platform-road-pack`) is not used: its pieces
  are 28 to 150 m long curved road slabs and a 25 m pylon, which the road planner
  cannot lay. Its textures are in `assets/new` if a use is found.
- Houses are placed on the outskirts only, not along streets, and face the way
  the outskirts bend; they are not seen in a lit in-game frame yet.
- The factory's own textures are missing from its file; it is painted flat by
  material name. The slum tower's ground slab is part of the model.

## Built-in intro (2026-12-06)

- The flight is plain: one ship, no traffic, no commentary, no scene cuts. It
  ends on a low pass over the port rather than a landing.
- In the test harness Modern's mid-range Earth (1 to 1.6 radii) shows blocky coasts
  because the streamed tiles are coarse at the harness's view width; the game uses
  the window's width, so it should be finer. Not checked in the game.

## Launcher and Elite II loading (2026-12-08)

- Fixed 2026-12-08 (audit AUD-16): `ffe_content::fe2_intro::material` overflowed
  (`record.wrapping_sub(1) * 16`) when a colour record was 0, so a debug build
  panicked while loading an Elite II folder. Record 0 now takes the default grey
  explicitly, as a release build already did; a unit test covers it.
- The launcher's art download, its cancel and resume, and the update install
  have not been run against the network.

## Modern landing zones and solar farms (2026-12-08)

- Seen in a test renderer only, which draws no terrain under the world with air.
  Not played.
- A landing zone is 56 m long and takes its height from the ground at its middle,
  so on a slight slope an end may float or sink.
- The zones are scenery: no collision, and nothing lands on them.
- Panels do not turn to follow the sun.
- An executable built before this change refuses the new `props.bin` (more than
  64 pictures), so the game and `asset.bin` have to be updated together.

## Modern city blocks and lots (2026-12-08)

- From the air residential gardens still read as open grass: nothing fences them,
  and their trees and sheds are small.
- Where side streets stop short of each other there is no block, and the ground
  behind the street fronts stays empty.
- The vertex budget test (`purchased_buildings_reach_the_modern_surface_frame`)
  is further over: about 1.31 million against 400,000.
- The frame-time cost of the extra buildings is not measured.
- Seen at the Hope port in a test renderer only. Not played.

## Port audit fixes (2026-12-08)

- The hyperspace charge's sound keeps playing while the game is paused; the
  countdown itself stands still.
- Modern on DirectX 12 (used when Vulkan is missing) takes much longer to start,
  because its shaders are compiled with the older compiler.
- Recovery from a lost GPU device has a test for the report of the loss only; it
  has not been tried on a real driver reset.

## Modern station and model art (2026-12-08)

- A station hull reflects a generated sky and the nearest planet only, not
  ships, the star's disc or other parts of the station.
- Station models 72, 73 and 80 have no FFED3D hull in the local art and show the
  port's own plain ring.
- FFED3D `MODELS/65/model.x` and `66/model.x` cannot be read ("MSZIP inflate
  failed"). Found while checking the undercarriage; not changed.

## First Encounters intro in Modern (2026-12-08)

- Checked in a test renderer only, not watched in the game window.
- The red planet is darker and smoother than the original's, and has no surface relief.
- The blue planet is Sol's Earth, so its coasts and clouds differ from the original's world.
- The 2 to 4 frames a second once noted for the earlier built-in Frontier intro
  was of the flight that the shot-for-shot staging replaced.

