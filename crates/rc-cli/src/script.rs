//! What `connect` does after the picture arrives: clicks, typing, file paths, checksums and the screenshot.

use std::io::Read;
use std::path::Path;

use rc_engine::{InputEvent, MouseButton, Os};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub x: f32,
    pub y: f32,
    pub button: MouseButton,
}

/// `x,y[,left|right|middle]`, x and y as fractions of the screen.
pub fn parse_click(s: &str) -> Result<Click, String> {
    let parts: Vec<&str> = s.split(',').map(str::trim).collect();
    if !(2..=3).contains(&parts.len()) {
        return Err(format!("expected x,y[,button], got {s:?}"));
    }
    let coord = |p: &str| -> Result<f32, String> {
        match p.parse::<f32>() {
            Ok(v) if (0.0..=1.0).contains(&v) => Ok(v),
            _ => Err(format!("{p:?} is not a number from 0 to 1")),
        }
    };
    let button = match parts.get(2).copied() {
        None | Some("left") => MouseButton::Left,
        Some("right") => MouseButton::Right,
        Some("middle") => MouseButton::Middle,
        Some(b) => return Err(format!("unknown button {b:?}")),
    };
    Ok(Click {
        x: coord(parts[0])?,
        y: coord(parts[1])?,
        button,
    })
}

const PUNCTUATION: &[(char, char, &str)] = &[
    ('1', '!', "Digit1"),
    ('2', '@', "Digit2"),
    ('3', '#', "Digit3"),
    ('4', '$', "Digit4"),
    ('5', '%', "Digit5"),
    ('6', '^', "Digit6"),
    ('7', '&', "Digit7"),
    ('8', '*', "Digit8"),
    ('9', '(', "Digit9"),
    ('0', ')', "Digit0"),
    ('-', '_', "Minus"),
    ('=', '+', "Equal"),
    ('[', '{', "BracketLeft"),
    (']', '}', "BracketRight"),
    ('\\', '|', "Backslash"),
    (';', ':', "Semicolon"),
    ('\'', '"', "Quote"),
    (',', '<', "Comma"),
    ('.', '>', "Period"),
    ('/', '?', "Slash"),
    ('`', '~', "Backquote"),
];

/// The key (DOM `code`) that types `c` on a US keyboard, and whether it needs Shift.
pub fn us_key(c: char) -> Option<(String, bool)> {
    match c {
        'a'..='z' => Some((format!("Key{}", c.to_ascii_uppercase()), false)),
        'A'..='Z' => Some((format!("Key{c}"), true)),
        ' ' => Some(("Space".into(), false)),
        '\n' => Some(("Enter".into(), false)),
        '\t' => Some(("Tab".into(), false)),
        _ => PUNCTUATION.iter().find_map(|&(plain, shifted, code)| {
            (c == plain || c == shifted).then(|| (code.to_string(), c == shifted))
        }),
    }
}

/// Input batches that type `text`, one per character as a user would press keys; characters without a US key
/// (umlauts, symbols, emoji) go as text events.
pub fn typing(text: &str) -> Vec<Vec<InputEvent>> {
    let mut out = Vec::new();
    let mut other = String::new();
    for c in text.chars() {
        let Some((code, shift)) = us_key(c) else {
            other.push(c);
            continue;
        };
        if !other.is_empty() {
            out.push(vec![InputEvent::Text {
                text: std::mem::take(&mut other),
            }]);
        }
        let key = |code: &str, down| InputEvent::Key {
            code: code.into(),
            down,
        };
        let mut batch = Vec::with_capacity(4);
        if shift {
            batch.push(key("ShiftLeft", true));
        }
        batch.push(key(&code, true));
        batch.push(key(&code, false));
        if shift {
            batch.push(key("ShiftLeft", false));
        }
        out.push(batch);
    }
    if !other.is_empty() {
        out.push(vec![InputEvent::Text { text: other }]);
    }
    out
}

/// `rel` inside `home` on a host running `os` (Windows paths use backslashes).
pub fn remote_path(home: &str, rel: &str, os: Os) -> String {
    let sep = if os == Os::Windows { '\\' } else { '/' };
    let rel: String = rel
        .chars()
        .map(|c| if c == '/' || c == '\\' { sep } else { c })
        .collect();
    let home = home.trim_end_matches(['/', '\\']);
    format!("{home}{sep}{}", rel.trim_start_matches(sep))
}

