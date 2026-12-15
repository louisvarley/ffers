# Documentation map

Use the section that matches the task. Search longer notes and records by
heading, Rust symbol or decision ID before reading.

- Owner decisions: [scope and working rules](../CLAUDE.MD#1-project-goal-and-working-rules),
  [graphics](../CLAUDE.MD#4-classic-and-modern-graphics),
  [audio](../CLAUDE.MD#audio-decision),
  [verification](../CLAUDE.MD#verification-principles).
- Project commands: [build](../README.md#building-from-source),
  [tests](../README.md#tests), [packaging](../README.md#packages-and-releases).

## Records

| Document | What it is |
|---|---|
| [DEVIATIONS.md](DEVIATIONS.md) | The register of intentional differences from the source (SIM/EXP rows). |
| [KNOWN_ISSUES.md](KNOWN_ISSUES.md) | Known source and reference issues, and the bug policy. |
| [ACCEPTED_PARITY.md](ACCEPTED_PARITY.md) | Parity items closed as about 95% close to the original, with the gaps left on purpose. |

## Reference, formats and conventions

| Document | What it is |
|---|---|
| [REFERENCE_HARNESS.md](REFERENCE_HARNESS.md) | How to add a differential test against the executed JJFFE. |
| [../tools/reference/README.md](../tools/reference/README.md) | The local oracles and how to run them. |
| [MODEL_COMMANDS.md](MODEL_COMMANDS.md) | The F1772 model opcode map and the Rust coverage. |
| [FORMATS.md](FORMATS.md) | The content cache contract and the model helper semantics. |
| [ARCHITECTURE.md](ARCHITECTURE.md) | The workspace design and determinism rules (partly the original proposal). |
| [GAME_FILES.md](GAME_FILES.md) | The supplied releases: every file, size and hash. |
| [CONVENTIONS.md](CONVENTIONS.md) | Code conventions: errors, numerics, budgets, process. |
| [GRAPHICS_PERFORMANCE.md](GRAPHICS_PERFORMANCE.md) | The frame budget and the rules for keeping 60 FPS: measure, reuse buffers, batch draws, bound shader loops. |
| [CONTROLS.md](CONTROLS.md) | The Modern and Classic bindings and the input routing audit. |
| [NAVIGATION.md](NAVIGATION.md) | Systems, maps and the autopilot as the player uses them. |
| [LEGAL.md](LEGAL.md), [TAKEDOWN.md](TAKEDOWN.md) | The project's legal stance and the rights-holder contact. |
| [LGPL.md](LGPL.md), [THIRD_PARTY.md](THIRD_PARTY.md) | The LGPL-2.1 synthesiser crates and how to relink them; every linked crate's licence. |
| [evidence/](evidence/) | Captures and runs that back the notes, one folder per topic. |

## Subsystem notes (`notes/`)

Each note maps the original routines to the Rust and records what is verified.

**Release and verification:**
[playthrough](notes/playthrough.md).

**Flight and physics:**
[physics](notes/physics.md),
[player](notes/player.md),
[thrust](notes/thrust.md),
[frames](notes/frames.md),
[collision](notes/collision.md),
[collision-shapes](notes/collision-shapes.md),
[docking](notes/docking.md),
[autopilot-source-audit](notes/autopilot-source-audit.md),
[hyperspace](notes/hyperspace.md),
[time](notes/time.md),
[dust](notes/dust.md),
[views](notes/views.md).

**The galaxy and its systems:**
[galaxy-table](notes/galaxy-table.md),
[sysgen](notes/sysgen.md),
[name-generation](notes/name-generation.md),
[objects](notes/objects.md),
[object-system](notes/object-system.md),
[terrain](notes/terrain.md),
[rings](notes/rings.md),
[galaxy-map](notes/galaxy-map.md),
[system-map](notes/system-map.md).

**Models and drawing:**
[animation](notes/animation.md),
[beams](notes/beams.md),
[child-models](notes/child-models.md),
[curved-surfaces](notes/curved-surfaces.md),
[fills](notes/fills.md),
[lines](notes/lines.md),
[polygons](notes/polygons.md),
[text](notes/text.md),
[textures](notes/textures.md),
[thrusters](notes/thrusters.md),
[palette](notes/palette.md),
[display](notes/display.md).

**Cockpit and screens:**
[cockpit-dashboard](notes/cockpit-dashboard.md),
[console](notes/console.md),
[labels](notes/labels.md),
[scanner](notes/scanner.md),
[message-log](notes/message-log.md),
[prefs](notes/prefs.md),
[station](notes/station.md),
[intro](notes/intro.md),
[frontier-intro-shots](notes/frontier-intro-shots.md),
[death](notes/death.md),
[gameover](notes/gameover.md).

**Gameplay:**
[combat](notes/combat.md),
[npc](notes/npc.md),
[equipment](notes/equipment.md),
[market](notes/market.md),
[mining](notes/mining.md),
[missions](notes/missions.md),
[broken-missions](notes/broken-missions.md),
[mission-scripts](notes/mission-scripts.md),
[journal](notes/journal.md),
[legal](notes/legal.md),
[rank-and-fines](notes/rank-and-fines.md),
[ship-names](notes/ship-names.md),
[persistence](notes/persistence.md).

**Sound, media and tools:**
[sound](notes/sound.md),
[sound-cues](notes/sound-cues.md),
[music](notes/music.md),
[cd-media](notes/cd-media.md),
[launcher](notes/launcher.md).

**Built-in features**

[Classic and Modern features](notes/enhancements.md),
[adding enhancements](notes/adding-enhancements.md).

Plan:
[station-interiors](notes/station-interiors.md) — Modern station interiors;
[editable-art](notes/editable-art.md) — the PNGs the owner can repaint;
[bevy-migration](notes/bevy-migration.md) — Bevy rendering inside the Modern engine.
