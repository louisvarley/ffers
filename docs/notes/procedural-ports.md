# Procedural surface ports

The Modern city builder plans the port first, in metres around the original
starport pose. The town planner receives the apron, building yards,
approaches, retained biodomes and crater footprint as exclusions. The
renderer grades the visible terrain around the same port pose. Port planning
and presentation use the station seed and have no simulation RNG inputs.

The renderer paints the original F650 berth numbers, draws a welcome board
beside each usable surface berth, and leaves the landing position fixed.
Settled ports use hexagonal pavement. Frontier ports use square pavement,
and advanced ports select between the two by seed. The pad apron is sized
against a 30 m ship and tightened where original berth centres are close.

| Sample | System code | Body and port | Setup |
|---|---|---|---|
| Frontier terminal | 111449879 | Merlin, Sirocco Station | Preview with `FFE_PORT_TIER=frontier`. This is a test override of Sirocco's native Settled profile. |
| Advanced terminal | 44341016 | Earth, London | Native Advanced profile |
| Airless crater | 44341016 | Moon, Apollonius City | Enclosed lift site |
| Hot crater | 514062094 | York's Legacy, Fort Andrewson | Enclosed lift site on a 934 K world |
| Reported landing site | 514062094 | New Brazil, Ashfieldville | Set `FFE_PORT=1` |

Run the existing GPU capture with the local verified cache and art. For
example, this captures Ashfieldville from above and near ground level.

```powershell
$env:FFE_SYSTEM = '514062094'
$env:FFE_BODY = 'New Brazil'
$env:FFE_PORT = '1'
$env:FFE_QUICK = '1'
$env:FFE_VIEWS = 'overview:950,740,3.4,0.5,0,0;low:260,22,3.4,0.5,0,0'
$env:FFE_SHOT_DIR = (New-Item -Force -ItemType Directory .cache/port-review/ashfieldville).FullName
cargo test -p ffe-rs --test city_look_view -- --ignored --nocapture
```

Set `FFE_PAD=1` to centre the camera on the first actual docking berth. For
an enclosed site clear `FFE_PAD`, set `FFE_CLOSED=1`, set `FFE_PORT=0`, and
select the body from the table. The capture uses the same station renderer as the game.

## Reference differences

- The original traffic table supplies each port's berth count and positions.
  The Modern generator does not add landable berths or change lift docking.
  Enclosed sites have the original lift and a raised rim around the site.
- The hub uses locally available role-compatible art or procedural
  building geometry. Current service vehicles are static. The yards use a
  simplified cargo gantry, fuel pipes, barrels and container stacks.
- The rock uses dark spoil and seeded green runoff staining. Reflective
  waste ponds and a dedicated volcanic biome with lava are future work.
- The reference images show heavily detailed hangars, lighting, and cracks
  in the apron. Current detail comes from lower-detail meshes and the
  existing concrete textures, with seeded cracks and paint wear tied to grime.

## Asset provenance

