//! A believable, read-only home folder of the simulated host.

use crate::types::{DirEntry, Os, now_ms};

struct Node {
    name: &'static str,
    size: u64,
    age_h: u64,
    children: Option<Vec<Node>>,
}

fn file(name: &'static str, size: u64, age_h: u64) -> Node {
    Node {
        name,
        size,
        age_h,
        children: None,
    }
}

fn dir(name: &'static str, age_h: u64, children: Vec<Node>) -> Node {
    Node {
        name,
        size: 0,
        age_h,
        children: Some(children),
    }
}

const KB: u64 = 1024;
const MB: u64 = 1024 * 1024;

fn home() -> Vec<Node> {
    vec![
        dir(
            "Desktop",
            3,
            vec![
                file("Screenshot 2026-11-28 at 14.02.11.png", 1_284 * KB, 170),
                file("Notes.txt", 3 * KB, 5),
                file("Invoice-2026-11.pdf", 212 * KB, 96),
                dir("Old stuff", 900, vec![file("todo-2025.txt", 2 * KB, 8_000)]),
            ],
        ),
        dir(
            "Documents",
            20,
            vec![
                dir(
                    "Contracts",
                    400,
                    vec![
                        file("NDA Codext.pdf", 188 * KB, 410),
                        file("Service Agreement 2026.pdf", 342 * KB, 400),
                    ],
                ),
                dir(
                    "Taxes 2025",
                    1_200,
                    vec![
                        file("Receipts.zip", 48 * MB, 1_210),
                        file("Summary.xlsx", 96 * KB, 1_200),
                    ],
                ),
                file("Budget 2026.xlsx", 74 * KB, 30),
                file("Meeting notes.docx", 41 * KB, 20),
                file("Resume.pdf", 156 * KB, 2_000),
            ],
        ),
        dir(
            "Downloads",
            1,
            vec![
                file("RemoteControl-2.0.0.dmg", 14 * MB + 512 * KB, 1),
                file("photos-export.zip", 312 * MB, 50),
                file("report-q3.pdf", 2 * MB + 300 * KB, 300),
                file("font-pack.zip", 8 * MB, 700),
            ],
        ),
        dir(
            "Pictures",
            50,
            vec![
                dir(
                    "Holiday 2026",
                    2_100,
                    (0..6)
                        .map(|i| file(IMAGES[i], (3 + i as u64) * MB + 220 * KB, 2_100 + i as u64))
                        .collect(),
                ),
                dir(
                    "Wallpapers",
                    4_000,
                    vec![
                        file("mountains.jpg", 6 * MB, 4_000),
                        file("ocean.jpg", 5 * MB + 100 * KB, 4_010),
                    ],
                ),
                file("profile.jpg", 820 * KB, 3_000),
            ],
        ),
        dir(
            "Projects",
            2,
            vec![
                dir(
                    "remotecontrol",
                    2,
                    vec![
                        file("Cargo.toml", 2 * KB, 2),
                        file("README.md", 6 * KB, 30),
                        dir(
                            "src",
                            2,
                            vec![file("main.rs", 12 * KB, 2), file("lib.rs", 31 * KB, 4)],
                        ),
                    ],
                ),
                dir(
                    "website",
                    160,
                    vec![
                        file("index.html", 18 * KB, 160),
                        file("styles.css", 9 * KB, 170),
                        dir(
                            "assets",
                            300,
                            vec![
                                file("logo.svg", 4 * KB, 300),
                                file("hero.webp", 640 * KB, 310),
                            ],
                        ),
                    ],
                ),
            ],
        ),
        file("todo.md", KB + 200, 6),
    ]
}

const IMAGES: [&str; 6] = [
    "IMG_0001.jpg",
    "IMG_0002.jpg",
    "IMG_0003.jpg",
    "IMG_0004.jpg",
    "IMG_0005.jpg",
    "IMG_0006.jpg",
];

pub fn home_dir(os: Os) -> String {
    match os {
        Os::Windows => "C:\\Users\\alex".into(),
        Os::Linux => "/home/alex".into(),
        _ => "/Users/alex".into(),
    }
}

pub fn separator(os: Os) -> char {
    if os == Os::Windows { '\\' } else { '/' }
}

