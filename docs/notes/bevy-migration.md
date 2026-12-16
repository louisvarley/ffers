# Bevy plan: Bevy rendering inside the Modern engine

Status: **plan, not started.** Scope: embed Bevy as a renderer without a window, so that
Modern can use its materials, lighting and post-processing. The window, input, main loop,
simulation, saves and Classic output stay as they are. Moving the window and input to
Bevy too (the "full shell") is a later option, described in section 7.

Reviewed 2026-12-16 against the code and the published Bevy 0.20.1 sources. The owner
chose the embedded route on the same day. Nothing has been built or run yet; items
marked *check* are for Phase 0.

Related: [graphics performance](../GRAPHICS_PERFORMANCE.md),
[architecture](../ARCHITECTURE.md), [owner rules](../../CLAUDE.MD#4-classic-and-modern-graphics).

## 1. Goal and non-goals

**Goal.** Add Bevy-drawn features to the Modern picture, one at a time, on the same GPU
device as `ffe-render` and within the frame budget.

**What it does not buy.** Bevy is not a speed-up. Today's frame cost is mostly CPU work in
our own code (game draw, scene build, encode: about 4, 6.5 and 6.3 ms near the port), and
Bevy adds to it. `ffe-render` also already has bloom, shadows, atmospheres, volumes and a
temporal filter. The plan is worth starting only with a short list of features that Bevy
does better or that we lack; section 5 asks for that list first.

**Non-goals:**

- The simulation and its determinism. `ffe-core` stays I/O-free; Bevy never owns or
  changes game state.
- Classic output, in both Software and Hardware presentation. Classic never runs Bevy.
- Window, input, saves, recordings, stored settings, the content cache, audio and the
  launcher.
- Replacing `ffe-render`. It stays the Modern renderer; Bevy adds to its picture.

## 2. Where the Modern path stands today

| Piece | Where | What it does |
|---|---|---|
| Game loop | `ffe-rs/src/main.rs`, `run()` | about 12,600 lines; one model step per presented frame, with nested blocking loops for the intro and pickers |
| Modern scene | `ffe-rs/src/modern3d.rs`, `modern_*.rs` | game state -> presentation-only `Scene`, already in view space |
| Renderer owner | `Gpu3d` in `modern3d.rs` | opens `ffe_render::Renderer`; replaces it after a device loss or quality change |
| Modern GPU work | `crates/ffe-render` | wgpu 30; `Rgba16Float` scene, reversed `Depth32Float`, then grade and bloom into `Bgra8Unorm`; `render_texture` returns that as a `TextureView` |
| Modern presentation | `ffe-rs/src/modern_present.rs` | **Windows only**: wgpu surface over the minifb window; composites the view with the panel, HUD and holograms |
| Modern on Linux/macOS | `display.rs` | no Modern swapchain: `ffe-render` reads its picture back, and minifb shows it |

The seam for Bevy is between the last two steps on Windows: `ffe-render` already hands a
texture on its own device to a separate compositor.

## 3. Constraints

- **C1 Determinism.** Bevy reads presentation data only, after the game has stepped. Its
  time, ordering and randomness never reach the simulation. Give it the animation time
  that `ffe-render` uses, so that captures stay repeatable.
- **C2 Off means off.** With every Bevy feature off, Bevy is not started, the Modern
  picture is byte-identical to today's, and nothing is added to the frame.
- **C3 Feature-gated.** Cargo feature `bevy-modern`, off by default until Phase 2 ships
  something.
- **C4 One wgpu.** Two wgpu versions cannot share GPU objects. Bevy 0.20.1 and this
  workspace both use wgpu 30, so they match. Bevy now sets the version: do not take wgpu
  31 here until a Bevy release does. (`wgpu 24` in `Cargo.lock` is the launcher's, through
  eframe, and is unrelated.)
- **C5 One device, owned by `ffe-render`.** Bevy joins through `RenderCreation::Manual`.
  The device asks for default limits and almost no optional features, so *check* that the
  Bevy features we want run on it. When `Renderer` is replaced, the Bevy app must be
  rebuilt with it.
- **C6 Device loss.** Losing the device must still recover or fall back to a visible
  Classic picture. Bevy's default `RenderErrorHandler` **asks the application to quit** on
  any render error, so install our own. Bevy also registers its own device-lost callback
  on the shared device, which can displace `ffe_render::watch_for_loss`; loss must be
  noticed whichever one fires.
- **C7 Frame budget.** The target is in [GRAPHICS_PERFORMANCE](../GRAPHICS_PERFORMANCE.md).
  **The current build does not meet it** (Hope approach, 1080p, pipelined: median about
  16 ms, p99 about 35 ms). Gates therefore compare with a baseline from the same session,
  and every Bevy feature needs a quality switch that removes its cost.
- **C8 Owner rules.** Modern remains Hardware-only and independent of the control presets;
  `Home`/`Ctrl+G` still switch engines live.
- **C9 Licences and toolchain.** Bevy is MIT/Apache-2.0: regenerate
  [THIRD_PARTY](../THIRD_PARTY.md) for its whole dependency tree. Bevy 0.20.1 needs Rust
  1.97.1; the workspace says 1.85, which is already too low for wgpu 30 (1.87). CI uses
  the newest stable, so this is a manifest change, not a toolchain problem.

## 4. Architecture

```
crates/
  ffe-rs/            # unchanged loop and window; feature "bevy-modern"
  ffe-render/        # unchanged role; later exposes its scene colour and depth
  ffe-bevy/          # NEW: the embedded Bevy app; knows nothing about the game
    src/lib.rs       #   Stage: new(device, queue, ..), draw(picture, frame) -> view
    src/errors.rs    #   error policy and device loss (C6)
    src/effects/     #   one module per feature, each with its switch
```

Dependencies run one way: `ffe-rs -> ffe-bevy -> ffe-render`. `ffe-bevy` must not import
`ffe-rs` types, or the crates form a cycle. The launcher depends on `ffe-rs` too; check
that the feature is not pulled into it.

A Modern frame, on the game's own thread:

1. The game steps and builds its `Scene`, as now.
2. `ffe-render` draws it and returns its texture view, as now.
3. If a Bevy feature is on, `Stage::draw` passes in the view and this frame's data, calls
   `app.update()`, and returns the view Bevy drew into, registered with Bevy through
   `ManualTextureViews`.
4. `modern_present` composites the returned view with the panel and HUD, as now.

Points to get right:

- **No runner.** We never call `App::run`, so we must finish the app's plugin setup
  ourselves before the first update. There is no `bevy_winit` and no Bevy window; *check*
  which window types the render plugins still expect.
- **No pipelined rendering.** Leave `PipelinedRenderingPlugin` out, so that `update`
  submits this frame's work before step 4.
- **Colour.** `ffe-render`'s picture is already graded, in non-sRGB `Bgra8Unorm`, and a
  `ManualTextureView` defaults to an sRGB format. Set the format explicitly, and turn off
  Bevy's tonemapping and dithering for work on the finished picture.
- **Shader start-up.** Bevy compiles pipelines in the background and skips draws until
  they are ready. Show `ffe-render`'s own picture until then.
- **Lifetime.** Drop the Bevy app before the `Renderer` whose device it uses.
- **Linux and macOS.** The readback path bypasses step 3. Either read back Bevy's view
  there or leave Bevy features off; decide in Phase 1.

## 5. Phases

S/M/L are relative sizes; set dates after Phase 0. Each phase has its own gate.

### Phase 0 - Is it worth it? (S, throwaway branch)

1. Write down two or three features wanted from Bevy, and what is wrong with the
   `ffe-render` version of each, if there is one. If the list is empty, stop here.
2. Record the baseline: frame times, clean and incremental build times, executable size.
3. Build the smallest `ffe-bevy`: Bevy 0.20.1 on `ffe-render`'s device, stepped by hand.
   In Bevy 0.20 the render graph is made of schedules and systems, so older `RenderNode`
   examples do not apply.
4. Pass a Modern frame through it unchanged and compare the bytes.
5. Add one effect from the list and capture before and after.
6. Measure Bevy's cost with no effect and with one: CPU, GPU, build time and size.
7. Force a device loss, and confirm that the app survives it (C6).

**Gate (owner):** the pass-through is byte-identical, the effect looks worth having, and
its costs are acceptable. Otherwise drop the branch; nothing else has changed.

### Phase 1 - Proper integration (M)

1. Add `ffe-bevy` and the `bevy-modern` feature. Record the owner's approval of Bevy as a
   dependency in [CLAUDE.MD section 4](../../CLAUDE.MD#4-classic-and-modern-graphics),
   which does not mention it yet.
2. Start Bevy when the first effect is switched on, not at launch, and rebuild it when
   the `Renderer` is replaced. If the rebuild makes a visible hitch on a quality change,
   give `ffe-render` a constructor that keeps the device.
3. Install the error policy; after a Bevy failure, carry on with `ffe-render` alone.
4. Keep `FFE_PROFILE_MODERN`, `FFE_PROFILE_GPU`, `FFE_CAPTURE_MODERN`, `FFE_MODERN_GRADE`,
   `FFE_BACKEND` and dynamic resolution working, and time Bevy as its own line.
5. Update CI (fmt, clippy, tests and build with the feature on and off, on all three
   systems) and third-party notices.

**Gate:** C2 holds; device loss, resize, quality change and engine switching work in
flight; steady-state uploads are still zero.

### Phase 2 - First shipped effect (S/M)

Finish the Phase 0 effect: a setting, its place in the quality presets, a capture test and
a measured cost. Then turn `bevy-modern` on by default.

**Gate:** frame times with the effect on are within the allowance agreed in Phase 0; a
player can turn it off; the release packages start on clean machines.

### Phase 3 - Deeper features, one at a time (L, ongoing)

Take these only as a listed feature needs them, roughly in this order:

1. **Effects on the HDR picture.** `ffe-render` must expose its `Rgba16Float` scene and
   resolved depth, and let the effect run before its grade and bloom. Do not tonemap
   twice.
2. **Bevy-drawn objects in our scene.** Both sides must agree on depth. Both use
   reversed Z, but projection, sample count and depth resolve must match too. `Scene` is
   in view space, so Bevy's camera sits at the origin, which also avoids `f32` precision
   trouble at planetary distances. Lights and shadows do not cross between the two
   renderers by themselves, so start with something that needs neither.
3. **Moving an existing object kind to Bevy**, only when a measurement shows a gain.

Entities are for objects (ships, stations, props, tiles), never one per face. Do not
rebuild `Scene` in ECS for its own sake. Assets stay with the existing loaders, which
already stream on workers, pick texture tiers, respect upload budgets and read `asset.bin`
and the local `ffed3d/` files.

## 6. Decisions

| # | Decision | Choice |
|---|---|---|
| D0 | Route | Embedded Bevy (owner, 2026-12-16); full shell is a later option |
| D1 | Who owns the device | `ffe-render`; Bevy joins through `RenderCreation::Manual` |
| D2 | First point of contact | The finished picture; HDR and depth wait for Phase 3 |
| D3 | wgpu version | Follow Bevy's; upgrade wgpu and Bevy in one change |
| D4 | Stepping | `app.update()` once per Modern frame, on the game's thread, with our animation time |
| D5 | Bevy features | `default-features = false` with `std`, `bevy_render` and `bevy_core_pipeline`; add `bevy_post_process`, `bevy_pbr` and others only when used. No `bevy_winit`, `bevy_ui`, `bevy_audio` or `bevy_gilrs` |
| D6 | Dev build speed | `dynamic_linking` in dev only, never in a release |
| D7 | Bevy upgrades | Bevy breaks its API in most 0.x releases: pin exactly, upgrade on purpose, and keep Bevy types inside `ffe-bevy` |
| D8 | Rollback | Effect off, or feature off, gives today's build. No point of no return |

## 7. Later option: the full shell

Bevy/winit would also take over the window and input, and minifb would go. Nothing above
depends on it, and the shared device and `ffe-bevy` carry over.

**Reasons to take it up:** minifb blocks something we need; Linux and macOS need a direct
Modern swapchain; or the Win32 subclass becomes a burden. It adds no visible feature by
itself, so it needs its own owner decision.

**What it involves** (findings kept from the review):

- **The main loop cannot become a Bevy system.** `run()` keeps the game's state in locals
  and blocks in nested loops (`run_intro`, the pickers, the startup cover), while the winit
  runner needs control back every frame. Keep `run()` intact on its own thread, with Bevy
  on the main thread (macOS requires that) and `GameWindow` as a handle: `present` blocks
  until Bevy has taken the picture and returns the input gathered since.
- **One game frame per presented frame.** Source flight does one variable-length step a
  frame, and recordings store each frame's time and input. `flight::STEP` drives only the
  `--dev` prototype. Never use `FixedUpdate` or Bevy's `Time` for the game.
- **Thread details.** The game thread needs the 8 MiB stack that `ffers.exe` is linked
  with; closing, errors and panics must end both sides; winit must update continuously,
  focused or not.
- **Pacing.** minifb caps the loop at 60 fps, and Modern's swapchain lifts that cap and
  follows vsync. Keep each path's pacing.
- **Stored key names.** Recordings and the `bind.` entries in `config.cfg` store
  `minifb::Key` debug names, and Custom controls use the same type, including in the
  launcher. Replace it with our own type first, with the same names.
- **Classic.** It must stay byte-identical through the new presenter, including the
  Hardware filters in `gpu.rs`.
- **Gamepads.** Keep `gamepad.rs` on gilrs; it supports joysticks and Custom bindings.

**Order of work:** own key types; shell with Classic exact; Modern on Windows; Linux,
macOS and release builds; make it the default for one release; then remove minifb.

**Window parity list (by hand):**

- resize, maximise, minimise, drag, close, icon and title;
- `Alt+Enter` in and out, including from the intro and pickers;
- focus loss with keys held, with no stuck controls;
- right-button steering, with raw counts, cursor warp, hide and confine;
- quick taps and clicks between frames, scroll wheel and text entry;
- source keys `,` `.` `[` `]` on other keyboard layouts;
- high-DPI scaling, several monitors and refresh rates other than 60 Hz.

## 8. Verification plan

- **Pixel:** PPM diffs of Modern captures with the same scene, card, backend and fixed
  time, and `FFE_MODERN_GRADE=off`: identical with Bevy off and with a pass-through; a
  reviewed difference for each effect.
- **Isolation:** existing Classic, save and replay tests unchanged, plus one recording
  replayed with Bevy effects on and off with equal final state.
- **Failure:** forced device loss, a Bevy render error and a failed Bevy start each leave
  a playable game.
- **Performance:** `city_bench` and `orbit_bench` with Bevy off, idle and with each
  effect, extended to include the Bevy step. Record scene, resolution, preset and card,
  with nothing else running.
- **Build:** no Bevy in `cargo tree` for a build without the feature, or for the launcher;
  no `bevy_winit` in either case.

## 9. Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| No feature justifies the cost | Large dependency for little gain | The list and the owner's gate in Phase 0 |
| Bevy's per-frame overhead | 60 fps target slips further | Measure it idle in Phase 0; do not start Bevy when no effect is on |
| Wanted features need more than the device offers | Effect missing or wrong | Try the real effect in Phase 0; ask for extra limits only where the adapter has them |
| Bevy error quits the game, or hides a lost device | Regression from today's fallback | Own error policy (C6); forced-loss test |
| Colour shift at the hand-over | Picture changes with no effect on | Explicit formats, no tonemapping or dither, pass-through test |
| Hitch when the renderer is rebuilt | Stutter on quality change | Fall back to `ffe-render`'s picture while compiling; keep the device if needed |
| Two renderers to maintain | Duplicate lighting and materials | Bevy adds features; an object kind is drawn by one renderer only |
| Bevy or wgpu churn | Upgrades blocked or forced | D3 and D7 |
| Build time and binary size | Slow dev loop, larger download | Minimal features; measured in Phase 0 |
| Competes with open performance work | Both drag on | Do the 60 fps work first, or pause it on purpose |

## 10. Suggested first slice

Name the two or three wanted features, then run Phase 0 on a throwaway branch. Its gate
decides whether anything else in this plan happens.
