//! The real screenshots on the Play page's two tiles. The game makes them from
//! the player's own files (`ffe-rs --launcher-pictures`), without a window;
//! they are kept in `saves/launcher-art`, made again by each new build of the
//! game, and never shipped. Until they exist the drawn pictures of
//! [`super::tiles`] stand in.

use super::*;
use std::process::Stdio;

const FOLDER: &str = "launcher-art";
const CLASSIC: &str = "classic.png";
const MODERN: &str = "modern.png";
/// Modern before the art pack is there: its planet, the original's ship.
const PREVIEW: &str = "modern-preview.png";
/// Which build of the game made them.
const STAMP: &str = "made-by.txt";

#[derive(Default)]
pub struct Pictures {
    pub classic: Option<TextureHandle>,
    pub modern: Option<TextureHandle>,
    job: Option<Child>,
    /// What was last looked into (with the art pack or not), so the files are
    /// not examined, or a failure repeated, every frame.
    tried: Option<bool>,
    /// The files have been read since they last changed.
    loaded: Option<bool>,
}

fn folder(saves: &Path) -> PathBuf {
    saves.join(FOLDER)
}

/// A build of the game, told apart by its executable's size and time.
fn build_of(game: &Path) -> String {
    let Ok(about) = std::fs::metadata(game) else {
        return String::new();
    };
    let written = about
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    format!("{} {written}", about.len())
}

/// Throw away pictures another build made: the scene may have changed.
fn drop_stale(folder: &Path, build: &str) {
    if std::fs::read_to_string(folder.join(STAMP)).is_ok_and(|made| made == build) {
        return;
    }
    for name in [CLASSIC, MODERN, PREVIEW] {
        let _ = std::fs::remove_file(folder.join(name));
    }
    let _ = std::fs::create_dir_all(folder);
    let _ = std::fs::write(folder.join(STAMP), build);
}

/// Whether the pictures for this state still have to be made.
fn wanted(folder: &Path, art: bool) -> bool {
    !folder.join(CLASSIC).is_file() || !folder.join(if art { MODERN } else { PREVIEW }).is_file()
}

fn load(ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
    let bytes = std::fs::read(path).ok()?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    // The original's pixels stay square-edged; Modern's are smoothed.
    let options = if path.ends_with(CLASSIC) {
        egui::TextureOptions::NEAREST
    } else {
        egui::TextureOptions::LINEAR
    };
    Some(ctx.load_texture(path.display().to_string(), pixels, options))
}

impl App {
    /// Forget the pictures: they belong to the game folder they were made from.
    pub(super) fn drop_pictures(&mut self) {
        if let Some(mut job) = self.pictures.job.take() {
            let _ = job.kill();
            let _ = job.wait();
        }
        let _ = std::fs::remove_dir_all(folder(&self.saves));
        self.pictures = Pictures::default();
    }

    /// Read what is there, and have the game make what is missing.
    pub(super) fn poll_pictures(&mut self, ctx: &egui::Context) {
        let folder = folder(&self.saves);
        let art = self.art.installed;
        if let Some(job) = &mut self.pictures.job {
            if matches!(job.try_wait(), Ok(None)) {
                ctx.request_repaint_after(Duration::from_millis(300));
                return;
            }
            self.pictures.job = None;
            self.pictures.loaded = None;
        }
        if self.pictures.loaded != Some(art) {
            self.pictures.loaded = Some(art);
            self.pictures.classic = load(ctx, &folder.join(CLASSIC));
            self.pictures.modern = art
                .then(|| load(ctx, &folder.join(MODERN)))
                .flatten()
                .or_else(|| load(ctx, &folder.join(PREVIEW)));
        }
        let ready =
            self.game_ok() && !self.busy_checking() && self.child.is_none() && !self.art.busy();
        if !ready || self.pictures.tried == Some(art) {
            return;
        }
        self.pictures.tried = Some(art);
        let Some(game) = config::game_executable() else {
            return;
        };
        drop_stale(&folder, &build_of(&game));
        if !wanted(&folder, art) {
            return;
        }
        let mut command = Command::new(game);
        command.arg("--launcher-pictures").arg(&folder);
        command.arg("--game").arg(&self.launcher.game);
        if art {
            command
                .arg("--ffed3d")
                .arg(ffed3d_assets::folder(&self.root));
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        self.pictures.job = command.spawn().ok();
        ctx.request_repaint_after(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_made_again_when_the_art_pack_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        assert!(wanted(folder, false));
        std::fs::write(folder.join(CLASSIC), b"x").unwrap();
        std::fs::write(folder.join(PREVIEW), b"x").unwrap();
        assert!(!wanted(folder, false));
        assert!(wanted(folder, true));
        std::fs::write(folder.join(MODERN), b"x").unwrap();
        assert!(!wanted(folder, true));
    }

    #[test]
    fn a_new_build_of_the_game_makes_them_again() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        std::fs::write(folder.join(CLASSIC), b"x").unwrap();
        std::fs::write(folder.join(PREVIEW), b"x").unwrap();
        // Made before builds were noted.
        drop_stale(folder, "1 1");
        assert!(wanted(folder, false));
        std::fs::write(folder.join(CLASSIC), b"x").unwrap();
        std::fs::write(folder.join(PREVIEW), b"x").unwrap();
        drop_stale(folder, "1 1");
        assert!(!wanted(folder, false));
        drop_stale(folder, "1 2");
        assert!(wanted(folder, false));
    }
}