The advanced control tower uses TankStorm's CC BY 4.0 **SciFi building_107**.
The [release asset manifest](../../assets/Ports/README.md) records
the source and conversion. The port reuses the local cargo kit and the existing CC0 [pad concrete](../../assets/Materials/README.md). The cargo
kit inputs are listed in [the bake script](../../tools/bake-cargo.py).
The asset MCP located Poly Haven's
[Concrete Floor Worn 001](https://polyhaven.com/a/concrete_floor_worn_001)
(CC0) as a candidate. The existing pad material already covers that role.
Giimann's [Structure 004](https://sketchfab.com/3d-models/sci-fi-structure-004-63600e4c344d4a4bbe65bd1274be5b00)
and [Structure 003](https://sketchfab.com/3d-models/sci-fi-structure-003-875f40a0d6154f908cae8dba6fb9f464)
are paid listings marked NoAI and were excluded under the project's asset rules.

## Additional model shortlist

The Sketchfab asset MCP checked the owner's follow-up links. Published model
licenses and download availability are independent of whether an art source
fits the game's scale or performance budget.

| Candidate | Finding |
|---|---|
| [San Francisco control tower](https://sketchfab.com/3d-models/control-tower-san-francisco-96e0b2ef0b784a48968634583617d208) by Lucas Sobral | Downloadable, CC BY 4.0, 86,168 faces. Reviewed as an alternative tower. |
| [Low Poly Watch Tower](https://sketchfab.com/3d-models/low-poly-watch-tower-e690922d480346828a4f536400b9aa43), [Big Radar Tower](https://sketchfab.com/3d-models/big-radar-tower-fc7769e3fc5243259b48949297a81747), and [Giimann's Factory](https://sketchfab.com/3d-models/factory-1ea39cd145f841fda6c2b12bc325a7c4) | Sketchfab does not offer a public download for these listings. |
| [Cybernetic Factory](https://sketchfab.com/3d-models/cybernetic-factory-daae55c1f49a4911925e20a4779796e2), [Drink Factory](https://sketchfab.com/3d-models/drink-factory-2aff036264bf44829983ad4b7e9c413f), [Solar Panels](https://sketchfab.com/3d-models/solar-panels-792ee69625a04ed2ab52de807ca88077), and MRowa's apartment packs | Downloadable, CC BY-SA. The [Level Three pack](https://sketchfab.com/3d-models/apartment-houses-level-three-pack-348790d23d1f4ba5af9c6a489460f288) has a corrected model URL. |
| [Ural hover truck](https://sketchfab.com/3d-models/ural-4320-anti-gravity-hover-truck-c7e396fae5dd4a36a29ced8a7353b8fe) by s.probka and [Cyber Vehicle](https://sketchfab.com/3d-models/cyber-vehicle-27674d0e2429461fa5604d598bf97ae5) by Alt | Downloadable, CC BY. The truck is the lighter model at 19,928 faces. |
| Dystopian Police Car, Futuristic Flying Car, Cyberpunk Flying Taxicab and Bukhanka | No public downloads. The Futuristic Flying Car listing carries an Editorial licence. |
| [Scifi Drone 1.1](https://sketchfab.com/3d-models/scifi-drone-11-dd21953e81a24bd385d16eaf0c6a8ae7) by Javier Martín Hidalgo | Downloadable, CC BY, 8,512 faces. The linked iggy-design drones are unavailable as public downloads. |
| [Lunar rover from Moon](https://sketchfab.com/3d-models/lunar-rover-from-the-movie-moon-80030560a5a84b67903ff705291445b7) by Watndit | Downloadable, CC BY on the listing, 245,047 faces. The listing explicitly recreates a film vehicle, so it was excluded. |
| [Scifi Building 1](https://sketchfab.com/3d-models/scifi-building-1-0ae51cf0fd21473a98a26207cbc932df), [Neon Challenge blockout](https://sketchfab.com/3d-models/neon-challenge-scifi-buildings-blockout-52977a33319d403b82857e4512ea3486), [Flat Cyberpunk Buildings](https://sketchfab.com/3d-models/flat-cyberpunk-buildings-4bb54f9833d0412a8fcf01bc3ba26ffe) | Downloadable, CC BY. The remaining linked TankStorm buildings and Anima Z houses are unavailable as public downloads. |

## Terminals and Earth landmarks

Open-air ports in unsealed climates use the
licensed airport terminal with its source textures. The mesh excludes the
source apron. The planned terminal apron receives the service roads, which
stop before the building footprint. The terminal lot sets its size and facing.
Terminal loading
strips carry container stacks beside the terminal, and freight yards hold
additional stacks and barrels. Isolated fittings have no individual paving.
Welcome boards account for fitted and procedural building footprints.

Earth's London, Paris, and New Moscow use the Palace of Westminster, Eiffel
Tower, and Ivan the Great Bell Tower respectively. They use local city
placements near their ports and reserved ground. The assets depict the real
landmarks. Their positions are chosen for the game's city layout.

The supplied Eiffel Tower listing offers a CC BY download with 544,435 faces.
The shipped Eiffel Tower uses a 496-face alternative. The supplied Ivan tower
is CC BY-NC-SA and the supplied Westminster is editorial with no public
download. The alternatives used here are licensed under CC BY 4.0.
See the [release asset manifest](../../assets/Ports/README.md).

Procedural city technology parcels also select Daniyal Malik’s Scifi Building 1
for a subset of lots. The choice uses the parcel’s generated coordinates and
stays inside its planned footprint.

## Raised landing pads

Open pads use a stepped metal skirt set into a shallow excavation of the
visible terrain. The deck still meets the original docking pose. Six amber
beacons mark each perimeter, with blue edge markers between them. The number
and approach arrows face the primary road connection. The approach has
amber edge lines, a dashed centreline, and a ramp aligned with the pad edge.

Service roads between pads are raised roadways too: the deck is carried at
the pads' own height, and both edges are graded down to the ground in a
smooth bank. The bank is deepest beside a pad's excavation and shrinks to a
low shoulder where the road meets the levelled ground, and its toe never
cuts into the terrain. Roadside lamps stand on the bank. The deck's dip
towards a pad is eased, so the profile reads as a ramp rather than a crease.
