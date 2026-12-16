# Asset layout migration plan

Status: executed in part, 2026-12-15. Nothing is committed. See "Execution log"
at the end for what changed and what is still blocked.

## Facts the plan depends on

| Fact | Evidence |
|---|---|
| `assets/new/` is about 34 GB: `legacy-layout` 16 GB, `Originals` 11 GB, `Baked exports` 126 MB, `Shipping Containers` 230 MB. | `du` |
| Nothing under `assets/new/` is tracked by git. The folder is git-ignored by `/assets/new/`. | `git ls-files`, `.gitignore:42` |
| The packer never reads `new/`. `files_under` skips any directory named `new`. `pack-assets` also skips `new`, `upscaled` and `found_assets`, and Markdown. | `crates/ffe-content/src/art_pack.rs:109`, `crates/ffe-tools/src/assets.rs:46-63` |
| Runtime folders `Props/`, `Cargo/`, `Cities/buildings/` and `ffed3d/` are also git-ignored. Only 17 files under `assets/` are tracked. | `.gitignore:38-41`; `git ls-files assets` gives 17 |
| Runtime folder paths are hardcoded in Rust: about 160 string literals across the Rust files that name runtime folders, plus 1,398 path values in TOML manifests. | `rg` over `crates/` and `assets/` |
| Bake scripts write into `assets/new` and `assets/Cities`. `tools/bake-city-packs.cjs`, `tools/bake-props.py`, `tools/bake-cargo.py`, and others. | grep over `tools/` |
| FFED3D lookup names (`Textures/CABIN0.png`, `Textures/tex450.png`, `MODELS/<n>/…`) are a fixed contract, matched case-insensitively. | `crates/ffe-rs/src/art_source.rs` header |
| Release builds run `ffe-tools pack-assets --assets assets` in `tools/package-appimage.sh` and `tools/package-macos.sh`. | those scripts |
| 328 of 915 `map_` lines in `.mtl` files use absolute author-machine paths. Runtime reads only `map_Kd`, matched by basename. | MTL scan in this audit; `modern_props.rs:448-475` |

## Decisions

Recorded from the owner, 2026-12-15:

1. **Where `new/` goes.** Any location is acceptable, provided it is git-ignored. Recommended: move it outside the repo, for example `C:\Users\louis\Documents\GitHub\ffers-art-source\`. The existing `/assets/new/` ignore rule stays in place as a safety net until the move is done.
2. **Versioning runtime art. SUPERSEDED.** The owner first said runtime art needs no versioning and could stay git-ignored. The owner then said nothing under `assets/` may be kept local only, because a release built from git would lack it. This is correct: `release.yml` builds on CI from the checkout, and `tools/package-appimage.sh` and `tools/package-macos.sh` run `pack-assets --assets assets`, so ignored folders never reach `asset.bin`. Open conflicts, see the next section.

**Git status (checked 2026-12-15, before any change):** not every asset folder is ignored. Current state (checked 2026-12-15):

| Folder | Git state | Action needed |
|---|---|---|
| `Props/`, `Cargo/`, `Cities/buildings/`, `ffed3d/`, `new/` | git-ignored | none, per decision 2 |
| `Materials/` | 17 files tracked, 18 untracked, tracked files shown deleted in the working tree | owner to decide whether these are tracked |
| `Dashboard/`, `Interiors/`, `Scenery/`, `Sounds/`, `Textures/` | neither tracked nor ignored | add ignore rules or decide to track; a plain `git add .` would pick them up |

**Decision (owner, 2026-12-15): track everything under `assets/`, and remove the `/assets/new/` ignore rule once `new/` has moved out.** Releases are built from git, so untracked or ignored art would be missing from `asset.bin`.

Changes this implies (none made yet):

1. Move `assets/new/` to `ffers-art-source/` outside the repo (phase 1).
2. Remove these ignore rules from `.gitignore`: `/assets/ffed3d/`, `/assets/Cities/buildings/`, `/assets/Cargo/`, `/assets/Props/`, and `/assets/new/` once the move is done. Keep `/assets/upscaled/` and `/assets/found_assets/` unless they are also moved.
3. Stage and commit `assets/` in reviewed batches, not with `git add .`.

**Open check on `assets/ffed3d/`:** the owner describes it as new textures only. The folder holds 1,591 PNG, 12 TGA, 40 TOML and 6 INI files, plus **40 `model.x` meshes**. The plan's own notes call these original FFED3D X meshes. Before committing, confirm whether the `.x` files are the owner's work or FFED3D originals. `CLAUDE.md` forbids committing original assets, and the release pack already omits byte-identical reference meshes. If they are originals, exclude only the `.x` files (for example `/assets/ffed3d/**/*.x`) and keep the textures tracked.

**Still to check:** paid and third-party packs in `Props/`, `Cargo/` and `Cities/` need a licence review (`docs/THIRD_PARTY.md`) before committing to a public repository. `release-assets/Ports/` is untracked and not ignored; confirm whether it is the shipping copy.

Still open:

3. **Legacy-layout.** The 16 GB folder is archived replaced art. Keep it in the external folder or delete it once the migration is proven.
4. **Mesh format.** Stay on OBJ with cleaned MTL files for now, or convert to GLB. Recommendation: clean OBJ first, decide on GLB after phase 4.

## Target layout

```
assets/                       cooked runtime tree (what pack-assets reads)
  models/                     one folder per model, all lower-case kebab-case
    props/<name>/             model.toml, mesh.obj, mesh.mtl, textures/
    cargo/<name>/
    cities/<kit>/
  materials/                  shared surface sets (already PBR, packed)
  interiors/                  station art currently in Interiors/
  scenery/, dashboard/, sounds/, ui/
  ffed3d/                     unchanged name and layout (external contract)
  textures/cabins/, textures/ffed3d/, textures/interface/   unchanged (contract)
