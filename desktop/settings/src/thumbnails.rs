//! Wallpaper discovery and downscaled thumbnails, cached under
//! `~/.cache/hyprland-settings/thumbnails`. Blocking: run inside `gio::spawn_blocking`.

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf};

use crate::system;

/// Formats hyprpaper 0.8 can load.
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "jxl", "avif", "bmp"];

const WIDTH: i32 = 320;
const HEIGHT: i32 = 200;

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
}

/// Images directly inside each folder (not recursive: `~/Pictures` holds
/// screenshot folders too), sorted by name, without duplicates.
pub fn scan(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut images = Vec::new();
    for folder in folders {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                let hidden = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'));
                !hidden && path.is_file() && is_image(path)
            })
            .collect();
        found.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        for path in found {
            let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if seen.insert(key) {
                images.push(path);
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

/// A small texture for `path`, from the cache or freshly decoded.
pub fn load(path: &Path) -> Result<gdk::Texture, String> {
    let cached = cache_file(path)?;
    if cached.is_file()
        && let Ok(texture) = gdk::Texture::from_filename(&cached)
    {
        return Ok(texture);
    }
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(path, WIDTH, HEIGHT, true)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(dir) = cached.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Save next to the target and rename, so a crash never leaves a
    // truncated thumbnail behind.
    let tmp = cached.with_extension(format!("tmp-{}", std::process::id()));
    if pixbuf.savev(&tmp, "png", &[]).is_ok() && std::fs::rename(&tmp, &cached).is_err() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_image_extensions() {
        assert!(is_image(Path::new("/a/b.PNG")));
        assert!(is_image(Path::new("/a/b.jpeg")));
        assert!(!is_image(Path::new("/a/b.txt")));
        assert!(!is_image(Path::new("/a/png")));
    }

    #[test]
    fn scan_lists_images_sorted_and_deduplicated() {
        let dir =
            std::env::temp_dir().join(format!("hyprland-settings-scan-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for name in ["b.png", "A.jpg", "notes.txt", ".hidden.png", "sub/c.png"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let found = scan(&[dir.clone(), dir.clone()]);
        let names: Vec<_> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["A.jpg", "b.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
