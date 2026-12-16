# Bevy test strategy

Status: **proposal, 2026-12-16.** Scope: how the workspace's tests are kept working
while Modern graphics gains an embedded Bevy renderer. Nothing here is built yet;
Bevy is not a dependency and items marked *check* need Phase 0.

Related: [Bevy plan](bevy-migration.md), [conventions](../CONVENTIONS.md),
[graphics performance](../GRAPHICS_PERFORMANCE.md).

## 1. What the strategy is for

The Bevy route is the **embedded** one: `ffe-bevy` adds effects to the finished
Modern picture on `ffe-render`'s own device, stepped by `app.update()`, with no
Bevy window, no `bevy_winit` and no Bevy runner. The window, input, main loop,
simulation and Classic output stay as they are.

So the tests have two jobs:

1. **Prove nothing changed with Bevy off.** Every existing test keeps its
   meaning; the default build stays free of Bevy.
2. **Prove the Bevy pieces in isolation.** Test the parts we own (our schedules,
   resources and conversions) with a headless `App`, and test the rendering
   parts only where a GPU is actually needed.

Never test the game through Bevy's `Time`, `FixedUpdate` or `App::run`: the game
steps once per presented frame from its own loop. Bevy is presentation only.

## 2. Inventory

Counts are `#[test]` functions in `crates/*` on this tree; `#[cfg(test)]` modules
and `tests/` files included. They overlap: an ignored test can be both
content-required and GPU-required.

| Crate | Tests | `#[ignore]`d | Integration test files | `#[cfg(test)]` modules |
|---|---:|---:|---:|---:|
| ffe-core | 625 | 12 | 31 | 54 |
| ffe-rs | 1483 | 508 | 168 | 164 |
| ffe-render | 41 | 0 | 1 | 4 |
| ffe-tools | 48 | 1 | 2 | 9 |
| ffe-launcher | 48 | 1 | 0 | 13 |
| ffe-audio | 37 | 0 | 2 | 6 |
| ffe-convert | 29 | 1 | 3 | 3 |
| ffe-content | 26 | 0 | 2 | 2 |
| **Total** | **2337** | **523** | **209** | **255** |

By kind:

| Kind | Tests | Notes |
|---|---:|---|
| Pure CPU/deterministic | 1780 | No GPU, window, content or oracle. Includes most of ffe-core, ffe-convert, ffe-audio, ffe-tools, the launcher and the `Screen` software drawing in ffe-rs. |
| Content/game-data required | 372 | `#[ignore]`d; read `FFE_WORLD_CACHE`, FFED3D art, `assets/` or the original files. |
| Reference-oracle | 83 | `#[ignore]`d; need traces or the executed original, usually through `tools/reference/` (`*_reference.rs` in ffe-rs: 51 files). |
| GPU/device required | 51 | 23 in `ffe-render` (`Renderer::new`/`with_quality`), 28 in ffe-rs (`Gpu3d`, `OffscreenGpu`). 26 of the 51 are also `#[ignore]`d. |
| Benchmark | 2 | `city_bench`, `orbit_bench`; both `#[ignore]`d, GPU and content. |
| Other local-only | 38 | Traces or manual checks with no `tools/reference` script. |
| Window/input required | 0 | No test opens a window. 98 test functions live in files that compile against `minifb` types (`Key`), most of all `input.rs` (21), `display.rs` (16), `settings.rs` (13) and the `controls`/`views` integration tests. |

The window/input count is a compile-time coupling, not a runtime one: those
tests pass key values around and never create a `minifb::Window`. The embedded
plan leaves `minifb` in place, so they are untouched.

## 3. Where GPU setup lives today

- **`ffe-render`:** `open_adapter()` (private, `lib.rs`) makes a
  `wgpu::Instance` with no display handle, tries the backends in order
  (`FFE_BACKEND` overrides) and requests a high-performance adapter.
  `Renderer::with_quality` then requests the device/queue. `Renderer` exposes
  `instance()`, `adapter_handle()`, `device()` and `queue()`, which is all an
  embedded Bevy stage needs.
