//! Wallpaper discovery and downscaled thumbnails, cached under
//! `~/.cache/hyprland-settings/thumbnails`. Blocking: run inside `gio::spawn_blocking`.
//!
//! Cache names are hashes, so a thumbnail cannot name its image. Using one
//! refreshes its modification time instead, and `prune` deletes the ones
//! unused for `MAX_AGE`: those of deleted or edited images age out.

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fs::Metadata;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf};

use crate::system;

/// Formats hyprpaper 0.8 can load.
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "jxl", "avif", "bmp"];

const WIDTH: i32 = 320;
const HEIGHT: i32 = 200;

/// Thumbnails unused this long are deleted by `prune`.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// A used thumbnail's time is refreshed at most this often.
const TOUCH_AFTER: Duration = Duration::from_secs(24 * 3600);
/// Temporary files of an interrupted save are deleted after this long.
const TEMP_AGE: Duration = Duration::from_secs(24 * 3600);

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// In the folder it was found in.
    pub path: PathBuf,
    /// Without symlinks; no two found images have the same.
    pub real: PathBuf,
    /// Both change when the image does, or while it is still being copied.
    size: u64,
    modified: Option<SystemTime>,
}

/// Images directly inside each folder (not recursive: `~/Pictures` holds
/// screenshot folders too), sorted by name, without duplicates.
pub fn scan(folders: &[PathBuf]) -> Vec<Image> {
    let mut seen = HashSet::new();
    let mut images = Vec::new();
    for folder in folders {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        let mut found: Vec<(PathBuf, Metadata)> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                let hidden = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'));
                !hidden && is_image(path)
            })
            .filter_map(|path| path.metadata().ok().map(|meta| (path, meta)))
            .filter(|(_, meta)| meta.is_file())
            .collect();
        found.sort_by_key(|(p, _)| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        for (path, meta) in found {
            let real = system::real_path(&path);
            if seen.insert(real.clone()) {
                images.push(Image {
                    path,
                    real,
                    size: meta.len(),
                    modified: meta.modified().ok(),
                });
            }
        }
    }
    images
}

/// Cache file name from the path, size and modification time, so an
/// edited image gets a fresh thumbnail.
fn cache_file(path: &Path) -> Result<PathBuf, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    meta.len().hash(&mut hasher);
    mtime.as_nanos().hash(&mut hasher);
    (WIDTH, HEIGHT).hash(&mut hasher);
    Ok(system::thumbnail_dir().join(format!("{:016x}.png", hasher.finish())))
}

/// Last modified more than `age` before `now`.
fn older_than(meta: std::io::Result<std::fs::Metadata>, now: SystemTime, age: Duration) -> bool {
    meta.and_then(|m| m.modified())
        .is_ok_and(|modified| now.duration_since(modified).is_ok_and(|d| d > age))
}

/// Marks a cached thumbnail as used (see `prune`), at most once a day.
fn touch(cached: &Path, now: SystemTime) {
    if let Ok(file) = std::fs::File::open(cached)
        && older_than(file.metadata(), now, TOUCH_AFTER)
    {
        let _ = file.set_modified(now);
    }
}

/// A small texture for `path`, from the cache or freshly decoded.
pub fn load(path: &Path) -> Result<gdk::Texture, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let cached = cache_file(path)?;
    if cached.is_file()
        && let Ok(texture) = gdk::Texture::from_filename(&cached)
    {
        touch(&cached, SystemTime::now());
        return Ok(texture);
    }
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(path, WIDTH, HEIGHT, true)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(dir) = cached.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Save next to the target and rename, so a crash never leaves a
    // truncated thumbnail behind. One name per call: a rescan may load
    // the same image while an earlier load still saves it.
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = cached.with_extension(format!("tmp-{}-{unique}", std::process::id()));
    if pixbuf.savev(&tmp, "png", &[]).is_err() || std::fs::rename(&tmp, &cached).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    let format = if pixbuf.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    let texture = gdk::MemoryTexture::new(
        pixbuf.width(),
        pixbuf.height(),
        format,
        &pixbuf.read_pixel_bytes(),
        pixbuf.rowstride() as usize,
    );
    Ok(texture.upcast())
}

/// Deletes thumbnails unused for `MAX_AGE` and temporary files older than
/// `TEMP_AGE` from the cache folder; returns how many. Blocking.
pub fn prune() -> usize {
    prune_dir(&system::thumbnail_dir(), SystemTime::now())
}

fn prune_dir(dir: &Path, now: SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // Only the app's own names: `<16 hex>.png` and `<16 hex>.tmp-…`.
        let max_age = match name.split_once('.') {
            Some((hash, ext))
                if hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit()) =>
            {
                if ext == "png" {
                    MAX_AGE
                } else if ext.starts_with("tmp-") {
                    TEMP_AGE
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        if older_than(entry.metadata(), now, max_age)
            && entry.file_type().is_ok_and(|t| t.is_file())
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Image extensions in any case, directly in the folder, not hidden,
    /// sorted by name; a folder listed twice counts once.
    #[test]
    fn scan_lists_images_sorted_and_deduplicated() {
        let dir = system::scratch_dir("scan");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for name in [
            "b.png",
            "A.jpg",
            "C.PNG",
            "notes.txt",
            "png",
            ".hidden.png",
            "sub/d.png",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let found = scan(&[dir.clone(), dir.clone()]);
        let names: Vec<_> = found
            .iter()
            .map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["A.jpg", "b.png", "C.PNG"]);

        // Through a link to the folder: the same images.
        let link = dir.join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let linked = scan(&[link.clone(), dir.clone()]);
        assert_eq!(linked[0].path, link.join("A.jpg"));
        let real = |images: &[Image]| images.iter().map(|i| i.real.clone()).collect::<Vec<_>>();
        assert_eq!(real(&linked), real(&found));

        // One that was still being copied is another image once it is whole.
        assert_eq!(scan(std::slice::from_ref(&dir)), found);
        std::fs::write(dir.join("b.png"), b"xx").unwrap();
        assert_ne!(scan(std::slice::from_ref(&dir)), found);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prune_drops_unused_thumbnails_and_old_temp_files_only() {
        let dir = system::scratch_dir("prune");
        let names = [
            "0123456789abcdef.png",      // old thumbnail: removed
            "fedcba9876543210.png",      // used recently: kept
            "0123456789abcdef.tmp-12-3", // old temporary file: removed
            "notes.png",                 // not ours: kept
            "0123456789abcdef.png.bak",  // not ours: kept
        ];
        for name in names {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let now = SystemTime::now();
        let set_age = |name: &str, age: Duration| {
            let file = std::fs::File::options()
                .write(true)
                .open(dir.join(name))
                .unwrap();
            file.set_modified(now - age).unwrap();
        };
        for name in names {
            set_age(name, MAX_AGE + Duration::from_secs(60));
        }
        set_age("fedcba9876543210.png", Duration::from_secs(60));
        // Using an old thumbnail renews it; a fresh one is left alone.
        touch(&dir.join("fedcba9876543210.png"), now);
        assert_eq!(prune_dir(&dir, now), 2);
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "0123456789abcdef.png.bak",
                "fedcba9876543210.png",
                "notes.png"
            ]
        );

        set_age("fedcba9876543210.png", MAX_AGE + Duration::from_secs(60));
        touch(&dir.join("fedcba9876543210.png"), now);
        assert_eq!(prune_dir(&dir, now), 0, "a used thumbnail is kept");
        assert_eq!(prune_dir(&dir.join("missing"), now), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
