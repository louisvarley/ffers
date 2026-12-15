//! `asset.bin`: the project's art for Modern graphics. The `assets` folder is
//! the editable source and is packed when a release is packaged. Files under
//! `assets/ffed3d` mirror FFED3D's paths and are local reference copies; the
//! packer includes only files that differ from the sibling `ffed3d` install,
//! with the `ffed3d/` prefix removed. Numbered model folders use the same
//! manifest and map paths in loose and packed art.
//!
//! The archive is a deterministic stored ZIP: `manifest.json` first, then the
//! files in path order, each with its size and SHA-256 in the manifest.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The shipped pack, in the game's data folder or beside the program.
pub const PACK_FILE: &str = "asset.bin";
/// A retired name. Released launchers refuse an update that lists it, so no
/// package may hold it; the launcher deletes a copy once `PACK_FILE` is there.
pub const LEGACY_PACK_FILE: &str = "assets.bin";
/// Editable project art and local reference copies.
pub const FOLDER: &str = "assets";
pub const FORMAT: &str = "ffe-rs art pack";
/// Version 2: every file of the folder under its FFED3D path.
pub const FORMAT_VERSION: u32 = 2;
/// Bounds on what a pack may hold.
const MAX_FILES: usize = 8192;
// The original storage-tank Blender library is about 516 MiB.
const MAX_FILE_BYTES: u64 = 640 * 1024 * 1024;
const MAX_PACK_BYTES: u64 = 32 * 1024 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

/// One file of the pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// A PNG's width and height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<[u32; 2]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackManifest {
    pub format: String,
    pub format_version: u32,
    pub files: Vec<PackFile>,
}

/// A read and verified pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtPack {
    pub manifest: PackManifest,
    pub files: BTreeMap<String, Vec<u8>>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// A PNG's width and height from its header.
pub fn png_size(bytes: &[u8]) -> Option<[u32; 2]> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    Some([word(16), word(20)])
}

/// A relative path inside the pack: forward slashes, no `..`, no root.
fn safe(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Every file under `dir` as pack paths, in path order (Windows' `desktop.ini`
/// and `Thumbs.db` left out; links are not followed).
fn files_under(dir: &Path) -> Vec<(String, std::path::PathBuf)> {
    let mut out = Vec::new();
    let mut pending = vec![(String::new(), dir.to_path_buf())];
    while let Some((prefix, path)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db") {
                continue;
            }
            let child = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // The owner's unprocessed model exports live in `../ffers-art-source/new`.
            if kind.is_dir() && !child.eq_ignore_ascii_case("new") {
                pending.push((child, entry.path()));
            } else if kind.is_file() && safe(&child) {
                out.push((child, entry.path()));
            }
        }
    }
    out.sort();
    out
}

/// Build the pack from the folder `dir`: every file under its path.
pub fn build_pack(dir: &Path) -> Result<(Vec<u8>, PackManifest), String> {
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (path, full) in files_under(dir) {
        let bytes = std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(format!(
                "{}: larger than {MAX_FILE_BYTES} bytes",
                full.display()
            ));
        }
        files.insert(path, bytes);
    }
    if files.len() > MAX_FILES {
        return Err(format!("{}: more than {MAX_FILES} files", dir.display()));
    }
    pack(files)
}

/// Build a pack from files already in memory, keyed by their pack paths.
pub fn pack(files: BTreeMap<String, Vec<u8>>) -> Result<(Vec<u8>, PackManifest), String> {
    if let Some(path) = files.keys().find(|path| !safe(path)) {
        return Err(format!("{path}: not a pack path"));
    }
    let manifest = PackManifest {
        format: FORMAT.to_owned(),
        format_version: FORMAT_VERSION,
        files: files
            .iter()
            .map(|(path, bytes)| PackFile {
                path: path.clone(),
                size: bytes.len() as u64,
                sha256: digest(bytes),
                image: png_size(bytes),
            })
            .collect(),
    };
    let bytes = write_archive(Cursor::new(Vec::new()), &manifest, |record, writer| {
        writer
            .write_all(&files[&record.path])
            .map_err(|e| e.to_string())
    })?
    .into_inner();
    read_pack(&bytes)?;
    Ok((bytes, manifest))
}