- **`ffe-rs`:** `gpu::open_device(instance, surface)` requests the presenter's
  adapter/device (`LowPower`, compatible surface when one exists).
  `gpu::OffscreenGpu` is the windowless harness: it draws the presenter's
  upscale shaders into an offscreen texture and reads the pixels back, so the
  GPU presenter can be compared with the CPU scaler without a window.
  `modern3d::Gpu3d` wraps `ffe_render::Renderer` lazily and needs no window.
- **Skipping:** `ffe-render` tests use `let Ok(renderer) = ... else { return }`;
  `ffe-rs` GPU tests use the `gpu()` helper returning `Option<OffscreenGpu>`.
  All of them pass on a machine with no adapter, which is why CI can run them.
- **CI:** `.github/workflows/ci.yml` runs `cargo test --workspace --locked`.
  Ignored tests do not run and no GPU is configured; a software adapter may or
  may not be present, and the tests above tolerate both.

## 4. Test tiers

### Tier 0 - no Bevy (the default gate)

Every existing test, unchanged, with `bevy-modern` off:

- `cargo test --workspace --locked`
- `cargo check --workspace --all-targets`
- `cargo tree -p ffe-rs --no-default-features | Select-String bevy` must be empty,
  and so must the launcher's tree.

This is the "off means off" gate (C2). It runs on every change, including Bevy
ones, and needs no new infrastructure.

### Tier 1 - headless `App::update` (MinimalPlugins, no GPU)

For the parts `ffe-bevy` owns. Build an `App` with `MinimalPlugins` and only the
extra plugins a test needs; never `DefaultPlugins`, never a window, never
`RenderPlugin`. Drive it with `app.update()` and inspect resources/world.

| What | Test shape |
|---|---|
| Input latch | Insert the held/fresh key resource (ours, or `ButtonInput<KeyCode>` plus `InputPlugin`), call `update()`, assert the latched actions and that repeats are suppressed. Mirrors today's `ffe_rs::input` tests. |
| Fixed-step accumulator | Our accumulator resource and system; set a delta, `update()`, assert the number of steps and the leftover. Never assert against Bevy's `Time`, and add a test that a Bevy `Time` change does not move the game step. |
| Classic blit | The CPU blit/compose system writes into a `bevy_image::Image` (CPU data, no `RenderDevice`); assert the bytes against `display::compose`. Classic itself never starts Bevy. |
| Scene -> components | Spawn from `ffe_render::Scene` through our conversion system, `update()`, assert the entities/components and their order. Plain components only; asset-backed meshes belong to Tier 2. |
| Schedule shape | A log resource records system order; assert `PipelinedRenderingPlugin` is absent and that the stage runs once per `update()`. |

These tests are fast, deterministic and run in CI on every platform.

### Tier 2 - real GPU, shared device

Anything that needs a device: Bevy effects, pass-through pixel equality, texture
formats, depth agreement, `ManualTextureViews` targets.

- Take a `ffe_render::Renderer` (it skips when no adapter), then
  `Stage::new(renderer.device(), renderer.queue(), ...)`.
- Install `bevy_render::RenderPlugin` with `RenderCreation::Manual` and no
  window plugin; render into a texture registered as a manual texture view, read
  it back and compare pixels. *check* in Phase 0 which plugins (asset, image,
  core pipeline) a windowless render app still needs, and how a camera targets a
  manual texture view in Bevy 0.20.
- Mark them `#[ignore]` when they also need content, or skip with a message when
  no adapter exists, exactly like today's GPU tests. They are never required for
  CI to pass.
- Pass-through test: one Modern frame through `Stage` with no effect must be
  byte-identical to `ffe-render`'s own picture (`FFE_MODERN_GRADE=off`, fixed
  time, same backend). This is the gate for colour/format mistakes.
- Effect tests: fixed animation time, before/after PPM in the capture style the
  view tests already use.
- Bench: extend `city_bench`/`orbit_bench` with Bevy off, idle and one effect,
  and record scene, resolution and card as the Bevy plan asks.

### Tier 3 - failure and device loss

- Unit-test our error policy as plain functions: a Bevy error must map to "turn
  the effect off and keep the `ffe-render` picture", not Bevy's default quit.
