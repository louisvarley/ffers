use ffe_tools::{inspect_game, Inspection};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
ffe-tools: local First Encounters installation tools

Usage:
  ffe-tools inspect-game [--game <directory>] [--json]
  ffe-tools export-external --game <directory> --out <new-directory> [--json]
  ffe-tools export-images --game <directory> --out <new-directory> [--json]
  ffe-tools export-media --game <directory> --out <FMVs-directory> [--json]
  ffe-tools build-data --game <directory> --out <new-file> [--json]
  ffe-tools inspect-data --data <file> [--json]
  ffe-tools verify-reference --vectors <jsonl> --state <jsonl> [--json]
  ffe-tools model-census [--game <directory>] [--json]
  ffe-tools pack-assets [--assets <directory>] [--out <file>]  (assets)
  ffe-tools pack-frontier-intro [--elite-ii <directory>] [--out <file>]
  ffe-tools prop-lod [--assets <directory>] [--prop <name>]... [--ratio 0.12] [--max-triangles 6000]
                     [--min-triangles 300] [--error 0.02] [--only-over 2000] [--force] [--dry-run]
  ffe-tools texture-tiers [--assets <directory>] [--force] [--dry-run]
  ffe-tools --help
  ffe-tools --version

Defaults to game beside this executable, not the shell working directory.
Inspection is read-only. Exit codes: 0 passed/help, 1 invalid installation,
2 command, fatal directory or output failure. Per-file errors cause exit 1.
A recognized version is not proof of a working game converter.
export-external converts only six cockpit BMPs and 23 PCM effects, with
per-image UHD guidance and a contact sheet. It never overwrites an output.
export-images exports every bitmap the game draws (cabins, 345 embedded
sprites/textures, two raw texture blocks, the main font) as original-size PNGs
with a manifest, UHD sizes.csv, excluded.json and a contact sheet, for local
upscaling. It never overwrites an output and is not a graphics pack.
build-data imports 345 bitmaps, two raw texture blocks, the fixed low palette, cabins and
effects and main font into a deterministic partial cache. V3 adds two original
station vertex programs; v4/v5 add root commands/normals and v6 the original sine table; v7 imports every model that decodes; v8 adds the texture descriptor table and the 12-bit fixed colour map (floppy 1.02).
inspect-data verifies every entry. The cache is a partial import, not a
complete conversion of the game: music is not in it (the launcher renders all 17
tracks into music.bin) and parts of the executable's data remain unimported, so
inspect-data's own report lists what is missing for the profile.
verify-reference compares fixed legacy RNG/timer vectors and bounded new-game
clock transitions against native Rust primitives. It is not full flight validation.
pack-assets builds asset.bin from assets, skipping local work/source folders and
Markdown. Copies under assets/ffed3d are compared with the sibling ffed3d install;
unchanged files are left out, and changed files are stored at FFED3D's paths.
The packaging scripts run it. It replaces an old one.
texture-tiers writes 2048, 1024 and 512 pixel copies (name_2048.png and so on) of every texture
under assets/Props and assets/Cargo that is larger, and lists them under texture_tiers in the
manifests that declare maps. Rerunning it only does what is missing or out of date. Run it
after adding art.
prop-lod writes a simplified distant mesh (lod/low.obj and low.mtl) for each prop under
assets/Props that is heavy, and names it as low_mesh in its model.toml. It is
deterministic and keeps each prop's bounds; props already light, or with a low_mesh, are
left alone unless --force. --dry-run only reports.
pack-frontier-intro copies the Frontier: Elite II intro from your own copy into
frontier-intro.bin, which the game then shows it from without that copy. It is
Elite II's content: keep it private. It replaces an old one.
model-census reports, read-only, how far each of the 465 original models gets
through native import, decoding and execution, and what blocks the rest.
";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    InspectGame,
    ExportExternal,
    ExportImages,
    ExportMedia,
    BuildData,
    InspectData,
    VerifyReference,
    ModelCensus,
}

