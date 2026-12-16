# Graphics performance: the frame budget and the rules

Target: a steady 60 FPS at 1080p on a mid-range card, 30 FPS as the floor.
At 60 Hz with FIFO vsync a frame over 16.7 ms misses the next refresh and
shows at 30 FPS, so the p99 and the worst frame matter as much as the median.
Presentation only: nothing here may change the simulation, its saves or its
random numbers.

## The budget

The stage budgets must add up to inside one 16.7 ms frame, with headroom for the
operating system. The total below is 15.5 ms, leaving 1.2 ms spare.

| Part | Where it happens | Aim |
|---|---|---|
| Simulation and screen build | `ffe-rs` (`Screen::draw`, model execution, settlement planning) | under 3 ms |
| World to scene | `modern3d::scene` (faces to GPU batches) | under 2 ms |
| Encode and upload | `ffe_render::encode_scene` (pack vertices, buffers, passes, colour uploads) | under 1 ms steady state |
| GPU execution | `ffe-render` passes (shadow, opaque, atmospheres, volumes, bloom) | under 8 ms |
| Presentation | `modern_present::WindowSurface::draw`, panel, text, HUD | under 1.5 ms |

These are the aims that matter for 60 fps. An older table (5, 3, 3, 8 and 2 ms,
21 ms in total) could not hold 60 fps even when every stage met its own number.

Measure in the same session you compare, and record the scene, resolution,
quality preset and card. A number without those is not evidence. Judge the p99
and the worst frame against 16.7 ms, not only the median.

## Measuring

- `FFE_PROFILE_MODERN=1` prints `MODERN ms scene ...` (scene build, then GPU
  submit and readback), `MODERN GPU ms encode ...`,
  `MODERN live ms scene+submit ... compose+present ...` for the window, and
  `MODERN uploads ...` for the colour-map uploads of each frame (count, texels
  resampled, and which array each went to).
- `cargo test --release -p ffe-rs --test city_bench -- --ignored --nocapture`
  reports median/99th/worst for game draw, scene build, encode and GPU wait on
  a fixed approach to Hope. `FFE_NO_CITY=1` flies the same path without the
  settlements; `FFE_SHOT_DIR=<dir>` writes pictures.
- For a look change, compare two runs of the same picture: the bench fixes the
  animation time (`Gpu3d::set_time`) and `FFE_MODERN_GRADE=off` removes the
  eye's time-dependent adaptation, which makes the captures byte-identical
  (verified 2026-12-09, far and low shots). Diff the PPMs to see exactly what
  a shader change did, and nothing else.
- `write_modern_3d_capture` in `main.rs` times ten frames of the 3-D view.
- Prefer a capture or replay test for the picture: a change is accepted when
  the same frames come out (apart from documented, intended differences).
- Do not run other `cargo test` jobs during a benchmark: the timings include
  the load (the 2026-12-15 p99 jump was caused this way).

## Rules for new graphics work

1. **Measure first, then change one thing.** Keep the before/after frame times
   in the handoff or the pull request, and say what was not measured.
2. **Never allocate GPU resources per frame.** Use `FrameBuffer` (in
   `ffe-render`) for draw lists that change each frame, and keep pipelines,
   bind group layouts and static meshes in the renderer. `queue.write_buffer`
   into a kept buffer instead of `create_buffer_init`. Writes are ordered on
   the queue, so overwriting a buffer the previous frame still reads is safe.
3. **Bind exactly what the shader reads.** A shader that uses `arrayLength` of
   a storage buffer must be bound to the uploaded range
   (`FrameBuffer::binding`), not the whole kept buffer: its spare capacity would
   count as elements. This exact bug made local and companion lights vanish.
4. **Cache what did not change, and keep the working set resident.** Bind
   groups, background textures, retained meshes, index patterns, mip levels,
   station screens and the intro banner are all cached for a reason. Invalidate
   on identity (buffer reallocated, art id changed), not on time. A steady frame
   with an unchanged view uploads nothing: a non-zero steady upload count in
   `MODERN uploads` is a bug to fix, not a cost to accept.
