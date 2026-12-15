# Launcher

Run `launcher.bat` to build the game and launcher and open it. The launcher uses the artwork from the sibling ffe-rs launcher. The game executable must sit beside the launcher.

## Play page (`play_ui.rs`)

- Classic and Modern are two picture tiles: real screenshots of a posed scene (a Turner Class, a station behind and a hyperspace cloud, `Screen::draw_flyby_still`), which the game makes from the player's own files without a window (`ffe-rs --launcher-pictures`, `launcher_pictures.rs`, `pictures.rs`), kept in `saves/launcher-art` and never shipped or committed. Without the art pack Modern's is a preview with the original ship; it is made again when the art arrives, and both when the game folder changes or the game executable is rebuilt or updated. Drawn stand-ins (`tiles.rs`) show until they exist or if they cannot be made. Modern is described as "Enhanced Engine": same rules and saves (presentation only), both from the player's own files; Modern also needs the FFED3D art. Under each tile three lines say what the mode is, what it draws and what it needs.
- The game files and videos are no longer rows on this page: their status lives on the General tab's Game files section (see the 2026-12-11 notes below). The page has no Browse buttons.
- The launch button names the next step (choose the game files, download Modern, show the download, checking, running).

## Settings and About

- **Settings > General**: where a new game starts, the intro (First Encounters, Frontier, none), the way back to the game's own videos once another folder was chosen, and the Modern art pack. "Frontier" is the game's built-in intro (EXP-084, EXP-092) and needs no Elite II; the launcher asks for no Elite II folder and passes none.
- **Settings > Display** (game mode, window, and Classic's rendering, filters and scanlines, hidden under Modern, which ignores them), **Game options** and **Controls**. The control scheme is independent of the game mode, although both use the names Classic and Modern. Settings use the game's `saves/config.cfg` and preserve key remaps (`fullscreen=on` is the launcher's key). Editing is disabled while the game runs and preferences reload when it closes.
- **Classic and Modern** each come with a built-in [feature set](enhancements.md) selected by the game mode.
- **About** holds the verification report, folders, the last game log and updates.

## Modern art pack (`art_ui.rs`, `ffed3d_assets.rs`)

Nothing downloads without consent. The offer states the size, disk space and destination (`ffed3d` beside the launcher). The download can be cancelled and resumed, can continue in the background, and its installed size and folder are shown in Settings > General.

The sidebar's GitHub entry opens https://github.com/louisvarley/ffers. `ffers.exe` carries the launcher's icon (`crates/ffe-rs/build.rs`). Launcher choices use `saves/launcher.cfg`. No game content is copied or bundled.

## Elite Club shareware identification

The supplied 2001 English shareware release (floppy 1.06) is identified by exact size and SHA-256. Browse accepts its outer folder and finds `game/FIRSTENC.DAT`, or the same executable named `FIRSTENC.EXE`. Inspection never renames files. The supplied installation passes all 48 file checks. The shareware is floppy 1.06 ("English Release 1.1 (Remastered Version)"). Its data locations are mapped (`tools/reference/map-layouts.py`) and it imports and plays. Its galaxy table has 339 systems against floppy 1.02's 329; the system tables now take any record count, moving the generator tables after a longer galaxy table. Besides the ten systems, 1.06 differs from 1.02 in 35 models (model 89's program now decodes), the ship statistics, the mission scripts and the version strings. JJFFE 2.8a7's own data has the same 339 systems and strings, so this release is the closest data match to the gameplay reference.

Changing the selected game installation removes `music.bin` from the launcher data root before saving the new folder. Re-selecting the same resolved directory leaves it alone. If deletion fails, the folder change is rejected and the error is shown.

## Updates (2026-11-22)

`update.rs` asks `https://api.github.com/repos/louisvarley/ffers/releases/latest` (through `curl`) when the launcher opens, unless `check_updates=off` in `saves/launcher.cfg` (About > Updates has the toggle and a *Check for updates* button). A tag newer than the launcher's version shows a button in the footer and a dot on About; the button opens the release notes and size (Update now, Later, Skip this version). Nothing opens by itself; the download shows progress and can be cancelled (`update_ui.rs`). On a packaged Windows install it downloads the release's `*-Windows-x64.zip` (the project's `ffers-` file, not the `MyRecomp-` copy), unpacks it with PowerShell, checks every file against the package's `SHA256SUMS.txt` (a file not listed, a mismatch or a path outside the install folder, or under `game`, `saves`, `recordings`, `FMVs`, is refused before anything is written), renames each running program to `<name>.old`, copies the new files in and starts the new launcher; any failure puts the old files back. The `.old` files are removed at the next start. A cargo checkout (a `Cargo.toml` above the launcher) and the non-Windows builds never self-install: the button opens the release page.

Where the launcher keeps its files: beside the program, beside the `.AppImage` file on Linux (`$APPIMAGE`), and for a macOS app bundle beside the `.app` when that folder already holds `game` or `saves`, else in `~/Library/Application Support/ffe-rs`.

## Game files: game.bin and the first run (2026-12-11)

The game reads the original files from `game.bin` directly; nothing is unpacked beside the launcher. `game.bin` is a stored ZIP in the art-pack container (`ffe_content::art_pack`), built from the verified files of the shareware release (`ffe_tools::source::pack_source`). The importer reads a folder or the pack through `ffe_tools::GameSource` (`source.rs`): both give the same inspection and the same cache (an ignored test checks the shareware pair with `FFE_SHAREWARE_GAME`).

On the first run, with no game files, the launcher asks to download the Elite Club shareware (`shareware_ui.rs`). The download (`shareware.rs`, URL `DOWNLOAD_URL`) is unpacked in memory, the folder holding `FIRSTENC.DAT` is taken, and the pack is written only if the inspection passes. Without the game files Classic and Modern are greyed out. After the download a dialog explains the FMVs and asks whether to download FFED3D; Modern is greyed out until FFED3D is installed.

Settings > Display no longer has "Play in" and Performance is labelled "(modern only)" and greyed out in Classic. The General tab's Game files section shows a green tick for the shareware (`game.bin`), FFED3D and the FMVs (323 AVI files in `FMVs`). The Play page has no status rows: its Classic and Modern tiles, their explainer lines and the launch button share the page.

FFED3D art stays as a folder (`ffed3d`), not a `ffed3d.bin`: the pack code holds every file in memory, which is about 736 MB for the art. The FFED3D archive's `DATA` folder holds 324 AVI clips and 323 BMP stills; the install copies them into `FMVs` (`extract_fmvs`), keeping any file already there. An installation that predates this can use Copy from FFED3D on the Game files row, which reads `FFED3DAJ.zip` from the game folder.

The launcher plays only the shareware pack `game.bin` beside it (`config::game_pack`). A `game/` folder is no longer used, so without `game.bin` the first-run prompt offers the download. Folders saved in `launcher.cfg` by older builds are ignored. Tile pictures are cropped to the tile's shape instead of stretched.