struct Options {
    command: Command,
    game: PathBuf,
    json: bool,
    output: Option<PathBuf>,
    data: Option<PathBuf>,
    vectors: Option<PathBuf>,
    state: Option<PathBuf>,
}

fn parse_options(args: Vec<OsString>) -> Result<Options, String> {
    let mut game = None;
    let mut json = false;
    let mut output = None;
    let mut data = None;
    let mut vectors = None;
    let mut state = None;
    let mut args = args.into_iter();
    let command = args
        .next()
        .ok_or("Expected a command. Use --help for usage.")?;
    let command = if command == "inspect-game" {
        Command::InspectGame
    } else if command == "export-external" {
        Command::ExportExternal
    } else if command == "export-images" {
        Command::ExportImages
    } else if command == "export-media" {
        Command::ExportMedia
    } else if command == "build-data" {
        Command::BuildData
    } else if command == "inspect-data" {
        Command::InspectData
    } else if command == "verify-reference" {
        Command::VerifyReference
    } else if command == "model-census" {
        Command::ModelCensus
    } else {
        return Err("Unknown command. Use --help for usage.".to_owned());
    };
    let exporting = matches!(
        command,
        Command::ExportExternal | Command::ExportImages | Command::ExportMedia | Command::BuildData
    );
    while let Some(arg) = args.next() {
        if arg == "--game"
            && matches!(
                command,
                Command::InspectGame
                    | Command::ExportExternal
                    | Command::ExportMedia
                    | Command::ExportImages
                    | Command::BuildData
                    | Command::ModelCensus
            )
        {
            if game.is_some() {
                return Err("--game was supplied more than once.".to_owned());
            }
            let value = args.next().ok_or("--game requires a directory.")?;
            if value.is_empty() || value.to_string_lossy().starts_with("--") {
                return Err("--game requires a directory, not another option.".to_owned());
            }
            game = Some(PathBuf::from(value));
        } else if arg == "--out" && exporting && output.is_none() {
            let value = args.next().ok_or("--out requires a new destination.")?;
            if value.is_empty() || value.to_string_lossy().starts_with("--") {
                return Err("--out requires a destination, not another option.".to_owned());
            }
            output = Some(PathBuf::from(value));
        } else if arg == "--data" && command == Command::InspectData && data.is_none() {
            let value = args.next().ok_or("--data requires a cache file.")?;
            if value.is_empty() || value.to_string_lossy().starts_with("--") {
                return Err("--data requires a cache file, not another option.".to_owned());
            }
            data = Some(PathBuf::from(value));
        } else if command == Command::VerifyReference
            && ((arg == "--vectors" && vectors.is_none()) || (arg == "--state" && state.is_none()))
        {
            let value = args
                .next()
                .ok_or("reference option requires a trace path")?;
            if value.is_empty() || value.to_string_lossy().starts_with("--") {
                return Err("reference option requires a path, not another option".to_owned());
            }
            if arg == "--vectors" {
                vectors = Some(PathBuf::from(value));
            } else {
                state = Some(PathBuf::from(value));
            }
        } else if arg == "--json" && !json {
            json = true;
        } else {
            return Err(format!(
                "Unknown or duplicate argument: {}",
                arg.to_string_lossy()
            ));
        }
    }
    if exporting && output.is_none() {
        return Err("Export/build requires --out <new-destination>.".to_owned());
    }
    if command == Command::InspectData && data.is_none() {
        return Err("inspect-data requires --data <file>.".to_owned());
    }
    if command == Command::VerifyReference && (vectors.is_none() || state.is_none()) {
        return Err("verify-reference requires --vectors <jsonl> and --state <jsonl>.".to_owned());
    }
    let game = match game {
        Some(path) => path,
        None => std::env::current_exe()
            .map_err(|error| format!("Cannot resolve executable location: {error}"))?
            .parent()
            .ok_or("Executable has no parent directory.")?
            .join("game"),
    };
    Ok(Options {
        command,
        game,
        json,
        output,
        data,
        vectors,
        state,
    })
}

