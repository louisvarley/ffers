//! Simplified distant meshes for `assets/Props`.
//!
//! `ffe-tools prop-lod` reads each prop's source OBJ the way the game does, simplifies it
//! (per material, so no material ever merges into another) with meshoptimizer's
//! attribute-aware edge collapse, and writes `lod/low.obj` and `lod/low.mtl` beside the
//! prop's `model.toml`, then names it there as `low_mesh`. The game draws that mesh in place
//! of the full one beyond its detail distance.
//!
//! The game scales and centres a model from its own bounds, so a low mesh whose bounds differ
//! from the full mesh would sit and size differently. Each result is checked against the full
//! bounds and the reduction is eased until it fits (or the prop is left alone).

use ffe_content::model_art::ObjectArt;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Options {
    pub assets: PathBuf,
    /// Props to do; empty for all.
    pub props: Vec<String>,
    /// Share of the triangles to keep.
    pub ratio: f32,
    pub max_triangles: usize,
    pub min_triangles: usize,
    /// meshoptimizer's error limit, relative to the mesh's extent.
    pub error: f32,
    /// Props with fewer triangles than this are already light and are left alone.
    pub only_over: usize,
    pub dry_run: bool,
    /// Do props that already name a `low_mesh`.
    pub force: bool,
    /// The folder of models under `assets`.
    pub folder: String,
    /// The simplified mesh's name under `lod/`. Only `Props`' `low` is named in its
    /// manifest; other copies are found by their names.
    pub output: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            assets: PathBuf::from("assets"),
            props: Vec::new(),
            ratio: 0.12,
            max_triangles: 6_000,
            min_triangles: 300,
            error: 0.03,
            only_over: 2_000,
            dry_run: false,
            force: false,
            folder: "Props".to_owned(),
            output: "low".to_owned(),
        }
    }
}

/// One corner as the OBJ gives it: position, normal (zero when absent), texture coordinate.
type Corner = [f32; 8];

#[derive(Default)]
struct Selected {
    /// Triangles by material, in file order.
    by_material: BTreeMap<String, Vec<[Corner; 3]>>,
    low: [f32; 3],
    high: [f32; 3],
}

impl Selected {
    fn triangles(&self) -> usize {
        self.by_material.values().map(Vec::len).sum()
    }
}

fn lookup<const N: usize>(values: &[[f32; N]], field: &str) -> Option<[f32; N]> {
    let index = field.parse::<isize>().ok()?;
    let index = if index < 0 {
        values.len().checked_sub(index.unsigned_abs())?
    } else {
        usize::try_from(index).ok()?.checked_sub(1)?
    };
    values.get(index).copied()
}

fn vector<const N: usize>(fields: &mut std::str::SplitWhitespace<'_>) -> Option<[f32; N]> {
    let mut values = [0.0; N];
    for value in &mut values {
        *value = fields.next()?.parse::<f32>().ok()?;
        if !value.is_finite() {
            return None;
        }
    }
    Some(values)
}