pub fn join(os: Os, dir: &str, name: &str) -> String {
    let sep = separator(os);
    let dir = dir.trim_end_matches(['/', '\\']);
    format!("{dir}{sep}{name}")
}

/// Path components below the home folder, or None when the path is outside of it.
fn components(os: Os, path: &str) -> Option<Vec<String>> {
    let path = path.trim();
    if path.is_empty() || path == "~" {
        return Some(Vec::new());
    }
    let normalized = if os == Os::Windows {
        path.replace('/', "\\")
    } else {
        path.to_string()
    };
    let sep = separator(os);
    let home = home_dir(os);
    let rest = if let Some(rest) = normalized.strip_prefix("~") {
        rest.to_string()
    } else {
        let lower = |s: &str| {
            if os == Os::Windows {
                s.to_lowercase()
            } else {
                s.to_string()
            }
        };
        if !lower(&normalized).starts_with(&lower(&home)) {
            return None;
        }
        normalized[home.len()..].to_string()
    };
    if !rest.is_empty() && !rest.starts_with(sep) {
        return None;
    }
    Some(
        rest.split(sep)
            .filter(|c| !c.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

fn find<'a>(nodes: &'a [Node], parts: &[String]) -> Option<&'a Node> {
    let (first, rest) = parts.split_first()?;
    let node = nodes.iter().find(|n| n.name == first)?;
    if rest.is_empty() {
        Some(node)
    } else {
        find(node.children.as_deref()?, rest)
    }
}

fn display_path(os: Os, parts: &[String]) -> String {
    parts.iter().fold(home_dir(os), |acc, p| join(os, &acc, p))
}

/// Lists a folder: returns the absolute path and its entries (folders first).
pub fn list(os: Os, path: &str) -> Result<(String, Vec<DirEntry>), String> {
    let parts = components(os, path).ok_or_else(|| "No such file or directory".to_string())?;
    let tree = home();
    let children = if parts.is_empty() {
        &tree
    } else {
        let node = find(&tree, &parts).ok_or_else(|| "No such file or directory".to_string())?;
        node.children
            .as_ref()
            .ok_or_else(|| "Not a directory".to_string())?
    };
    let now = now_ms();
    let mut entries: Vec<DirEntry> = children
        .iter()
        .map(|n| DirEntry {
            name: n.name.to_string(),
            is_dir: n.children.is_some(),
            size: if n.children.is_some() { 0 } else { n.size },
            modified: now.saturating_sub(n.age_h * 3_600_000),
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok((display_path(os, &parts), entries))
}

/// Looks up a file: returns its name and size.
pub fn file_info(os: Os, path: &str) -> Result<(String, u64), String> {
    let parts = components(os, path).ok_or_else(|| "No such file or directory".to_string())?;
    let tree = home();
    let node = find(&tree, &parts).ok_or_else(|| "No such file or directory".to_string())?;
    if node.children.is_some() {
        return Err("Folders can't be downloaded yet".into());
    }
    Ok((node.name.to_string(), node.size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing() {
        let (path, entries) = list(Os::Macos, "").unwrap();
        assert_eq!(path, "/Users/alex");
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Desktop",
                "Documents",
                "Downloads",
                "Pictures",
                "Projects",
                "todo.md"
            ]
        );
        let (path, entries) = list(Os::Macos, "/Users/alex/Projects/remotecontrol/").unwrap();
        assert_eq!(path, "/Users/alex/Projects/remotecontrol");
        assert_eq!(entries[0].name, "src");
        assert!(list(Os::Macos, "/Users/alex/Nope").is_err());
        assert!(list(Os::Macos, "/etc").is_err());
        assert_eq!(
            list(Os::Macos, "/Users/alex/todo.md").unwrap_err(),
            "Not a directory"
        );
        let (path, _) = list(Os::Windows, "C:/Users/alex/Documents").unwrap();
        assert_eq!(path, "C:\\Users\\alex\\Documents");
        assert!(list(Os::Linux, "~/Pictures/Holiday 2026").unwrap().1.len() == 6);
        assert_eq!(
            file_info(Os::Linux, "/home/alex/Downloads/report-q3.pdf")
                .unwrap()
                .0,
            "report-q3.pdf"
        );
        assert!(file_info(Os::Linux, "/home/alex/Downloads").is_err());
        assert!(list(Os::Macos, "/Users/alexander").is_err());
    }
}
