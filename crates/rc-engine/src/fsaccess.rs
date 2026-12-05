//! What a viewer with the files permission may read and write on the host: only the user's home folder (and the
//! configured downloads folder), never hidden entries or folders where secrets or autostart entries live.
//! Paths are resolved (symlinks included) before they are checked.

use std::path::{Component, Path, PathBuf};

/// Top-level folders of the home folder that are never shared (compared case-insensitively). Hidden entries
/// (`.ssh`, `.config/autostart`, ...) are refused anyway.
#[cfg(target_os = "macos")]
const BLOCKED_IN_HOME: &[&str] = &["library"];
#[cfg(windows)]
const BLOCKED_IN_HOME: &[&str] = &["appdata", "ntuser.dat", "ntuser.ini"];
#[cfg(not(any(target_os = "macos", windows)))]
const BLOCKED_IN_HOME: &[&str] = &["snap"];

#[derive(Clone, Debug)]
pub(crate) struct FileAccess {
    home: Option<PathBuf>,
    /// Canonical allowed roots: home, and the configured downloads folder (shared as a whole even when it lies in a
    /// folder of home that is not).
    roots: Vec<PathBuf>,
}

fn canonical(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}

fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

impl FileAccess {
    pub fn new(downloads: Option<&Path>) -> Self {
        let home = dirs::home_dir().and_then(|h| canonical(&h));
        let mut roots: Vec<PathBuf> = home.iter().cloned().collect();
        if let Some(d) = downloads.and_then(canonical)
            && !roots.contains(&d)
        {
            roots.push(d);
        }
        Self { home, roots }
    }

    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// Whether an entry called `name` directly inside `dir` (canonical) may be shown and used.
    pub fn visible(&self, dir: &Path, name: &str) -> bool {
        if hidden(name) {
            return false;
        }
        let blocked_here = self.home.as_deref() == Some(dir)
            && BLOCKED_IN_HOME.iter().any(|b| b.eq_ignore_ascii_case(name));
        !blocked_here
    }

    /// The resolved path when `p` (which must exist) lies inside an allowed root and passes no hidden or
    /// blocked folder on the way; otherwise why not.
    pub fn check(&self, p: &Path) -> Result<PathBuf, String> {
        let denied = || "this location is not shared".to_string();
        let resolved = canonical(p).ok_or_else(|| "not found".to_string())?;
        let root = self
            .roots
            .iter()
            .filter(|r| resolved.starts_with(r))
            .max_by_key(|r| r.components().count())
            .ok_or_else(denied)?;
        let mut dir = root.clone();
        for c in resolved
            .strip_prefix(root)
            .map_err(|_| denied())?
            .components()
        {
            let Component::Normal(name) = c else {
                return Err(denied());
            };
            let name = name.to_string_lossy();
            if !self.visible(&dir, &name) {
                return Err(denied());
            }
            dir.push(name.as_ref());
        }
        Ok(resolved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_visible_paths_inside_the_roots() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("share");
        std::fs::create_dir_all(root.join("docs/sub")).unwrap();
        std::fs::create_dir_all(root.join(".secret")).unwrap();
        std::fs::write(root.join("docs/a.txt"), b"x").unwrap();
        std::fs::write(root.join(".secret/key"), b"x").unwrap();
        std::fs::write(base.path().join("outside.txt"), b"x").unwrap();
        let fa = FileAccess::new(Some(&root));
        assert!(fa.check(&root.join("docs/a.txt")).is_ok());
        assert!(fa.check(&root.join("docs/sub")).is_ok());
        assert!(
            fa.check(&root.join(".secret/key")).is_err(),
            "hidden folder"
        );
        assert!(fa.check(&root.join("docs/../.secret")).is_err());
        assert!(
            fa.check(&base.path().join("outside.txt")).is_err(),
            "outside the roots"
        );
        assert!(fa.check(&root.join("docs/missing")).is_err());
        assert!(!fa.visible(&root, ".bashrc"));
        #[cfg(unix)]
        {
            // a link inside the root pointing outside is resolved first
            std::os::unix::fs::symlink(base.path().join("outside.txt"), root.join("docs/link"))
                .unwrap();
            assert!(fa.check(&root.join("docs/link")).is_err());
            std::os::unix::fs::symlink(root.join(".secret"), root.join("docs/to-secret")).unwrap();
            assert!(fa.check(&root.join("docs/to-secret/key")).is_err());
        }
        if let Some(home) = fa.home() {
            for blocked in BLOCKED_IN_HOME {
                assert!(!fa.visible(home, blocked));
            }
            assert!(fa.check(home).is_ok());
            assert!(fa.check(&home.join(".ssh")).is_err());
        }
    }
}
