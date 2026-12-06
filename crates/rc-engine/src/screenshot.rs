//! Screenshots of a session's screen, saved next to the user's pictures.

use std::path::{Path, PathBuf};

use crate::{files, recorder};

/// Larger than any PNG of an 8K screen.
pub const MAX_BYTES: usize = 256 << 20;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// `Pictures/RemoteControl`, or `Downloads/RemoteControl` without a pictures folder.
pub fn default_dir() -> PathBuf {
    dirs::picture_dir()
        .unwrap_or_else(files::downloads_dir)
        .join("RemoteControl")
}

/// Writes `png` to `dir` as "RemoteControl - <host> - 2026-12-06 14.03.png" (" (1)" and so on when taken) and
/// returns the path.
pub fn save(dir: &Path, host: &str, png: &[u8]) -> std::io::Result<PathBuf> {
    save_at(dir, host, png, chrono::Local::now())
}

fn save_at(
    dir: &Path,
    host: &str,
    png: &[u8],
    at: chrono::DateTime<chrono::Local>,
) -> std::io::Result<PathBuf> {
    if !png.starts_with(PNG_SIGNATURE) || png.len() > MAX_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not a PNG image",
        ));
    }
    std::fs::create_dir_all(dir)?;
    let name = format!("{}.png", recorder::file_stem(host, at));
    let path = files::reserve_unique(dir, &name)?;
    if let Err(e) = std::fs::write(&path, png) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn saves_under_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("shots");
        let png = [PNG_SIGNATURE, b"rest"].concat();
        let at = chrono::Local
            .with_ymd_and_hms(2026, 12, 6, 14, 3, 9)
            .unwrap();
        let a = save_at(&target, "Studio: iMac", &png, at).unwrap();
        let b = save_at(&target, "Studio: iMac", &png, at).unwrap();
        let name = |p: &Path| p.file_name().unwrap().to_str().unwrap().to_string();
        assert_eq!(
            name(&a),
            "RemoteControl - Studio_ iMac - 2026-12-06 14.03.png"
        );
        assert_eq!(
            name(&b),
            "RemoteControl - Studio_ iMac - 2026-12-06 14.03 (1).png"
        );
        assert_eq!(std::fs::read(&a).unwrap(), png);
        assert_eq!(std::fs::read(&b).unwrap(), png);
    }

    #[test]
    fn refuses_anything_but_png() {
        let dir = tempfile::tempdir().unwrap();
        let err = save(dir.path(), "Host", b"GIF89a").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