5. **Index, do not scan.** Per-batch lookups in `modern3d::scene` and map
   layers in `upload_maps`/`upload_colour_maps` should be hash or bucket
   lookups, not a pass over the scene for every entry. Linear scans turn into
   O(objects x faces) in a city.
6. **No heap allocation or full-size scratch in a per-face, per-texel or
   per-upload loop.** Reuse scratch vectors, and prefer `SmallVec` or an arena for
   the 3-4 corner faces that `Solid` holds. Resample in 8-bit integers, not a
   full-resolution `f32` copy (the 2026-12-15 resampler needed 16 bytes a source
   texel).
7. **One draw per mesh, not per instance.** Keep instances of a mesh
   consecutive (`RetainedDraw`) so they draw as one instanced call. Budget:
   under 300 city draw calls.
8. **Batch by pipeline and keep render passes long.** Adjacent batches that
   share depth stay in one pass so MSAA attachments are not stored and
   reloaded. Do not split a pass without measuring it.
9. **Keep shaders bounded.** Loops over scene objects (occluders, lights),
   raymarch steps (atmospheres, volumes) and star-field layers must scale with
   on-screen size, not with the count in the scene. Prefer a precomputed value
   (vertex AO, baked noise, a cached sky cube) to a per-pixel evaluation.
10. **Quality settings must actually remove cost.** Every dear effect
    (MSAA, shadows, bloom, supersampling, occlusion) needs a switch that lowers
    real GPU work, and a sub-native render scale for cards that cannot keep up.
11. **Budget uploads, and keep the frame thread for drawing.** Decode, mip
    generation and mesh building belong on workers. City art already goes through
    a per-frame budget (`CITY_TEXTURES_A_FRAME`), because only retained meshes use
    it and they are skipped until their layer arrives. Ordinary colour maps have no
    budget yet: triangle faces name them directly, in several packed encodings, so a
    budget needs every consumer of a layer to tolerate a missing one first (faces
    with a missing layer are now skipped, not drawn with a stand-in number).
12. **Presentation is a cost too.** Upload only changed regions, skip the
    upscale when the logical frame did not change, and draw static dashboard
    parts once.
13. **Ship art at its runtime size.** Source textures are resized and mipped
    once, when the asset pack is built (`ffe-tools pack-assets`), not on each
    launch or each upload. Runtime resampling is a fallback, and it is counted in
    the profile so it stays visible.
14. **Use compressed colour formats where the adapter supports them.** Block
    compression (BC on desktop) cuts the memory and upload bytes of colour art by
    about four times. Uncompressed RGBA8 stays as the fallback, and every format
    path is tested.
15. **Size the working set to the view.** The array holding a frame's art must
    be able to hold every map the view draws. If it cannot, that is a capacity
    decision to take in the open with its memory cost, not a silent eviction
    loop. A layer in use this frame is never evicted for another map.
16. **Know where a layer number is packed.** The shader reads the grass and
    paving detail layers from 6-bit fields, so those maps must sit below
    `PACKED_DETAIL_LAYERS` (64); the renderer places them first and keeps them
    there. Other packed fields are 8-bit (`LARGE_BASE` plus the large layers stays
    under 256). Raising a layer count means checking every packed field.

## Checklist for a new Modern feature

- [ ] It is presentation only; the simulation and saves are untouched.
- [ ] It has a quality switch if it costs more than a fraction of a millisecond.
- [ ] Its per-frame data goes through a `FrameBuffer` (or an existing cache).
- [ ] Its per-object work is indexed or bucketed, not a scan per object.
- [ ] Its shader loops are bounded by screen size, with a cheap path far away.
- [ ] It adds no per-face `Vec` allocation (or it reuses one).
- [ ] Its textures are shipped at runtime size, or its runtime resampling is counted.
- [ ] Draw calls are batched by mesh/pipeline; the pass count did not grow.
- [ ] `FFE_PROFILE_MODERN=1` and the city benchmark were run before and after,
      with no other load, and the p99 is inside the 60 fps budget.