/// Write a ZIP64 pack without holding the texture bank in memory.
pub fn pack_paths(
    files: &BTreeMap<String, std::path::PathBuf>,
    output: &mut std::fs::File,
) -> Result<PackManifest, String> {
    let mut manifest = PackManifest {
        format: FORMAT.to_owned(),
        format_version: FORMAT_VERSION,
        files: Vec::with_capacity(files.len()),
    };
    let mut paths = std::collections::BTreeSet::new();
    let mut total = 0;
    let mut buffer = vec![0; 1024 * 1024];
    let open = |path: &str| {
        std::fs::File::open(&files[path]).map_err(|e| format!("{}: {e}", files[path].display()))
    };
    for path in files.keys() {
        if !safe(path) || !paths.insert(path.to_ascii_lowercase()) {
            return Err(format!("{path}: invalid or duplicate pack path"));
        }
        let mut file = open(path)?;
        let mut header = [0; 24];
        let count = file.read(&mut header).map_err(|e| e.to_string())?;
        file.rewind().map_err(|e| e.to_string())?;
        let (size, sha256) = stream_payload(file, &mut std::io::sink(), &mut buffer)
            .map_err(|error| format!("{path}: {error}"))?;
        total += size;
        if total > MAX_PACK_BYTES {
            return Err("art pack exceeds the size limit".into());
        }
        manifest.files.push(PackFile {
            path: path.clone(),
            size,
            sha256,
            image: png_size(&header[..count]),
        });
    }
    let output = write_archive(output, &manifest, |record, writer| {
        let (size, sha256) = stream_payload(open(&record.path)?, writer, &mut buffer)
            .map_err(|error| format!("{}: {error}", record.path))?;
        if size != record.size || sha256 != record.sha256 {
            return Err(format!("{} changed during packaging", record.path));
        }
        Ok(())
    })?;
    let size = output.stream_position().map_err(|e| e.to_string())?;
    read_index(output, size)?;
    Ok(manifest)
}

fn stream_payload(
    mut input: impl Read,
    output: &mut impl Write,
    buffer: &mut [u8],
) -> Result<(u64, String), String> {
    let mut digest = Sha256::new();
    let mut size = 0;
    loop {
        let count = input.read(buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        size += count as u64;
        if size > MAX_FILE_BYTES {
            return Err("art pack entry exceeds the size limit".into());
        }
        digest.update(&buffer[..count]);
        output
            .write_all(&buffer[..count])
            .map_err(|e| e.to_string())?;
    }
    Ok((size, format!("{:x}", digest.finalize())))
}

fn write_archive<W: Write + Seek>(
    output: W,
    manifest: &PackManifest,
    mut copy: impl FnMut(&PackFile, &mut ZipWriter<W>) -> Result<(), String>,
) -> Result<W, String> {
    if manifest.files.len() > MAX_FILES {
        return Err("art pack has too many entries".into());
    }
    let mut json = serde_json::to_vec_pretty(manifest).map_err(|e| e.to_string())?;
    json.push(b'\n');
    let mut writer = ZipWriter::new(output);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
        .large_file(true);
    writer
        .start_file("manifest.json", options)
        .map_err(|e| e.to_string())?;
    writer.write_all(&json).map_err(|e| e.to_string())?;
    for record in &manifest.files {
        writer
            .start_file(&record.path, options)
            .map_err(|e| e.to_string())?;
        copy(record, &mut writer)?;
    }
    writer.finish().map_err(|e| e.to_string())
}

/// Read and verify a pack: a stored `manifest.json` first, then exactly the
/// manifest's files in order, each with its size and SHA-256.
pub fn read_pack(bytes: &[u8]) -> Result<ArtPack, String> {
    let (mut archive, manifest) = read_index(Cursor::new(bytes), bytes.len() as u64)?;
    let mut files = BTreeMap::new();
    for (index, record) in manifest.files.iter().enumerate() {
        let entry = archive.by_index(index + 1).map_err(|e| e.to_string())?;
        files.insert(record.path.clone(), read_payload(entry, record)?);
    }
    Ok(ArtPack { manifest, files })
}

fn read_index<R: Read + Seek>(
    reader: R,
    size: u64,
) -> Result<(ZipArchive<R>, PackManifest), String> {
    if size > MAX_PACK_BYTES {
        return Err("art pack exceeds the size limit".to_owned());
    }
    let mut archive = ZipArchive::new(reader).map_err(|e| format!("art pack ZIP: {e}"))?;
    if archive.is_empty() || archive.len() > MAX_FILES + 1 {
        return Err("art pack has an invalid number of entries".to_owned());
    }
    let mut json = Vec::new();
    {
        let mut entry = archive.by_index(0).map_err(|e| e.to_string())?;
        if entry.name() != "manifest.json"
            || entry.size() > MAX_MANIFEST_BYTES
            || entry.compression() != CompressionMethod::Stored
        {
            return Err("art pack must begin with a stored manifest.json".to_owned());
        }
        entry
            .by_ref()
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut json)
            .map_err(|e| e.to_string())?;
    }
    let manifest: PackManifest =
        serde_json::from_slice(&json).map_err(|e| format!("art pack manifest: {e}"))?;
    if manifest.format != FORMAT || manifest.format_version != FORMAT_VERSION {
        return Err(format!(
            "art pack format {} version {} is not {FORMAT} version {FORMAT_VERSION}",
            manifest.format, manifest.format_version
        ));
    }
    if archive.len() != manifest.files.len() + 1 {
        return Err("art pack entries do not match its manifest".to_owned());
    }
    let mut paths = std::collections::BTreeSet::new();
    for (index, record) in manifest.files.iter().enumerate() {
        if !safe(&record.path)
            || record.size > MAX_FILE_BYTES
            || !paths.insert(record.path.to_ascii_lowercase())
        {
            return Err(format!(
                "{}: invalid or duplicate art pack entry",
                record.path
            ));
        }
        let entry = archive.by_index(index + 1).map_err(|e| e.to_string())?;
        if entry.name() != record.path
            || entry.size() != record.size
            || entry.compression() != CompressionMethod::Stored
            || entry.is_dir()
        {
            return Err(format!("{}: unexpected art pack entry", record.path));
        }
    }
    Ok((archive, manifest))
}

