//! System clipboard (text and images) via arboard. Images travel as PNG.
//!
//! Change detection for a ~500 ms poll: `NSPasteboard.changeCount` on macOS (a counter read, no data copied), a hash
//! of the content elsewhere. Our own writes don't count as changes, so a value received from the peer is not echoed
//! back.

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::borrow::Cow;

pub use rc_proto::msg::ClipboardData;

use crate::{MediaError, Result};

#[cfg(any(target_os = "ios", target_os = "android"))]
pub use crate::mobile::Clipboard;

fn err(e: impl Into<anyhow::Error>) -> MediaError {
    MediaError::Other(e.into())
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct Clipboard {
    cb: arboard::Clipboard,
    last: Option<u64>,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl Clipboard {
    pub fn new() -> Result<Self> {
        let cb = arboard::Clipboard::new().map_err(err)?;
        Ok(Self { cb, last: None })
    }

    pub fn text(&mut self) -> Option<String> {
        self.cb.get_text().ok()
    }

    pub fn set_text(&mut self, text: &str) -> Result<()> {
        self.cb.set_text(text.to_owned()).map_err(err)?;
        self.last = Some(self.change_token());
        Ok(())
    }

    /// The clipboard image as PNG.
    pub fn image_png(&mut self) -> Option<Vec<u8>> {
        let img = self.cb.get_image().ok()?;
        encode_png(img.width as u32, img.height as u32, &img.bytes).ok()
    }

    pub fn set_image_png(&mut self, png: &[u8]) -> Result<()> {
        let (width, height, rgba) = decode_png(png)?;
        let img = arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: Cow::Owned(rgba),
        };
        self.cb.set_image(img).map_err(err)?;
        self.last = Some(self.change_token());
        Ok(())
    }

    /// The clipboard content: text when there is any, otherwise an image.
    pub fn get(&mut self) -> Option<ClipboardData> {
        match self.text() {
            Some(t) if !t.is_empty() => Some(ClipboardData::Text(t)),
            _ => self.image_png().map(ClipboardData::Image),
        }
    }

    pub fn set(&mut self, data: &ClipboardData) -> Result<()> {
        match data {
            ClipboardData::Text(t) => self.set_text(t),
            ClipboardData::Image(png) => self.set_image_png(png),
        }
    }

    /// A value that changes whenever the clipboard content changes.
    pub fn change_token(&mut self) -> u64 {
        #[cfg(target_os = "macos")]
        {
            objc2::rc::autoreleasepool(|_| {
                objc2_app_kit::NSPasteboard::generalPasteboard().changeCount() as u64
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            self.cb.get_text().ok().hash(&mut h);
            if let Ok(img) = self.cb.get_image() {
                (img.width, img.height).hash(&mut h);
                img.bytes.hash(&mut h);
            }
            h.finish()
        }
    }

    /// True when the clipboard changed since the previous call or since our own last write. The first call only
    /// records the current state.
    pub fn changed(&mut self) -> bool {
        let token = self.change_token();
        let changed = self.last.is_some_and(|last| last != token);
        self.last = Some(token);
        changed
    }
}

/// Encodes 8 bit RGBA as PNG (fast compression: clipboard images are sent right away).
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    if rgba.len() != width as usize * height as usize * 4 {
        return Err(err(anyhow::anyhow!("rgba size mismatch")));
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().map_err(err)?;
    writer.write_image_data(rgba).map_err(err)?;
    writer.finish().map_err(err)?;
    Ok(out)
}

/// Largest clipboard picture accepted (pixels): 8192 x 4320.
pub const MAX_IMAGE_PIXELS: u64 = 8192 * 4320;

/// Decodes any PNG to 8 bit RGBA. Refuses pictures above [`MAX_IMAGE_PIXELS`] and caps the decoder's memory, so a
/// small hostile PNG can't make us allocate gigabytes.
pub fn decode_png(png: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let limits = png::Limits {
        bytes: (MAX_IMAGE_PIXELS * 8) as usize,
    };
    let mut dec = png::Decoder::new_with_limits(std::io::Cursor::new(png), limits);
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(err)?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w as u64 * h as u64 > MAX_IMAGE_PIXELS {
        return Err(err(anyhow::anyhow!("image too large: {w}x{h}")));
    }
    let mut buf = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| err(anyhow::anyhow!("image too large")))?
    ];
    let info = reader.next_frame(&mut buf).map_err(err)?;
    let px = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => px
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err(err(anyhow::anyhow!("indexed png not expanded"))),
    };
    Ok((info.width, info.height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                [
                    (i % w * 7) as u8,
                    (i / w * 5) as u8,
                    128,
                    (255 - i % 200) as u8,
                ]
            })
            .collect()
    }

    #[test]
    fn huge_pictures_are_refused() {
        // 9000 x 4400 one-bit grey: a small file that would decode to 158 MB of RGBA
        let (w, h) = (9000u32, 4400u32);
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::One);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().unwrap();
        writer
            .write_image_data(&vec![0u8; (w as usize).div_ceil(8) * h as usize])
            .unwrap();
        writer.finish().unwrap();
        assert!(out.len() < 1_000_000, "{} bytes", out.len());
        let e = decode_png(&out).unwrap_err().to_string();
        assert!(e.contains("too large"), "{e}");
    }

    #[test]
    fn png_roundtrip() {
        let rgba = picture(37, 21);
        let png = encode_png(37, 21, &rgba).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(decode_png(&png).unwrap(), (37, 21, rgba));
        assert!(encode_png(2, 2, &[0; 15]).is_err());
        assert!(decode_png(b"not a png").is_err());
    }

    #[test]
    fn png_other_color_types() {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, 2, 1);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[1, 2, 3, 4, 5, 6])
            .unwrap();
        assert_eq!(
            decode_png(&out).unwrap(),
            (2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255])
        );
    }

    /// Uses the real clipboard (restores the previous text afterwards): `cargo test -- --ignored clipboard`.
    #[test]
    #[ignore]
    fn system_clipboard_roundtrip() {
        let mut cb = Clipboard::new().unwrap();
        let saved = cb.text();
        assert!(!cb.changed(), "first call only records");
        let text = format!("rc-media clipboard test {}", std::process::id());
        cb.set_text(&text).unwrap();
        assert!(!cb.changed(), "own writes are not changes");
        assert_eq!(cb.get(), Some(ClipboardData::Text(text)));

        let png = encode_png(16, 8, &picture(16, 8)).unwrap();
        cb.set_image_png(&png).unwrap();
        assert!(!cb.changed());
        let back = cb.image_png().expect("image on the clipboard");
        let (w, h, rgba) = decode_png(&back).unwrap();
        assert_eq!((w, h), (16, 8));
        let src = picture(16, 8);
        let max_err = rgba
            .iter()
            .zip(&src)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(
            max_err <= 2,
            "image changed on the clipboard (max error {max_err})"
        );

        let mut other = arboard::Clipboard::new().unwrap();
        other.set_text("changed elsewhere").unwrap();
        assert!(cb.changed(), "foreign write detected");
        assert!(!cb.changed());
        if let Some(t) = saved {
            cb.set_text(&t).unwrap();
        }
    }
}