- Device loss: the existing `a_device_that_goes_away_is_reported_as_lost`
  covers `ffe-render`'s watcher. For Bevy, a forced-loss run is a manual,
  `#[ignore]`d check in Phase 0, since it needs a real device and is not
  deterministic.

## 5. Shared helpers

No new workspace crate is needed yet. The smallest set that avoids duplication:

- `ffe-bevy/src/testing.rs`, behind `#[cfg(any(test, feature = "testing"))]`:
  `headless_app()` (MinimalPlugins + our plugins), `gpu_stage()` returning
  `Option<Stage>` from a `Renderer`, a read-back helper and a pixel-compare
  helper. `ffe-rs` can use it through the feature when its Bevy tests arrive.
- `ffe-render`: keep the GPU skip helper inside the existing `#[cfg(test)]`
  module; add a small `test_gpu()` function rather than copying
  `Renderer::new()` error handling into each test.
- `crates/ffe-rs/tests/support/mod.rs` for the content-cache and shot-directory
  helpers that the 168 integration files now repeat locally; use it for new
  tests first and migrate old ones only when a file is touched anyway.

If `ffe-render` and ffe-rs both need the same GPU helper without ffe-rs's
dependency, a `publish = false` `ffe-test-support` crate is the fallback. It
must not depend on `ffe-rs`, or `ffe-rs -> ffe-test-support -> ffe-rs` cycles.

## 6. Feature gating

- All Bevy code lives in `ffe-bevy`, which is only built when `bevy-modern` is
  on. Tests there are ordinary crate tests.
- `ffe-rs` tests that mention `Stage` or Bevy types get
  `#[cfg(feature = "bevy-modern")]`; the file must still compile with the
  feature off (an empty module is fine).
- CI gets a second job once Phase 1 lands:
  `cargo test -p ffe-bevy -p ffe-rs --features bevy-modern` on a machine with an
  adapter (or with the GPU tests skipping), while the default job stays
  feature-off.
- `README.md`'s test count and `docs/FORMATS.md`/`CLAUDE.MD` contracts are
  updated in the same change that adds tests, per
  [conventions](../CONVENTIONS.md#process).

## 7. What breaks, and when

**Embedded Bevy (this plan): no existing test breaks.** With `bevy-modern` off,
Bevy is not in the dependency tree and all 2337 tests keep their meaning. With
it on, the new crate adds tests but no existing test touches Bevy types, so the
only risk is a wgpu/bevy version mismatch, which is a build problem rather than a
test one.

Two narrow exceptions to watch:

- `ffe-render`'s GPU tests and `ffe-rs`'s `Gpu3d`/`OffscreenGpu` tests assume
  they own device creation. If `Stage` ever created a second device instead of
  joining `ffe-render`'s, they would not fail but the pass-through test would be
  meaningless. Assert one device in the Stage tests.
- `display.rs::modern_graphics_is_hardware_and_makes_its_own_surface` and the
  `gpu.rs` presenter tests describe today's wgpu surface. The embedded plan
  keeps that surface, so they stay.

**The later full-shell option (not this plan):** moving window/input/present to
Bevy would break the 98 test functions in `minifb`-typed files (a mechanical
key-type swap), the surface test in `display.rs`, and the presenter tests in
`gpu.rs` (which would need a Bevy equivalent). That is why the plan's section 7
lists "own key types" as the first step of any shell work.

## 8. Order of migration

1. Record the Tier 0 baseline: full non-ignored suite, test count per crate and
   the existing skip messages on this machine.
2. Add `ffe-bevy` with no effects and `testing::headless_app`; write Tier 1
   tests for the schedule shape, the scene conversion and the step accumulator.
3. Add the input latch and Classic blit Tier 1 tests when those systems exist.
4. Add `Stage` on the shared device and the pass-through pixel test as an
   `#[ignore]`d Tier 2 test; compare against a `ffe-render` capture.
5. Add one effect and its before/after test, then extend the benchmarks.
6. Add the feature-on CI job; keep the default job feature-off and unchanged.
7. Only if the owner later chooses the full shell, port `minifb` key names to
   our own type and then the window/present tests.