fn read_payload(reader: impl Read, record: &PackFile) -> Result<Vec<u8>, String> {
    let mut payload = Vec::new();
    reader
        .take(record.size + 1)
        .read_to_end(&mut payload)
        .map_err(|e| format!("{}: {e}", record.path))?;
    if payload.len() as u64 != record.size || digest(&payload) != record.sha256 {
        return Err(format!("{}: art pack checksum mismatch", record.path));
    }
    Ok(payload)
}

/// An open pack with a ZIP directory in memory. Verify payloads on first use.
#[derive(Debug)]
pub struct IndexedPack {
    file: std::sync::Mutex<std::fs::File>,
    entries: BTreeMap<String, (u64, PackFile)>,
}

impl IndexedPack {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let (mut archive, manifest) = read_index(file, size)?;
        let mut entries = BTreeMap::new();
        for (index, record) in manifest.files.into_iter().enumerate() {
            let entry = archive.by_index(index + 1).map_err(|e| e.to_string())?;
            entries.insert(
                record.path.to_ascii_lowercase(),
                (entry.data_start(), record),
            );
        }
        Ok(Self {
            file: std::sync::Mutex::new(archive.into_inner()),
            entries,
        })
    }

    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.entries.keys()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(path)
    }

    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let Some((offset, record)) = self.entries.get(path) else {
            return Ok(None);
        };
        let mut file = self.file.lock().map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(*offset))
            .map_err(|e| e.to_string())?;
        read_payload((&mut *file).take(record.size), record).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG header of `width` x `height` (enough for `png_size`).
    fn png(width: u32, height: u32, fill: u8) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 2, 0, 0, 0, fill]);
        bytes
    }

    #[test]
    fn every_file_is_packed_under_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Textures")).unwrap();
        std::fs::create_dir_all(root.join("MODELS/30")).unwrap();
        std::fs::write(root.join("Textures/CABIN0.png"), png(1280, 632, 1)).unwrap();
        std::fs::write(root.join("Textures/desktop.ini"), b"x").unwrap();
        std::fs::write(root.join("MODELS/30/skins.ini"), b"[SKINS]").unwrap();
        let (bytes, manifest) = build_pack(root).unwrap();
        let paths: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["MODELS/30/skins.ini", "Textures/CABIN0.png"]);
        assert_eq!(manifest.files[1].image, Some([1280, 632]));
        assert_eq!(manifest.files[0].image, None);
        let pack = read_pack(&bytes).unwrap();
        assert_eq!(pack.files["MODELS/30/skins.ini"], b"[SKINS]");
        // Deterministic: the same folder packs to the same bytes.
        assert_eq!(build_pack(root).unwrap().0, bytes);
        // A changed payload fails its checksum.
        let mut bad = bytes.clone();
        let at = bad.windows(7).rposition(|w| w == b"[SKINS]").unwrap();
        bad[at] ^= 1;
        assert!(read_pack(&bad).is_err());
    }

    #[test]
    fn unsafe_paths_are_refused() {
        assert!(!safe("../x.png"));
        assert!(!safe("/x.png"));
        assert!(!safe("images\\x.png"));
        assert!(safe("Textures/CABIN0.png"));
    }
}