- [ ] A capture or replay shows the intended picture (and no unintended change).
- [ ] `cargo test -p ffe-render` and the affected `ffe-rs` tests pass; strict
      Clippy is clean.

## Findings and changes (2026-12-16)

Measured on an RTX 3090 at 1920x1080, release build, `city_bench` flying the Hope
approach. `FFE_BENCH_PIPELINED=1` keeps up to two frames in flight, as the window
does, and so reports what a player sees. The default mode waits for every frame and
adds the stages together.

| Case | Frame median | 99th | Notes |
|---|---|---|---|
| No settlements, waiting each frame | 22.7 ms | 31.9 ms | game 2.5, scene build 5.6, encode 4.8 |
| No settlements, pipelined | 12.4 ms | 17.9 ms | CPU-bound; the GPU is not the limit |
| Settlements, full-detail props | 37.8 ms | 653 ms | about 59M vertices, 19.9M triangles drawn |
| Settlements, generated low meshes, pipelined | 16.6 ms | 224 ms | about 11.3M vertices, 4.0M triangles |

- **GPU time is 4 to 7 ms, not 19.** `FFE_PROFILE_MODERN=1` prints `MODERN gpu total ...` with
  the time of the shadow pass, each scene pass, the temporal filter and bloom (timestamp
  queries, `gpu_timer.rs`; needs `TIMESTAMP_QUERY` and `TIMESTAMP_QUERY_INSIDE_ENCODERS`, and
  the profile blocks on each frame). The same frames read 4 ms or 33 ms depending on the
  card's clock state: a benchmark that leaves the GPU idle between frames sees it
  downclocked. Judge GPU time pipelined, or by the minimum.
- **Judge frames pipelined.** The window overlaps CPU and GPU, so a frame costs about the
  larger of the two, not their sum.
- **The city cost was the art.** Props under `assets/Props` are bought high-detail models
  (a house is about 14k triangles, a factory 66k) and every house beyond the nearest few
  was drawn at full detail out to 6 km. Squares of 400 m held 0.5 to 3.9M vertices. One
  merged mesh (3.95M vertices, 271 MiB) exceeded the GPU's 256 MiB buffer limit and
  aborted the run; chunk meshes are now split at 499,998 vertices
  (`Shape::meshes`), and the renderer skips, with a log line, any retained mesh larger than
  the device's `max_buffer_size`.