/// The triangles of the OBJ's objects that `wanted` accepts, read as the game reads them.
fn read_obj(text: &str, wanted: impl Fn(&str) -> bool) -> Option<Selected> {
    let (mut positions, mut normals, mut uvs) = (Vec::new(), Vec::new(), Vec::new());
    let (mut object, mut material) = ("", "");
    let mut out = Selected {
        low: [f32::INFINITY; 3],
        high: [f32::NEG_INFINITY; 3],
        ..Selected::default()
    };
    for line in text.lines() {
        let line = line.split('#').next()?.trim();
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("v") => positions.push(vector::<3>(&mut fields)?),
            Some("vt") => uvs.push(vector::<2>(&mut fields)?),
            Some("vn") => normals.push(vector::<3>(&mut fields)?),
            Some("o") => object = line.split_once(char::is_whitespace)?.1.trim(),
            Some("usemtl") => material = line.split_once(char::is_whitespace)?.1.trim(),
            Some("f") if wanted(object) => {
                let mut polygon: Vec<Corner> = Vec::new();
                for field in fields {
                    let mut indices = field.split('/');
                    let at = lookup(&positions, indices.next()?)?;
                    let uv = indices
                        .next()
                        .and_then(|index| lookup(&uvs, index))
                        .unwrap_or([0.5; 2]);
                    let normal = indices
                        .next()
                        .and_then(|index| lookup(&normals, index))
                        .unwrap_or([0.0; 3]);
                    for axis in 0..3 {
                        out.low[axis] = out.low[axis].min(at[axis]);
                        out.high[axis] = out.high[axis].max(at[axis]);
                    }
                    polygon.push([
                        at[0], at[1], at[2], normal[0], normal[1], normal[2], uv[0], uv[1],
                    ]);
                }
                if polygon.len() < 3 {
                    return None;
                }
                let list = out.by_material.entry(material.to_owned()).or_default();
                for edge in polygon[1..].windows(2) {
                    list.push([polygon[0], edge[0], edge[1]]);
                }
            }
            _ => {}
        }
    }
    (out.triangles() > 0).then_some(out)
}

/// Simplify one material's triangles to about `target` triangles. Returns its corners,
/// triangles as corner indices, and the error meshoptimizer reports.
fn simplify(
    triangles: &[[Corner; 3]],
    target: usize,
    error: f32,
    pin: Option<([f32; 3], [f32; 3])>,
) -> Result<(Vec<Corner>, Vec<u32>, f32), String> {
    let mut welded: HashMap<[u32; 8], u32> = HashMap::new();
    let mut corners: Vec<Corner> = Vec::new();
    let mut indices: Vec<u32> = Vec::with_capacity(triangles.len() * 3);
    for corner in triangles.iter().flatten() {
        let key = corner.map(f32::to_bits);
        let index = *welded.entry(key).or_insert_with(|| {
            corners.push(*corner);
            corners.len() as u32 - 1
        });
        indices.push(index);
    }
    // Drop triangles that welding made degenerate.
    let indices: Vec<u32> = indices
        .chunks_exact(3)
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .flatten()
        .copied()
        .collect();
    if indices.is_empty() {
        return Ok((corners, indices, 0.0));
    }
    let bytes: &[u8] = bytemuck_cast(&corners);
    let adapter = meshopt::VertexDataAdapter::new(bytes, std::mem::size_of::<Corner>(), 0)
        .map_err(|error| error.to_string())?;
    // Normals and texture coordinates steer the collapses, so shading and the atlas survive.
    let attributes: Vec<f32> = corners
        .iter()
        .flat_map(|c| [c[3], c[4], c[5], c[6], c[7]])
        .collect();
    let weights = [0.5, 0.5, 0.5, 1.0, 1.0];
    // Corners on the model's bounds can be pinned, so that the bounds cannot drift.
    let lock: Vec<bool> = match pin {
        Some((low, high)) => {
            let size = (0..3).map(|a| high[a] - low[a]).fold(0.0_f32, f32::max);
            let near = 0.0005 * size;
            corners
                .iter()
                .map(|c| {
                    (0..3).any(|a| (c[a] - low[a]).abs() <= near || (c[a] - high[a]).abs() <= near)
                })
                .collect()
        }
        None => vec![false; corners.len()],
    };
    let mut result_error = 0.0;
    let simplified = meshopt::simplify_with_attributes_and_locks(
        &indices,
        &adapter,
        &attributes,
        &weights,
        // The spacing of the attributes, in bytes.
        std::mem::size_of_val(&weights),
        &lock,
        (target * 3).min(indices.len()),
        error,
        meshopt::SimplifyOptions::Prune | meshopt::SimplifyOptions::Permissive,
        Some(&mut result_error),
    );
    Ok((corners, simplified, result_error))
}

