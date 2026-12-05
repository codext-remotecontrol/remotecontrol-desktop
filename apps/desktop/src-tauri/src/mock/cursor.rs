//! A classic arrow cursor rendered at 2x into a PNG data URL.

use base64::Engine;

pub struct CursorImage {
    /// Logical size and hot spot (CSS pixels); the PNG has twice the resolution.
    pub width: u32,
    pub height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub png_data_url: String,
}

const ARROW: [(f64, f64); 7] = [
    (0.0, 0.0),
    (0.0, 16.0),
    (4.0, 12.5),
    (7.0, 19.0),
    (9.6, 18.0),
    (6.6, 11.6),
    (11.6, 11.6),
];
const MARGIN: f64 = 1.5;
const SCALE: u32 = 2;

pub fn arrow() -> CursorImage {
    let (w, h) = (14u32, 22u32);
    let (pw, ph) = (w * SCALE, h * SCALE);
    let mut rgba = vec![0u8; (pw * ph * 4) as usize];
    let ss = 4;
    for py in 0..ph {
        for px in 0..pw {
            let (mut black, mut white) = (0u32, 0u32);
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f64 + (sx as f64 + 0.5) / ss as f64) / SCALE as f64 - MARGIN;
                    let y = (py as f64 + (sy as f64 + 0.5) / ss as f64) / SCALE as f64 - MARGIN;
                    let d = edge_distance(x, y);
                    if inside(x, y) {
                        if d > 1.1 { black += 1 } else { white += 1 }
                    } else if d < 0.25 {
                        white += 1;
                    }
                }
            }
            let total = (ss * ss) as f64;
            let a = (black + white) as f64 / total;
            if a > 0.0 {
                let v = (255.0 * white as f64 / (black + white) as f64).round() as u8;
                let i = ((py * pw + px) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[v, v, v, (a * 255.0).round() as u8]);
            }
        }
    }
    let png = encode_png(pw, ph, &rgba).unwrap_or_default();
    CursorImage {
        width: w,
        height: h,
        hot_x: MARGIN.round() as u32,
        hot_y: MARGIN.round() as u32,
        png_data_url: format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        ),
    }
}

fn inside(x: f64, y: f64) -> bool {
    let mut c = false;
    let n = ARROW.len();
    for i in 0..n {
        let (xi, yi) = ARROW[i];
        let (xj, yj) = ARROW[(i + n - 1) % n];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            c = !c;
        }
    }
    c
}

fn edge_distance(x: f64, y: f64) -> f64 {
    let n = ARROW.len();
    (0..n)
        .map(|i| {
            let (ax, ay) = ARROW[i];
            let (bx, by) = ARROW[(i + 1) % n];
            let (dx, dy) = (bx - ax, by - ay);
            let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            ((x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2)).sqrt()
        })
        .fold(f64::MAX, f64::min)
}

pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgba)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_png() {
        let c = arrow();
        assert!(
            c.png_data_url
                .starts_with("data:image/png;base64,iVBORw0KGgo")
        );
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&c.png_data_url[22..])
            .unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let reader = decoder.read_info().unwrap();
        assert_eq!(
            (reader.info().width, reader.info().height),
            (c.width * 2, c.height * 2)
        );
    }
}