- **`ffe-tools prop-lod`** writes `lod/low.obj` and `lod/low.mtl` for each heavy prop and
  names it as `low_mesh` in its `model.toml`. It uses meshoptimizer's attribute-aware edge
  collapse per material, so materials never merge, with `Permissive` collapses (flat-shaded
  hard-surface models have a separate normal and UV on every face, which would otherwise
  lock every collapse). For each prop it tries the tightest error limit (0.03 of the
  model's extent, doubling to 0.3) that reaches about 12% of the triangles (300 to 6000),
  first free and then with the corners on the model's bounds pinned, because the game
  scales and centres a model from its own bounds. Results that move the bounds by more than
  0.5% are refused, and such props (`cabin-1`, `cabin-2`, `pod-0`, `tank-process`) keep full
  detail. It is deterministic; run `ffe-tools prop-lod --dry-run` to see the effect. Props
  under 2000 triangles, and props that already name a `low_mesh`, are left alone (`--force`
  redoes them). Check the result by eye before a release: the error limit is relative to
  the model, and a looser limit means a rougher shape.
- **Arrival is spread over frames while streaming** (`stream_city_art(true)`, used by the
  window near settlements and by the benchmark): retained city meshes go to the GPU at most
  24 MiB a frame, nearest first (`MESH_UPLOAD_BYTES_A_FRAME`; one frame had uploaded 508 MiB
  in 97 ms), and every map's resampling and mip chain is built on up to three worker threads
  (`prepare.rs`), the map being left out of the picture until it is ready instead of
  stopping the frame for about 5 ms (tiny map) to 100 ms (4096 source). City atlases are
  made at 2048 at most, which is the size of the large array they land in. Worst encode
  frame in the Hope approach: 3.6 s before, 0.27 s after.
- `meshopt` (MIT, builds its C++ through `cc`) is a dependency of `ffe-tools` only, not of
  the shipped executables, so `tools/third-party.py` does not list it; credit it with the
  release notes.
- **Open from this work:** the 1.8 s the game spends building a town's geometry the first
  time it appears is still on the frame; the draw still sends about 4M triangles; the low
  mesh is the only level beyond full detail (a second, coarser level and smaller textures
  for the farthest squares are next); the prop licences must be checked before derived
  meshes ship; the pipelined no-settlements run was 12.4 ms median at first and 6.6 ms in
  the last run, so repeat a measurement before trusting a small difference.

### Texture copies, presets and dynamic resolution

- `ffe-tools texture-tiers` writes `name_2048.png`, `name_1024.png` and `name_512.png` beside
  every texture under `assets/Props` and `assets/Cargo` that is larger, and lists them under
  `texture_tiers` in manifests that declare `maps`. It is idempotent (a copy newer than its
  source is skipped) and is part of adding art. The originals stay as the masters. At run time
  `ArtSource::smallest_copy` picks the smallest copy still big enough for the map being built
  (the atlas cell, or 2048 for cargo), so a 4096 file is read only when no copy exists.
- Quality presets (Low, Medium, High, Ultra) already existed; they now also set the 3-D view's
  size (`Detail`: 0.5x, 0.75x, 1x, 1.5x, 2x) and `Dynamic` (off, hold 60, hold 30). Low and
  Medium hold 60 fps. `DynamicScale` (`quality.rs`) looks at the time between frames over 24
  frame windows, steps the size down 1.0 to 0.5 when late, tries a step up after 4 s of kept
  time and doubles that wait (to 32 s) after a failed try. The temporal filter is off while
  the view is not drawn at its own size.
- `Textures` (512, 1024, 2048; `textures=` in `display.cfg`) caps the city texture tier
  (`TEXTURE_CAP` in `modern3d.rs`); Low uses 512, Medium 1024, High and Ultra 2048.
- Large-array maps are now prepared on the worker threads too (they were 90 ms stalls), and a
  town's paving is moved to the port's ground on a worker (`raise_on`, a third of the cores):
  the 1.6 s arrival stall is gone and the town shows its unmoved paving until the moved one is
  ready. The benchmark takes `FFE_BENCH_SIZE=3840x2160` and `FFE_BENCH_FRAMES=900`.
- Measured (RTX 3090, Hope approach, pipelined): 1080p median 16 ms, p99 about 35 ms, worst
  frame 150 ms (was 204 ms p99 and 1.7 s worst); 4K median 17 ms. Close to the port the frame
  was 22 ms and the GPU's main pass is about 10 ms.
- The port's pavement (roads, banks, pad slabs, paint, numbers, yards) is a `PavementCache`
  (`modern_station.rs`): built once in the port's own space, then each frame every face is set
  in view with the port's pose (positions by `point`, normals turned and normalised, flipped
  for a mirrored pose). The key is the whole `PortPavement`, the seed, depth, model, the cargo
  kit's first map and the pads in port space (within 50 mm, since they come back from view
  space with wandering low bits). The street lamps are not in it: the build notes where each
  stands (`LampSite`) and each frame one retained `MeshInstance` per lamp is made from the
  shared lamp mesh (`modern_props::port_street_lamp_mesh`: `lamp-road`, `lamp-post` or
  `lamp-kloworks`, one mesh per model and paint, the same swap and prop shading a town's lamps
  use, so the lens glows after dark in the shader). Their lights are made each frame from the
  sites with the exact hour and the 1 800 m gate. The hour never rebuilds the paving (only the
  stand-in lamps drawn when no lamp model is installed are cached by hour, in 32 steps).
  Tests: `a_cached_pavement_matches_the_one_built_in_view_every_frame` (turned, scaled and
  mirrored poses) and `cached_street_lamps_are_retained_meshes_standing_where_the_model_would`
  (real lamp model: each instance puts the mesh's vertices where the model's triangles stood,
  three hours, one build). `station_draw` fell from about 3 ms to 0.25 ms; close to the port
  the median frame went from 22.5 to about 19.5 ms and scene build from 8.3 to about 7 ms.
  Moving the lamps to instances changed nothing measurable here (six lamps, about 600
  triangles). Faces keep their order (later faces sit nearer in the depth test, which is what
  lets paint show on concrete). With `FFE_PROFILE_MODERN=1` a rebuild prints
  `MODERN pavement built`; one build per visit is expected.