fn bytemuck_cast(corners: &[Corner]) -> &[u8] {
    // SAFETY: `Corner` is eight f32s: no padding, any bit pattern is a valid byte string.
    unsafe { std::slice::from_raw_parts(corners.as_ptr().cast(), std::mem::size_of_val(corners)) }
}

struct Result_ {
    /// The OBJ and the materials it uses.
    obj: String,
    materials: Vec<String>,
    triangles: usize,
    error: f32,
}

fn build(
    selected: &Selected,
    target_total: usize,
    options: &Options,
    pinned: bool,
) -> Result<Result_, String> {
    let total = selected.triangles();
    let mut obj = String::from(
        "# Simplified by ffe-tools prop-lod. Derived from the full-detail model.\nmtllib low.mtl\no low\n",
    );
    let (mut v, mut vt, mut vn) = (1_usize, 1_usize, 1_usize);
    let (mut triangles, mut worst) = (0, 0.0_f32);
    let mut materials = Vec::new();
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for (material, list) in &selected.by_material {
        let share = (target_total as f64 * list.len() as f64 / total as f64).ceil() as usize;
        let (corners, indices, error) = simplify(
            list,
            share.max(4),
            options.error,
            pinned.then_some((selected.low, selected.high)),
        )?;
        if indices.is_empty() {
            continue;
        }
        worst = worst.max(error);
        // Only the corners the result still uses.
        let mut used: Vec<u32> = indices.clone();
        used.sort_unstable();
        used.dedup();
        let remap: HashMap<u32, usize> = used
            .iter()
            .enumerate()
            .map(|(new, old)| (*old, new))
            .collect();
        let _ = writeln!(obj, "usemtl {material}");
        for old in &used {
            let c = corners[*old as usize];
            for axis in 0..3 {
                low[axis] = low[axis].min(c[axis]);
                high[axis] = high[axis].max(c[axis]);
            }
            let _ = writeln!(obj, "v {} {} {}", c[0], c[1], c[2]);
        }
        for old in &used {
            let c = corners[*old as usize];
            let _ = writeln!(obj, "vt {} {}", c[6], c[7]);
        }
        let has_normals = used
            .iter()
            .any(|old| corners[*old as usize][3..6] != [0.0; 3]);
        if has_normals {
            for old in &used {
                let c = corners[*old as usize];
                let _ = writeln!(obj, "vn {} {} {}", c[3], c[4], c[5]);
            }
        }
        for t in indices.chunks_exact(3) {
            let corner = |i: u32| {
                let n = remap[&i];
                if has_normals {
                    format!("{}/{}/{}", v + n, vt + n, vn + n)
                } else {
                    format!("{}/{}", v + n, vt + n)
                }
            };
            let _ = writeln!(obj, "f {} {} {}", corner(t[0]), corner(t[1]), corner(t[2]));
            triangles += 1;
        }
        v += used.len();
        vt += used.len();
        if has_normals {
            vn += used.len();
        }
        materials.push(material.clone());
    }
    // The game scales and centres a model from its bounds, so they must not drift.
    let extent = |a: [f32; 3], b: [f32; 3], axis: usize| b[axis] - a[axis];
    let size = extent(selected.low, selected.high, 0)
        .max(extent(selected.low, selected.high, 2))
        .max(1e-6);
    let tolerance = 0.005 * size;
    let fits = (0..3).all(|axis| {
        (low[axis] - selected.low[axis]).abs() <= tolerance
            && (high[axis] - selected.high[axis]).abs() <= tolerance
    });
    if !fits {
        return Err("its bounds would change".into());
    }
    Ok(Result_ {
        obj,
        materials,
        triangles,
        error: worst,
    })
}

