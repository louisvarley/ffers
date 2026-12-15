# FFERS working rules

## Load only relevant context

## Rules
- **No Sketchfab web lookups:** Never use `web__run` (search or page open) on `sketchfab.com` URLs, as the web tool blocks them. Inspect local archives/GLB metadata in `assets/new` directly, or query `https://api.sketchfab.com/v3/models/<uid>` via PowerShell only when license/download metadata is explicitly needed.
- **Avoid `--release` builds and `wait` polling loops:** Do not run `cargo test --release` or long-running screenshot tests unless explicitly asked in the current prompt. Use fast `cargo check` or targeted debug unit tests (`cargo test -p <crate> --lib <test_name>`), and give long commands an adequate `yield_time_ms` (e.g., `60000`) instead of polling every 10 seconds with `wait`.
- **Batch file reads & verify signatures before patching:** Read files in single contiguous line ranges (`Get-Content path -TotalCount 250` or `Select-Object -Skip X -First 250`) rather than multiple tiny slices. Before changing a function signature (e.g., adding `seed`), run `rg` across the workspace (including `#[cfg(test)]` blocks) to update all call sites in the same patch batch.
- **Warn when context grows heavy:** If a thread exceeds ~150k input tokens or ~25 tool calls, briefly suggest starting a fresh thread after completing the current step.


- Start from the request's subsystem, file or symbol. Use the
  [documentation map](docs/README.md) when the route is unclear. Search the
  matching note for a heading or symbol and read the relevant section.
- Preserve the JJFFE simulation baseline, Classic output and locally supplied
  game data. Consult the [owner rules](CLAUDE.MD#1-project-goal-and-working-rules)
  and the relevant decision when the task touches those constraints. Look up
  deviations and evidence by topic or decision ID when a specific question
  requires them.
- Start with a path-scoped diff and bounded `rg` searches. On Windows use
  `git grep` for tracked files or `Select-String` on named paths if `rg` is
  unavailable. Use a count or diff stat for a broad overview. Aim for two
  short discovery calls, then read the specific code needed to resolve gaps.

## Work one item at a time

- Do one item at a time. Before editing, note the gap, acceptance criteria,
  files and smallest check. Choose items by the owner's priorities,
  dependencies and verification cost. Revise the plan before adding a subsystem.
- Reuse existing implementation, tests and fixtures. Preserve unrelated edits.
  Avoid resets, cleans, commits or pushes to tidy mixed work. Reassess after
  two failed targeted attempts. Delegate only when explicitly authorized.
- Close an item only after its full acceptance criteria are met. Record
  discovered gaps with the item rather than hiding them.

## Verify and hand off

- Check the build manifest. Reuse valid binaries and fixtures. Run the smallest
  relevant test during work, then applicable source comparisons, regression
  tests, formatting, strict lint and affected builds. Broaden checks when the
  change or a failure calls for it. Capture verbose output in ignored logs and
  return the result or relevant error lines.
- Report the behavior, evidence and remaining gaps for closures. Distinguish
  unit tests, executed-source comparisons, UI checks and compilation. Keep the
  handoff to the contract, changed files, verified results, unresolved facts
  and next command. Link longer history.
- Follow token limits the owner gives. Report usage only when measured.

## Finding and downloading models and textures

- Use `tools/asset-fetch/fetch.py` (see [its README](tools/asset-fetch/README.md)).
  It searches Sketchfab (models, needs `SKETCHFAB_TOKEN` in the git-ignored `.env`),
  Poly Haven (models and textures, CC0) and ambientCG (textures, CC0, no key).
  Do not use `web__run` or hand-written API calls for these sites.
- Search with `search "<query>" --kind model|texture|any --source all|<name> --sheet`.
  Open the contact sheet it writes to `ffers-art-source/previews/last-search.png`
  to check thumbnails before downloading.
- Downloads go to `../ffers-art-source/<source>/<id>/`, outside the repo, with a
  `meta.json` recording author, author URL, licence, source URL and a ready-made
  `credit` line; a download with no author is refused. Accept only CC0 or CC BY unless the
  owner names another licence, and never commit downloads or previews.
- Never print or copy the Sketchfab token, and never use a site login that was pasted
  into chat. Ask the owner to sign in or to download by hand instead.
- Downloads are raw. Converting glTF to the game's `.x` format, or textures to the
  `skins/` layout, is a separate step.

## Tool & shell efficiency (Windows)
- Read files in single contiguous line ranges (e.g., `Get-Content path -TotalCount 300` or `Select-Object -Skip 300 -First 300`), never tiny character/line micro-slices.
- Verify exact filenames with `Get-ChildItem crates/ffe-rs/src` before reading unfamiliar modules.
- Batch related searches into a single `rg` or `Select-String` call rather than sequential single-symbol lookups.