- Background threads (the map preparers and the town levelling, `ffe_render::lower_thread_priority`)
  now run below normal priority on Windows, so the frame's own threads are not left behind them.
- The arrival hitch (a frame of 70 to 140 ms in the city benchmark, step 335) was
  `tile_features` (`modern3d.rs`), the vegetation scatter: the calling thread did its share in
  about 13 ms, then `std::thread::scope` waited about 55 ms for a helper thread created that
  frame but not yet scheduled. It now runs on rayon's persistent pool (`rayon` 1.12, MIT or
  Apache-2.0; listed in `docs/THIRD_PARTY.md`), the finds merged in tile order as before. The
  worst scene build in the benchmark fell from 106 to 140 ms to 30 to 64 ms; what is left on
  that frame is real one-off work (the scatter about 10 ms, the pavement's second build about
  8 ms, the replacement meshes).
- Profiling the steady frame near the port (CPU only: `FFE_PROFILE_MODERN=1`; the GPU timer is
  now its own switch, `FFE_PROFILE_GPU=1`, because it waits for the GPU every frame and made
  the CPU profile run unpipelined). `encode_scene` prints a `MODERN encode stages` line. Median
  of the last 120 frames, ms: map closing 0.5, colour upload 1.4 to 1.9 (p90 5.6, the large 2048
  maps arriving as the camera moves), solar shadow 1.6, setup 0.5, batches 2.2, passes 0.15.
  The shadow list was every triangle in the scene, including about 25 000 flat pavement faces:
  faces lifted by a pad depth are now receivers only (`solar_shadow`), which took the CPU part
  to about 0.25 ms and the GPU shadow pass from about 2.0 to 1.2 ms. Near the port the median
  frame went from 19 to 20 ms to 16.6 to 19.3 ms; the whole run's median is about 13 ms.
  What is left is a sum of small parts: game draw 4, scene build 6.5, encode 6.3. The port plan
  that `screen.rs` rebuilds every frame was measured and is not one of them: 0.13 ms in all, so
  it is not cached. Of the 3.8 ms in `draw_modern_world`, 1.8 ms was the planet's terrain
  `select`: 0.9 ms the tile stream choosing its cover, 0.7 ms ray-casting about 300 river points
  onto the ground every frame, 0.1 ms the tile instances. The river points are now remembered
  with the tile that holds them (`ActiveBody::draped`) and found again only when that tile leaves
  the cover, which took the rivers to about 0.1 ms. The next candidates are the tile stream's
  selection (0.9 ms), `draw_station` outside the plan (about 1.6 ms), the colour upload and the
  batches.