/// The `newmtl` blocks of `mtl` named in `used`, verbatim.
fn material_blocks(mtl: &str, used: &[String]) -> String {
    let mut out = String::new();
    let mut keep = false;
    for line in mtl.lines() {
        if let Some(name) = line.trim().strip_prefix("newmtl ") {
            keep = used.iter().any(|u| u == name.trim());
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Make one prop's low mesh. `Ok(Some(line))` says what was done.
fn do_prop(folder: &Path, name: &str, options: &Options) -> Result<Option<String>, String> {
    let manifest_path = folder.join("model.toml");
    let manifest_bytes = std::fs::read(&manifest_path).map_err(|error| error.to_string())?;
    let art = ObjectArt::read(&manifest_bytes)?;
    let named = options.folder == "Props" && options.output == "low";
    let written = folder.join("lod").join(format!("{}.obj", options.output));
    if (named && art.low_mesh.is_some() || !named && written.exists()) && !options.force {
        return Ok(None);
    }
    let props = options.assets.join(&options.folder);
    let root = art.library.as_ref().map_or_else(
        || folder.to_path_buf(),
        |lib| props.join("_sources").join(lib),
    );
    let (mesh, mtl, filtered) = if let Some(runtime) = &art.runtime_mesh {
        let mesh = folder.join(runtime);
        let mtl = mesh.with_extension("mtl");
        (mesh, mtl, false)
    } else {
        let local = folder.join(&art.mesh);
        let mesh = if local.exists() {
            local
        } else {
            root.join(&art.mesh)
        };
        let mtl = art
            .materials
            .as_ref()
            .map_or_else(|| mesh.with_extension("mtl"), |m| root.join(m));
        (mesh, mtl, true)
    };
    if mesh.extension().is_none_or(|e| e != "obj") {
        return Ok(Some(format!("{name}: skipped, the source is not an OBJ")));
    }
    let text = std::fs::read(&mesh).map_err(|error| format!("{}: {error}", mesh.display()))?;
    let text = String::from_utf8_lossy(&text);
    let selectors: &[String] = if name == "pad" {
        &art.objects[..art.objects.len().min(1)]
    } else {
        &art.objects
    };
    let selected = read_obj(&text, |object| {
        !filtered
            || (art.object.as_deref().is_none_or(|w| object == w)
                && (selectors.is_empty() || selectors.iter().any(|w| object == w)))
    })
    .ok_or_else(|| format!("{name}: no geometry"))?;
    let total = selected.triangles();
    if total < options.only_over {
        return Ok(Some(format!("{name}: {total} triangles, already light")));
    }
    let target = ((total as f32 * options.ratio) as usize)
        .clamp(options.min_triangles, options.max_triangles)
        .min(total);
    // The tightest error limit that reaches the target keeps the model most faithful: try
    // free, then pinned to the bounds, at each limit, and keep the lightest result that fits
    // when none reaches it.
    let mut result: Option<Result_> = None;
    'search: for scale in [1.0_f32, 2.0, 4.0, 8.0] {
        let tuned = Options {
            error: (options.error * scale).min(0.3),
            ..options.clone()
        };
        for pinned in [false, true] {
            let Ok(done) = build(&selected, target, &tuned, pinned) else {
                continue;
            };
            let reached = done.triangles as f32 <= target as f32 * 1.3;
            if result
                .as_ref()
                .is_none_or(|best| done.triangles < best.triangles)
            {
                result = Some(done);
            }
            if reached {
                break 'search;
            }
        }
    }
    let Some(result) = result else {
        return Ok(Some(format!(
            "{name}: left alone, no reduction kept its bounds"
        )));
    };
    let mtl_text = std::fs::read(&mtl).map(|b| String::from_utf8_lossy(&b).into_owned());
    let mtl_text = mtl_text.unwrap_or_default();
    let blocks = material_blocks(&mtl_text, &result.materials);
    let note = format!(
        "{name}: {total} -> {} triangles (error {:.4}), {} materials",
        result.triangles,
        result.error,
        result.materials.len()
    );
    if options.dry_run {
        return Ok(Some(format!("{note} (dry run)")));
    }
    let lod = folder.join("lod");
    std::fs::create_dir_all(&lod).map_err(|error| error.to_string())?;
    std::fs::write(&written, result.obj).map_err(|error| error.to_string())?;
    std::fs::write(written.with_extension("mtl"), blocks).map_err(|error| error.to_string())?;
    if named && art.low_mesh.is_none() {
        let existing = String::from_utf8_lossy(&manifest_bytes).into_owned();
        let newline = if existing.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let updated = format!("low_mesh = \"lod/low.obj\"{newline}{existing}");
        std::fs::write(&manifest_path, updated).map_err(|error| error.to_string())?;
    }
    Ok(Some(note))
}

/// Do the props `options` selects; returns a line for each.
pub fn run(options: &Options) -> Result<Vec<String>, String> {
    let props = options.assets.join(&options.folder);
    let mut names: Vec<String> = std::fs::read_dir(&props)
        .map_err(|error| format!("{}: {error}", props.display()))?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("model.toml").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| options.props.is_empty() || options.props.contains(name))
        .collect();
    names.sort();
    let mut lines = Vec::new();
    for name in names {
        match do_prop(&props.join(&name), &name, options) {
            Ok(Some(line)) => lines.push(line),
            Ok(None) => {}
            Err(error) => lines.push(format!("{name}: failed: {error}")),
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bumpy grid, `n` squares a side, as an OBJ with one material.
    fn grid(n: usize) -> String {
        let mut obj = String::from("o plate\nusemtl metal\n");
        for j in 0..=n {
            for i in 0..=n {
                let z = ((i as f32 * 0.7).sin() + (j as f32 * 0.5).cos()) * 0.02;
                let _ = writeln!(obj, "v {} {} {}", i as f32, z, j as f32);
                let _ = writeln!(obj, "vt {} {}", i as f32 / n as f32, j as f32 / n as f32);
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = j * (n + 1) + i + 1;
                let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
                let _ = writeln!(obj, "f {a}/{a} {b}/{b} {d}/{d} {c}/{c}");
            }
        }
        obj
    }

    #[test]
    fn a_heavy_prop_gets_a_lighter_mesh_with_the_same_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Props/plate");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mesh.obj"), grid(60)).unwrap();
        std::fs::write(
            folder.join("mesh.mtl"),
            "newmtl metal\nKd 0.5 0.5 0.5\nnewmtl other\nKd 1 0 0\n",
        )
        .unwrap();
        std::fs::write(
            folder.join("model.toml"),
            "mesh = \"mesh.obj\"\nplacement = [60.0, 60.0, 0.0]\n",
        )
        .unwrap();
        let options = Options {
            assets: dir.path().to_path_buf(),
            ..Options::default()
        };
        let lines = run(&options).unwrap();
        assert!(lines[0].contains("->"), "{lines:?}");
        let low = std::fs::read_to_string(folder.join("lod/low.obj")).unwrap();
        let faces = low.lines().filter(|l| l.starts_with("f ")).count();
        assert!(faces > 0 && faces < 7_200 / 4, "{faces} triangles");
        let mtl = std::fs::read_to_string(folder.join("lod/low.mtl")).unwrap();
        assert!(mtl.contains("newmtl metal") && !mtl.contains("newmtl other"));
        let manifest = std::fs::read_to_string(folder.join("model.toml")).unwrap();
        assert!(manifest.starts_with("low_mesh = \"lod/low.obj\""));
        ObjectArt::read(manifest.as_bytes()).unwrap();
        // A second run leaves it alone.
        assert!(run(&options).unwrap().is_empty());
    }

    #[test]
    fn a_light_prop_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Props/tiny");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mesh.obj"), grid(10)).unwrap();
        std::fs::write(folder.join("model.toml"), "mesh = \"mesh.obj\"\n").unwrap();
        let options = Options {
            assets: dir.path().to_path_buf(),
            ..Options::default()
        };
        let lines = run(&options).unwrap();
        assert!(lines[0].contains("already light"), "{lines:?}");
        assert!(!folder.join("lod").exists());
    }
}
