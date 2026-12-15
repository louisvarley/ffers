# Adding a toggle-gated feature (enhancements how-to)

> Historical workflow. Since 2026-12-09, the active engine selects the
> [built-in features](enhancements.md). This page records the former launcher
> and config design.

Owner request (2026-11-23): new features (the enhanced galaxy map, multi-step
jumps, …) must land as **toggle additions** — a launcher switch, save-safe and
mid-game toggleable — not as always-on changes to the like-for-like port. This
page is the recipe for wiring one up. The existing items and the rules they obey
live in [`enhancements.md`](enhancements.md); read that first.

## The rules (why this shape)

1. Every enhancement is a clear **on/off** toggle.
2. Toggling mid-game, or saving/loading, never changes or corrupts game state.
   The behaviour is applied at a safe boundary (input/frame/render) and its
   state lives in `saves/config.cfg`, never in a commander save.
3. Defaults are decided per item: bug fixes may default on, balance/QoL items
   off, but each stays individually toggleable.

Because the toggle is read from `config.cfg` at the point the behaviour runs,
turning it off always reproduces the original path byte-for-byte.

## The checklist (in order)

Adding `enhancement-N` takes seven edits across code and documents, plus a
regression test. Work top to bottom; each step keeps the whole thing compiling.

### 1. The setting — `crates/ffe-rs/src/settings.rs`

Add one `pub <name>: bool` field to the `Enhancements` struct, then update the
three places that list the fields in order:

- `Enhancements::KEYS` — add the config-file suffix (e.g. `"enhanced_galaxy_map"`).
- `Enhancements::slot` — add the `index => &mut self.<name>` arm.
- `Enhancements::values` — add `self.<name>` to the returned array.

```rust
pub struct Enhancements {
    // ...
    /// `enhancement-12`: the enhanced (flat) galaxy map.
    pub enhanced_galaxy_map: bool,
}

pub const KEYS: [&'static str; 12] = [
    // ...
    "enhanced_galaxy_map",
];

pub fn slot(&mut self, index: usize) -> Option<&mut bool> {
    Some(match index {
        // ...
        11 => &mut self.enhanced_galaxy_map,
        _ => return None,
    })
}

fn values(&self) -> [bool; 12] {
    [
        // ...
        self.enhanced_galaxy_map,
    ]
}
```

`to_config`/`set` iterate `KEYS`/`values`, so the key is written as
`enhancement.enhanced_galaxy_map=on|off` and read back automatically. Bump the
array length literals (`[bool; N]`, `[&'static str; N]`) to match.

### 2. The catalogue entry — `crates/ffe-rs/src/enhancements/catalog.rs`

Add one `Entry` to its group in `GROUPS` (or add a `Group`). The launcher's
Enhancements page and the game both read this list, and a test fails unless every
setting is listed exactly once.

```rust
Entry {
    key: "enhanced_galaxy_map", // one of `Enhancements::KEYS`
    engines: Engines::Both,     // or ClassicOnly, ModernOnly
    title: "Enhanced galaxy map",
    summary: "A clearer map with multi-jump route planning.", // one line, 70 at most
    about: "A clearer galaxy map with multi-jump route planning.",
    note: Some("Best with Elite Dangerous hyperspace."),
    needs: None, // the key of an enhancement this one has no effect without
},
```

`engines` says which graphics engines the item works with. The launcher's list
shows them, marks an item the chosen engine does not support and keeps the
player's choice for the other engine. The game reads the switches through
`catalog::active(chosen, graphics)`, so an unsupported item is off. **An item
that changes play, not just the picture, must be `Engines::Both`**, so switching
engines never changes the rules.

A feature with code of its own gets a folder under `enhancements/`: `mod.rs` for
what it does, `view.rs` for its drawing, and `modern.rs` where Modern draws it
differently. Add it to the table in `enhancements/mod.rs`.

### 3. The game side — the behaviour gate

Read `config.enhancements.<name>` at the boundary where the behaviour lives
(frame/input/render) and branch: the **off** path must be the existing code
untouched. In the run loop (`main.rs`) or the feature's module:

```rust
if config.enhancements.enhanced_galaxy_map {
    // new behaviour
} else {
    // existing behaviour, unchanged
}
```

For a large feature (a replacement map screen) use its own folder under
`enhancements/` so the legacy path stays isolated and diffable, and `main.rs` only switches which one it calls.

### 4. Document the item — `docs/notes/enhancements.md`

Add the `enhancement-N` heading, the toggle title, and what "off" means, then
add a row to the `Implemented` table (`Item | Where | Behaviour when off`).

### 5. Record the deviation — `docs/DEVIATIONS.md`

Every enhancement is a deliberate difference from the source, so add a `EXP-xxx`
row marked `enhancement` explaining what changed and that it is toggle-gated.

### 6. The regression test

Add a test that (a) the on-path behaves as intended and (b) the off-path is the
original. Keep simulation-relevant tests in `ffe-core`; presentation/UI tests in
`ffe-rs` (`--lib` or a `tests/*.rs` integration test, cache-gated with
`-- --ignored` where the world cache is required).

### 7. README / CONTROLS

If the feature adds or changes keys or options, update
[`docs/CONTROLS.md`](../CONTROLS.md) (keys) and the launcher/README mention so
owners can find the toggle.

## Example: a save-safe flag is read, never stored

An enhancement is **never** written into a commander save. `settings::load_config`
fills `Config::enhancements` at start-up and the in-game options path
(`config_from_prefs`) copies the block through, so saving a game or changing
options never clears the launcher's choices. State the feature *does* need across
save/load must be derived or recomputed, not persisted as part of the toggle.

## Sign-off

After the checklist, run the smallest verification (a focused `cargo test`) and,
at the completion gate, `cargo fmt --check` and `cargo clippy` on the changed
files. Record the item in the matching note under `docs/notes/`.