- Orbital stations (`crates/ffe-rs/tests/orbit_bench.rs`; `cargo test --release -p ffe-rs --test
  orbit_bench -- --ignored --nocapture`, `FFE_BENCH_STATION=0|1|2` picks one of the starting
  system's three, `FFE_SHOT_DIR` writes pictures): a flight in from 20 km to 400 m and a turn
  round the station, with its planet and star. Each of the three costs about 1 ms of CPU for the
  whole frame at 1080p and 4K, and 0.7 to 1.1 ms of GPU at 1080p and 2.1 to 2.2 ms at 4K at the
  nearest. Docking (`FFE_BENCH_DOCK=1`: along the slot's axis from 3 km out, in through the open
  door) costs 1.8 to 3.0 ms of CPU and 0.6 to 1.6 ms of GPU at 1080p, and at 4K 2.6 to 7.5 ms of
  CPU and 1.9 to 6.1 ms of GPU (the cylinder, model 78, is the dearest). The docking tunnel the
  game draws once the ship is held (`lift_view`'s `modern_orbital_interior`, with the live
  adverts) takes 1.7 to 2.6 ms at 1080p, worst frame 9 to 13 ms. Docking is not a frame-rate
  problem. What the runs leave out: traffic and ships around the station, and the shadow pass
  (off at this preset).
- Next: straight road spans as one shared piece repeated, with generated bends, junctions and
  tapered ends. The GPU main pass and the town's unrelieved vertex count remain.
- Targets: 1080p smooth at 60 fps; 4K at 30 fps is acceptable. 1080p is not yet smooth close to
  the port on High; Low or Medium with `Dynamic` is the route until the items above land.

## Known costs and the open list (2026-12-15)

Already handled: retained small city parts on the GPU, cached foundation
depths, threaded vegetation, static terrain index patterns, LRU map layers,
city texture streaming, quality presets, the glass dashboard cache.

Done 2026-12-09: kept per-frame GPU buffers, map layers indexed by id, the sky
view buffer and bind group kept, consecutive instances of a mesh drawn once,
coast-shift lookups skipped without a shift map, `Solid.views` inline.

Done 2026-12-12: the replacement faces are built straight into their batch (no
second list and copy), `arrange_batches` buckets its extra layers by object,
and the stellar occlusion test walks faces without a `Vec` per face.

Measured 2026-12-15 (no settlements, 1920 x 1080, RTX 3090, 360 frames, nothing
else running): encode median 3.2 s, GPU wait median 73 ms, game draw median 3 ms,
scene build median 6 ms. Every colour upload in steady state went to the ordinary
map array (about 87 to 92 a frame, against 64 layers), and the resampler read
about 320 million source texels a frame. The fix is rules 4, 6, 11, 13 and 15.

Still open, in order of the 60 fps budget:

1. Done 2026-12-15: the ordinary array is 160 layers (about 157 distinct maps
   per frame in the Hope approach), the large base is `LARGE_BASE` (224), packed
   detail maps sit in layers 0 to 63, and steady-state uploads are zero. Encode
   went from 2189 ms to about 5 ms and the no-settlements bench from about 23
   minutes to about 30 seconds. Costs about 130 MiB more GPU memory (about 300 MiB
   for the colour array).
1a. Arrival frames: the first frames in a new area still upload dozens of maps
   at about 6 ms each (up to about 100 ms a frame). Ship art at runtime size
   (rule 13), then a budget (rule 11).
1b. Steady-state encode is about 5 ms: about 3.8 ms of it is the per-frame
   vertex packing loop in `encode_scene`, which rebuilds every triangle's
   vertices each frame. Cache static geometry on the GPU.
2. Ship colour art at runtime size with its mips (rule 13), then block
   compression where the adapter supports it (rule 14).
3. Done 2026-12-16: the city benchmark runs (chunks split, oversized meshes skipped).
   See the findings above.
4. GPU wait (median 73 ms against 8 ms): profile the passes (shadow, opaque,
   atmospheres, volumes, bloom) before changing any of them.
5. Coalesced mesh draws beyond consecutive runs (sort within a batch).
6. `SolidTexture` `uv`/`slots` to `SmallVec` (the `Solid.views` half is done).
7. Per-batch index maps in `scene()` instead of linear scans.
8. Sub-native render scale and a dynamic resolution driven by frame time.
9. Atmosphere raymarch LOD and a 1x pass after resolve.
10. Occluder ambient occlusion precomputed instead of per terrain pixel.
11. Shadow map refresh only when the sun or casters change.
12. Partial overlay uploads and cached compose bind groups.
13. Volume shader step scaling; sky field cached in a cubemap.
14. City: instancing, offline textures with mips, smaller indexed vertices,
    three LODs.