/// Whether `p` names a file on the host by an absolute path (Unix or Windows style).
pub fn is_absolute_remote(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/')
        || p.starts_with("\\\\")
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Writes a native (I420) video buffer as PNG; returns the picture size.
pub fn save_png(buf: &[u8], path: &Path) -> Result<(u32, u32), String> {
    let h = rc_engine::video::parse_header(buf)
        .filter(|h| h.i420)
        .ok_or("not a decoded picture")?;
    let (w, hgt) = h.size.ok_or("no picture size")?;
    let i420 = &buf[h.payload_offset..];
    let mut rgba = vec![0u8; w as usize * hgt as usize * 4];
    rc_media::color::i420_to_rgba(i420, w, hgt, &mut rgba).map_err(|e| e.to_string())?;
    let png = rc_media::clipboard::encode_png(w, hgt, &rgba).map_err(|e| e.to_string())?;
    std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((w, hgt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks() {
        assert_eq!(
            parse_click("0.25, 0.5").unwrap(),
            Click {
                x: 0.25,
                y: 0.5,
                button: MouseButton::Left
            }
        );
        assert_eq!(parse_click("1,0,right").unwrap().button, MouseButton::Right);
        assert!(parse_click("0.5").is_err());
        assert!(parse_click("1.5,0").is_err());
        assert!(parse_click("0,0,side").is_err());
        assert!(parse_click("0,0,left,x").is_err());
        assert!(parse_click("a,0").is_err());
    }

    fn keys(batch: &[InputEvent]) -> Vec<(&str, bool)> {
        batch
            .iter()
            .map(|e| match e {
                InputEvent::Key { code, down } => (code.as_str(), *down),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn typing_uses_us_keys_and_text_for_the_rest() {
        let t = typing("aB 1!ü€x\n");
        assert_eq!(t.len(), 8);
        assert_eq!(keys(&t[0]), [("KeyA", true), ("KeyA", false)]);
        assert_eq!(
            keys(&t[1]),
            [
                ("ShiftLeft", true),
                ("KeyB", true),
                ("KeyB", false),
                ("ShiftLeft", false)
            ]
        );
        assert_eq!(keys(&t[2]), [("Space", true), ("Space", false)]);
        assert_eq!(keys(&t[3]), [("Digit1", true), ("Digit1", false)]);
        assert_eq!(keys(&t[4])[1], ("Digit1", true));
        assert_eq!(
            t[5],
            vec![InputEvent::Text {
                text: "ü€".into()
            }]
        );
        assert_eq!(keys(&t[6]), [("KeyX", true), ("KeyX", false)]);
        assert_eq!(keys(&t[7]), [("Enter", true), ("Enter", false)]);
        assert_eq!(
            typing("é"),
            vec![vec![InputEvent::Text { text: "é".into() }]]
        );
        for c in "`~-_=+[]{}\\|;:'\",<.>/?)".chars() {
            assert!(us_key(c).is_some(), "{c}");
        }
    }

    #[test]
    fn remote_paths() {
        assert_eq!(
            remote_path("/home/runner", "rc-e2e/down.bin", Os::Linux),
            "/home/runner/rc-e2e/down.bin"
        );
        assert_eq!(
            remote_path("C:\\Users\\runneradmin\\", "rc-e2e/down.bin", Os::Windows),
            "C:\\Users\\runneradmin\\rc-e2e\\down.bin"
        );
        assert_eq!(remote_path("/", "/a", Os::Macos), "/a");
        assert!(is_absolute_remote("/tmp/x"));
        assert!(is_absolute_remote("C:\\x"));
        assert!(is_absolute_remote("d:/x"));
        assert!(is_absolute_remote("\\\\server\\share\\x"));
        assert!(!is_absolute_remote("rc-e2e/down.bin"));
        assert!(!is_absolute_remote("C:"));
    }

    #[test]
    fn checksum_and_png() {
        let dir = std::env::temp_dir().join(format!("rc-cli-script-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("abc.txt");
        std::fs::write(&f, b"abc").unwrap();
        assert_eq!(
            sha256_file(&f).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let (w, h) = (4u32, 2u32);
        let mut i420 = vec![200u8; (w * h) as usize];
        i420.extend(vec![128u8; (w * h / 2) as usize]);
        let buf = rc_engine::video::native_packet(1, true, 0, w, h, &i420);
        let png = dir.join("shot.png");
        assert_eq!(save_png(&buf, &png).unwrap(), (4, 2));
        let (pw, ph, rgba) =
            rc_media::clipboard::decode_png(&std::fs::read(&png).unwrap()).unwrap();
        assert_eq!((pw, ph), (4, 2));
        assert!(rgba[0] > 180 && rgba[0] == rgba[1] && rgba[1] == rgba[2]);
        assert!(
            save_png(
                &rc_engine::video::webcodecs_packet(1, true, 0, &[0, 0, 0, 1]),
                &png
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