fn write_report(output: &mut impl Write, report: &Inspection, json: bool) -> Result<(), String> {
    if json {
        serde_json::to_writer_pretty(&mut *output, report)
            .map_err(|error| format!("Cannot write JSON report: {error}"))?;
        writeln!(output).map_err(|error| error.to_string())?;
    } else {
        writeln!(
            output,
            "Source: {}\nGameplay reference: {}\nInspection: {}\nFiles fingerprinted: {}\nOptional media: {} AVI, {} BMP",
            report.source_profile.map_or("unrecognized", |profile| profile.id),
            report.simulation_reference,
            if report.inspection_passed { "passed" } else { "FAILED" },
            report.files.len(),
            report.optional_media.avi_files,
            report.optional_media.bmp_files,
        ).map_err(|error| error.to_string())?;
        for diagnostic in &report.diagnostics {
            writeln!(
                output,
                "{:?} [{}] {}: {}",
                diagnostic.severity, diagnostic.code, diagnostic.path, diagnostic.message
            )
            .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn run() -> Result<u8, String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut output = io::stdout().lock();
    if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
        output
            .write_all(HELP.as_bytes())
            .map_err(|error| error.to_string())?;
        return Ok(0);
    }
    if args.len() == 1 && args[0] == "--version" {
        writeln!(output, "ffe-tools {}", env!("CARGO_PKG_VERSION"))
            .map_err(|error| error.to_string())?;
        return Ok(0);
    }
    if args.first().is_some_and(|arg| arg == "pack-assets") {
        let mut assets = PathBuf::from("assets");
        let mut out = PathBuf::from("asset.bin");
        for pair in args[1..].chunks(2) {
            match pair {
                [flag, value] if flag == "--assets" => assets = value.into(),
                [flag, value] if flag == "--out" => out = value.into(),
                _ => return Err("pack-assets takes --assets <directory> --out <file>.".to_owned()),
            }
        }
        let line = ffe_tools::assets::pack_assets(&assets, &out)?;
        writeln!(output, "{line}").map_err(|error| error.to_string())?;
        return Ok(0);
    }
    if args.first().is_some_and(|arg| arg == "texture-tiers") {
        let mut options = ffe_tools::texture_tiers::Options::default();
        let words: Vec<String> = args[1..]
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let mut rest = words.iter();
        while let Some(flag) = rest.next() {
            match flag.as_str() {
                "--assets" => {
                    options.assets = rest
                        .next()
                        .ok_or("texture-tiers: --assets needs a value.")?
                        .into()
                }
                "--force" => options.force = true,
                "--dry-run" => options.dry_run = true,
                other => return Err(format!("texture-tiers: unknown option {other}.")),
            }
        }
        let report = ffe_tools::texture_tiers::run(&options)?;
        writeln!(
            output,
            "texture-tiers: {} textures, {} copies {}, {} up to date, {} manifests {}",
            report.sources,
            report.written,
            if options.dry_run {
                "to write"
            } else {
                "written"
            },
            report.up_to_date,
            report.manifests_changed,
            if options.dry_run {
                "to update"
            } else {
                "updated"
            },
        )
        .map_err(|error| error.to_string())?;
        for path in &report.unreadable {
            writeln!(output, "  could not read or write {path}")
                .map_err(|error| error.to_string())?;
        }
        return Ok(0);
    }
    if args.first().is_some_and(|arg| arg == "prop-lod") {
        let mut options = ffe_tools::prop_lod::Options::default();
        let words: Vec<String> = args[1..]
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let mut rest = words.iter();
        while let Some(flag) = rest.next() {
            let mut value = |name: &str| {
                rest.next()
                    .cloned()
                    .ok_or_else(|| format!("prop-lod: {name} needs a value."))
            };
            let number = |text: String| {
                text.parse::<f32>()
                    .map_err(|_| format!("prop-lod: {text} is not a number."))
            };
            match flag.as_str() {
                "--assets" => options.assets = value("--assets")?.into(),
                "--prop" => options.props.push(value("--prop")?),
                "--ratio" => options.ratio = number(value("--ratio")?)?,
                "--error" => options.error = number(value("--error")?)?,
                "--max-triangles" => {
                    options.max_triangles = number(value(flag.as_str())?)? as usize
                }
                "--min-triangles" => {
                    options.min_triangles = number(value(flag.as_str())?)? as usize
                }
                "--only-over" => options.only_over = number(value(flag.as_str())?)? as usize,
                "--folder" => options.folder = value("--folder")?,
                "--output" => options.output = value("--output")?,
                "--force" => options.force = true,
                "--dry-run" => options.dry_run = true,
                other => return Err(format!("prop-lod: unknown option {other}.")),
            }
        }
        for line in ffe_tools::prop_lod::run(&options)? {
            writeln!(output, "{line}").map_err(|error| error.to_string())?;
        }
        return Ok(0);
    }
    if args.first().is_some_and(|arg| arg == "pack-frontier-intro") {
        use ffe_content::fe2_intro;
        let mut folder = PathBuf::from("elite2");
        let mut out = PathBuf::from(fe2_intro::PACK);
        for pair in args[1..].chunks(2) {
            match pair {
                [flag, value] if flag == "--elite-ii" => folder = value.into(),
                [flag, value] if flag == "--out" => out = value.into(),
                _ => {
                    return Err(
                        "pack-frontier-intro takes --elite-ii <directory> --out <file>.".to_owned(),
                    )
                }
            }
        }
        let bytes = fe2_intro::pack(&fe2_intro::load(&folder)?);
        std::fs::write(&out, &bytes)
            .map_err(|error| format!("Cannot write {}: {error}", out.display()))?;
        writeln!(output, "Wrote {} ({} bytes).", out.display(), bytes.len())
            .map_err(|error| error.to_string())?;
        return Ok(0);
    }
    let options = parse_options(args)?;
    if options.command == Command::ModelCensus {
        let census = ffe_tools::census::model_census(&options.game)?;
        if options.json {
            serde_json::to_writer_pretty(&mut output, &census)
                .map_err(|error| error.to_string())?;
            writeln!(output).map_err(|error| error.to_string())?;
        } else {
            writeln!(
                output,
                "Source: {}\nModels executed natively: {} of {}\nBlockers:",
                census.source_profile, census.executed, census.models
            )
            .map_err(|error| error.to_string())?;
            for (blocker, count) in &census.blockers {
                writeln!(output, "  {count:4}  {blocker}").map_err(|error| error.to_string())?;
            }
            writeln!(output, "Synthetic inputs; glyphs/children not executed; not verified against the original.")
                .map_err(|error| error.to_string())?;
        }
        return Ok(0);
    }
    if options.command == Command::VerifyReference {
        let report = ffe_tools::reference::verify_reference(
            options.vectors.as_deref().ok_or("missing --vectors")?,
            options.state.as_deref().ok_or("missing --state")?,
        )?;
        if options.json {
            serde_json::to_writer_pretty(&mut output, &report)
                .map_err(|error| error.to_string())?;
            writeln!(output).map_err(|error| error.to_string())?;
        } else {
            writeln!(output, "Rust/reference match: {} RNG vectors, {} timer vectors, {} new-game clock transitions.\n{} state frames; new game reached at frame {}.\nBounded numeric/state coverage only; flight, docking, trading and save/load are not validated.",
                report.rng_vectors, report.timer_vectors, report.game_clock_transitions,
                report.state_frames, report.new_game_frame).map_err(|error| error.to_string())?;
        }
        return Ok(0);
    }
    if matches!(options.command, Command::InspectData | Command::BuildData) {
        let manifest = if options.command == Command::InspectData {
            ffe_tools::cache::inspect_data(options.data.as_deref().ok_or("missing --data")?)?
        } else {
            ffe_tools::cache::build_data(
                &options.game,
                options.output.as_deref().ok_or("missing --out")?,
            )?
        };
        if options.json {
            serde_json::to_writer_pretty(&mut output, &manifest)
                .map_err(|error| error.to_string())?;
            writeln!(output).map_err(|error| error.to_string())?;
        } else {
            writeln!(output, "Verified content cache v{}: {}\nAssets: {}; source fingerprints: {}\nPartial content only; not a complete game cache. Runtime upper palette, full model-command execution/submodels, gameplay tables, other fonts, journal macro expansion and CD media playback remain unresolved. CD AVI/BMP files, when present, are copied losslessly into FMVs beside the output cache.",
                manifest.format_version, manifest.source_profile, manifest.files.len(), manifest.source_files.len()).map_err(|error| error.to_string())?;
        }
        return Ok(0);
    }
    if options.command == Command::ExportMedia {
        let manifest = ffe_tools::media::export_media(
            &options.game,
            options.output.as_deref().ok_or("missing --out")?,
        )?;
        serde_json::to_writer_pretty(&mut output, &manifest).map_err(|e| e.to_string())?;
        writeln!(output).map_err(|e| e.to_string())?;
        return Ok(0);
    }
    if options.command == Command::ExportImages {
        let destination = options.output.as_deref().ok_or("missing --out")?;
        let manifest = ffe_tools::images::export_images(&options.game, destination)?;
        if options.json {
            serde_json::to_writer_pretty(&mut output, &manifest)
                .map_err(|error| error.to_string())?;
            writeln!(output).map_err(|error| error.to_string())?;
        } else {
            let counts: Vec<_> = manifest
                .counts
                .iter()
                .map(|(category, count)| format!("{count} {category}"))
                .collect();
            let review = manifest
                .images
                .iter()
                .filter(|image| !image.review.is_empty())
                .count();
            writeln!(
                output,
                "Exported {} images to {}: {}.
{review} carry review notes (run-time colours, unfilled slots, upper palette).
Open index.html for previews and sizes.csv for UHD recommendations. No image resizing performed.",
                manifest.images.len(),
                destination.display(),
                counts.join(", ")
            )
            .map_err(|error| error.to_string())?;
        }
        return Ok(0);
    }
    if let Some(destination) = options.output {
        let manifest = ffe_tools::external::export_external(&options.game, &destination)?;
        if options.json {
            serde_json::to_writer_pretty(&mut output, &manifest)
                .map_err(|error| error.to_string())?;
            writeln!(output).map_err(|error| error.to_string())?;
        } else {
            writeln!(output, "Exported {} cockpit images and {} PCM effects to {}.\nPartial export only: embedded game images/models, music and CD media are not converted.\nOpen index.html for previews and sizes.csv for UHD recommendations. No image resizing performed.",
                manifest.images.len(), manifest.sound_effects, destination.display()).map_err(|error| error.to_string())?;
        }
        return Ok(0);
    }
    let report = inspect_game(&options.game)?;
    write_report(&mut output, &report, options.json)?;
    Ok(if report.inspection_passed { 0 } else { 1 })
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_options_accept_both_orders_and_require_output_after_parsing() {
        for arguments in [
            vec![
                "export-external",
                "--game",
                "source",
                "--out",
                "destination",
                "--json",
            ],
            vec![
                "export-external",
                "--json",
                "--out",
                "destination",
                "--game",
                "source",
            ],
        ] {
            let options =
                parse_options(arguments.into_iter().map(OsString::from).collect()).unwrap();
            assert_eq!(options.game, PathBuf::from("source"));
            assert_eq!(options.output, Some(PathBuf::from("destination")));
            assert!(options.json);
        }
        for arguments in [
            vec!["export-external"],
            vec!["export-external", "--game", "source"],
            vec!["export-external", "--out", "one", "--out", "two"],
        ] {
            assert!(parse_options(arguments.into_iter().map(OsString::from).collect()).is_err());
        }
    }
}