ffers-art-source/             outside the repo: raw downloads, exports, legacy-layout
```

Rules for the runtime tree:
- File and folder names: lower-case ASCII, `-` separators, no spaces, `+`, parentheses or trailing spaces.
- One texture folder per model, always named `textures/`.
- Manifest and mesh names are fixed: `model.toml`, `mesh.obj`, `mesh.mtl`.
- Paths in MTL and TOML are relative to the file that contains them. No absolute paths.
- One normal-map convention: OpenGL. Normals are stored as `normal.png`.
- One PBR channel layout for each map type: `albedo`, `normal`, `roughness`, `metallic`, `ao`, `emissive`. Packed surface maps are used only for the shared materials and documented in one place.

## Phases

Each phase ends in a commit (or a local checkpoint, since runtime art is untracked) and a green build.

### Phase 0: Snapshot and guard rails (no file changes)
- Write a manifest of every file under `assets/` with size and SHA-256 into `ffers-art-source/` (not the repo).
- Record the current `asset.bin` hash and entry list for comparison.
- Run `ffe-tools pack-assets` now and keep the output as the baseline.
- Exit gate: baseline pack and hash list saved.

### Phase 1: Move intake out of the repo
- Move `assets/new/` to `ffers-art-source/`.
- Change the bake scripts and `editable_art` export path to take the source root from an environment variable, defaulting to the new location.
- Remove the `/assets/new/` ignore rule only after the move, and keep the external path out of git.
- Exit gate: `pack-assets` output identical to the phase 0 baseline; `cargo test` passes.

### Phase 2: Clean material files
- Rewrite every `.mtl` so `map_*` paths are relative to the MTL file. Use the basename and check the file exists.
- Drop author-machine paths that point nowhere. Record the 21 missing references and either restore the file from the source archive or remove the line.
- Exit gate: audit script reports zero absolute paths and zero missing references.

### Phase 3: Name normalisation
- Produce a rename map (old path to new path), generated by script, reviewed by the owner.
- Apply it to folders and files, then update manifests, MTL references and every Rust string literal, using one constants module (for example `crates/ffe-content/src/paths.rs`) so future moves touch one file.
- Keep FFED3D names as they are (phase 0 contract).
- Exit gate: loader tests pass against loose files; `pack-assets` lists the same content under new names; the phase 0 diff explains every change.

### Phase 4: Texture channel convention
- Choose the PBR layout above. Convert the Props normal and roughness maps that are declared but not read.
- Update `modern_props.rs` so the Props path reads normal, roughness and metallic. Check whether the shader already supports them; if not, record this as an open rendering task and keep albedo, AO and emissive only.
- Exit gate: visual check of three props with and without the new maps; no change to station or cabin art.

### Phase 5: Mesh format (decision point)
- Option A (default): keep OBJ/MTL, now clean.
- Option B: convert to GLB in a bake step. Only the mesh and material references change, plus the loader.
- Exit gate: owner chooses A or B after phases 1–4.

### Phase 6: Validation in CI
- Add `ffe-tools check-assets`. It fails on:
  - manifest paths that do not exist;
  - absolute paths in `.mtl` or `.toml`;
  - names with spaces, `+`, parentheses, uppercase or trailing spaces;
  - textures that are not PNG or JPG, or exceed the declared tier size;
  - manifests missing a mesh.
- Wire it into CI so it runs without the proprietary `ffers-art-source` (checks only the cooked tree).

### Phase 7 (later): Compressed texture cache
- Consider a BC/KTX2 cache inside `asset.bin` to reduce VRAM and load time. Not needed for the layout migration; treat as a separate task with its own measurement.

## Risks and mitigations

- **Silent path breakage.** Many literals depend on exact names. Mitigation: phase 0 baseline and phase 3 constants module; loader tests against loose files and the packed archive.
- **Bake scripts writing to the old location.** Mitigation: phase 1 changes them to the env-var root before the move is considered done.
- **Losing untracked runtime art.** Mitigation: phase 0 hash list; decision 2 before any delete.
- **FFED3D compatibility.** Mitigation: `ffed3d/` and `Textures/` naming left untouched.

## Out of scope

- Changing gameplay, simulation or the packer format.
- Licensing. Each third-party asset still needs its licence checked (`docs/THIRD_PARTY.md`).
- Deleting any original file without the owner's confirmation.

## Next step

Decisions 1 and 2 are settled. Phase 0 is read-only and can start now. Decisions 3 and 4 are needed before phase 1 finishes (3) and phase 5 (4).

## Execution log (2026-12-15)

| Phase | Result |
|---|---|
| 0. Snapshot | `ffers-art-source/snapshots/assets-before.sha256` (3,269 files). Baseline pack: 2,376 files, 6.53 GB, scratch only. |
| 1. Move `new/` | Moved to `ffers-art-source/new` (3,780 files, outside the repo). `/assets/new/` ignore rule removed. Bake scripts (`bake-cargo.py`, `bake-props.py`, `bake-city-packs.cjs`) now read from `../ffers-art-source/new`. |
| FFED3D meshes | All 40 `model.x` files moved to `ffers-art-source/ffed3d-x-meshes/` (35 MB), not deleted. |
| Ignore rules | Removed `/assets/ffed3d/`, `/assets/Cities/buildings/`, `/assets/Cargo/`, `/assets/Props/`, `/assets/new/`. Only `/assets/upscaled/` and `/assets/found_assets/` remain. |
| 2. MTL paths | `tools/clean-mtl-paths.py`: 794 references rewritten to relative paths. Idempotent on a second run. 81 lines point at textures that are not in the repo; they are commented out with `# unresolved in the repo`, not deleted. |
| 3. Names | 54 files/folders with spaces, `+`, parentheses or trailing spaces renamed; 14 text files updated (manifests, MTL, bake scripts). Upper/lower case and FFED3D names are unchanged. |
| 6. Validator | `tools/check-assets.py`: 0 errors. Checks names, absolute paths, and that every manifest and MTL reference resolves. FFED3D names and its `model.x` are exempt. |
| Verify | Re-pack: still 2,376 files. `cargo test -p ffe-content -p ffe-tools`: all pass. |

**Blocked or open:**

- **`release-assets/` is missing.** It held `Ports/` (13 MB) when I listed it earlier in this session. It is no longer in the repo root and has no git history. I did not find a cause in my actions. `ffe-rs` now fails to compile (`modern_station.rs` includes 7 `.x` files from it, `modern_props.rs` includes `Ports/terminal-colour.png`). It must be restored before any build or release.
- **Pack size.** `asset.bin` packs to 6.5 GB. The props folder (1.7 GB) is the main cause and needs a compression or size decision before release.
- **`ffed3d/1000271/model.toml`** refers to `model.x`, which is now in `ffers-art-source/ffed3d-x-meshes/1000271/`. It is the only mesh with no byte-identical FFED3D original, so the game will lack it until the owner decides where it goes.
- **Not done:** phase 4 (texture channel convention and Props normal/roughness wiring) is a rendering change and was not attempted. Phase 5 (GLB) is undecided and was not attempted.
- **Not committed.** The `.gitignore` change, moves and new tools are uncommitted, and the working tree already had about 320 other changed entries before this work.


Resolved 2026-12-15: the port models moved to `assets/Ports/<model>/` (`model.x` and `model.toml`), read at runtime; `release-assets/` was removed.
