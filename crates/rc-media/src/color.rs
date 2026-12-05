//! Pixel format conversion (BGRA <-> I420), BT.601 limited range: what both encoders signal in the H.264 VUI.

use yuv::{YuvConversionMode, YuvPlanarImage, YuvPlanarImageMut, YuvRange, YuvStandardMatrix};

use crate::{MediaError, Result};

const RANGE: YuvRange = YuvRange::Limited;
const MATRIX: YuvStandardMatrix = YuvStandardMatrix::Bt601;

/// A tightly packed I420 picture: Y plane, then U and V planes of `chroma_size`.
#[derive(Clone, Debug, Default)]
pub struct I420 {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Size of the U and V planes for a picture of `width` x `height`.
pub fn chroma_size(width: u32, height: u32) -> (u32, u32) {
    (width.div_ceil(2), height.div_ceil(2))
}

/// Bytes of a tightly packed I420 picture.
pub fn i420_len(width: u32, height: u32) -> usize {
    let (cw, ch) = chroma_size(width, height);
    width as usize * height as usize + 2 * cw as usize * ch as usize
}

impl I420 {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, data: vec![0; i420_len(width, height)] }
    }

    /// Resizes the buffer for a new picture size (keeps the allocation when it fits).
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.data.resize(i420_len(width, height), 0);
    }

    pub fn planes(&self) -> (&[u8], &[u8], &[u8]) {
        split(&self.data, self.width, self.height)
    }

    pub fn planes_mut(&mut self) -> (&mut [u8], &mut [u8], &mut [u8]) {
        let y_len = self.width as usize * self.height as usize;
        let (cw, ch) = chroma_size(self.width, self.height);
        let c_len = cw as usize * ch as usize;
        let (y, uv) = self.data.split_at_mut(y_len);
        let (u, v) = uv.split_at_mut(c_len);
        (y, u, &mut v[..c_len])
    }
}

fn split(data: &[u8], width: u32, height: u32) -> (&[u8], &[u8], &[u8]) {
    let y_len = width as usize * height as usize;
    let (cw, ch) = chroma_size(width, height);
    let c_len = cw as usize * ch as usize;
    (&data[..y_len], &data[y_len..y_len + c_len], &data[y_len + c_len..y_len + 2 * c_len])
}

fn err(e: yuv::YuvError) -> MediaError {
    MediaError::Other(anyhow::anyhow!("color conversion: {e}"))
}

fn check(len: usize, need: usize, what: &str) -> Result<()> {
    if len < need {
        return Err(MediaError::Other(anyhow::anyhow!("{what}: buffer too small ({len} < {need})")));
    }
    Ok(())
}

/// Converts a BGRA picture with `stride` bytes per row into `dst` (resized to `width` x `height`).
pub fn bgra_to_i420(bgra: &[u8], stride: usize, width: u32, height: u32, dst: &mut I420) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(MediaError::Other(anyhow::anyhow!("empty picture")));
    }
    check(stride, width as usize * 4, "bgra stride")?;
    check(bgra.len(), stride * (height as usize - 1) + width as usize * 4, "bgra")?;
    dst.resize(width, height);
    let (cw, _) = chroma_size(width, height);
    let (y, u, v) = dst.planes_mut();
    let mut image = YuvPlanarImageMut {
        y_plane: yuv::BufferStoreMut::Borrowed(y),
        y_stride: width,
        u_plane: yuv::BufferStoreMut::Borrowed(u),
        u_stride: cw,
        v_plane: yuv::BufferStoreMut::Borrowed(v),
        v_stride: cw,
        width,
        height,
    };
    yuv::bgra_to_yuv420(&mut image, bgra, stride as u32, RANGE, MATRIX, YuvConversionMode::Balanced).map_err(err)
}

/// Converts a BGRA picture into NV12 planes (Y, interleaved UV) with their own strides, e.g. a locked CVPixelBuffer.
#[allow(clippy::too_many_arguments)]
pub fn bgra_to_nv12(
    bgra: &[u8],
    stride: usize,
    width: u32,
    height: u32,
    y: &mut [u8],
    y_stride: usize,
    uv: &mut [u8],
    uv_stride: usize,
) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(MediaError::Other(anyhow::anyhow!("empty picture")));
    }
    check(stride, width as usize * 4, "bgra stride")?;
    check(bgra.len(), stride * (height as usize - 1) + width as usize * 4, "bgra")?;
    let (cw, ch) = chroma_size(width, height);
    check(y.len(), y_stride * (height as usize - 1) + width as usize, "y plane")?;
    check(uv.len(), uv_stride * (ch as usize - 1) + cw as usize * 2, "uv plane")?;
    let mut image = yuv::YuvBiPlanarImageMut {
        y_plane: yuv::BufferStoreMut::Borrowed(y),
        y_stride: y_stride as u32,
        uv_plane: yuv::BufferStoreMut::Borrowed(uv),
        uv_stride: uv_stride as u32,
        width,
        height,
    };
    yuv::bgra_to_yuv_nv12(&mut image, bgra, stride as u32, RANGE, MATRIX, YuvConversionMode::Balanced).map_err(err)
}

/// Planes of an I420 picture with their own strides (decoder output).
pub struct I420Planes<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub y_stride: usize,
    pub u_stride: usize,
    pub v_stride: usize,
}

fn planar<'a>(p: &I420Planes<'a>, width: u32, height: u32) -> YuvPlanarImage<'a, u8> {
    YuvPlanarImage {
        y_plane: p.y,
        y_stride: p.y_stride as u32,
        u_plane: p.u,
        u_stride: p.u_stride as u32,
        v_plane: p.v,
        v_stride: p.v_stride as u32,
        width,
        height,
    }
}

fn packed(i420: &[u8], width: u32, height: u32) -> Result<I420Planes<'_>> {
    check(i420.len(), i420_len(width, height), "i420")?;
    let (y, u, v) = split(i420, width, height);
    let (cw, _) = chroma_size(width, height);
    Ok(I420Planes { y, u, v, y_stride: width as usize, u_stride: cw as usize, v_stride: cw as usize })
}

/// Converts a tightly packed I420 picture to RGBA (alpha 255), `width * 4` bytes per row.
pub fn i420_to_rgba(i420: &[u8], width: u32, height: u32, rgba: &mut [u8]) -> Result<()> {
    let p = packed(i420, width, height)?;
    check(rgba.len(), width as usize * height as usize * 4, "rgba")?;
    yuv::yuv420_to_rgba(&planar(&p, width, height), rgba, width * 4, RANGE, MATRIX).map_err(err)
}

/// Converts a tightly packed I420 picture to BGRA (alpha 255), `width * 4` bytes per row.
pub fn i420_to_bgra(i420: &[u8], width: u32, height: u32, bgra: &mut [u8]) -> Result<()> {
    let p = packed(i420, width, height)?;
    check(bgra.len(), width as usize * height as usize * 4, "bgra")?;
    yuv::yuv420_to_bgra(&planar(&p, width, height), bgra, width * 4, RANGE, MATRIX).map_err(err)
}

/// Copies strided planes into a tightly packed I420 buffer.
pub fn pack_i420(p: &I420Planes<'_>, width: u32, height: u32, dst: &mut Vec<u8>) {
    let (cw, ch) = chroma_size(width, height);
    dst.clear();
    dst.reserve(i420_len(width, height));
    for (plane, stride, w, h) in
        [(p.y, p.y_stride, width, height), (p.u, p.u_stride, cw, ch), (p.v, p.v_stride, cw, ch)]
    {
        for row in 0..h as usize {
            dst.extend_from_slice(&plane[row * stride..row * stride + w as usize]);
        }
    }
}

/// Peak signal-to-noise ratio of two 8 bit buffers in dB (infinity when equal).
pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let se: u64 = a.iter().zip(b).map(|(&x, &y)| (x as i32 - y as i32).pow(2) as u64).sum();
    if se == 0 {
        return f64::INFINITY;
    }
    let mse = se as f64 / a.len() as f64;
    10.0 * (255.0 * 255.0 / mse).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(w: u32, h: u32, stride: usize) -> Vec<u8> {
        let mut buf = vec![0u8; stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = y * stride + x * 4;
                buf[i] = (x * 2 % 256) as u8;
                buf[i + 1] = (y * 3 % 256) as u8;
                buf[i + 2] = ((x + y) % 256) as u8;
                buf[i + 3] = 255;
            }
        }
        buf
    }

    fn rgb_of_bgra(bgra: &[u8], w: u32, h: u32, stride: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = y * stride + x * 4;
                out.extend_from_slice(&[bgra[i + 2], bgra[i + 1], bgra[i]]);
            }
        }
        out
    }

    fn rgb_of_rgba(rgba: &[u8]) -> Vec<u8> {
        rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
    }

    #[test]
    fn known_colors_bt601_limited() {
        // white, black, red, green, blue in BGRA; expected Y and (U, V) per BT.601 limited range
        let cases: [([u8; 4], u8, u8, u8); 5] = [
            ([255, 255, 255, 255], 235, 128, 128),
            ([0, 0, 0, 255], 16, 128, 128),
            ([0, 0, 255, 255], 81, 90, 240),
            ([0, 255, 0, 255], 145, 54, 34),
            ([255, 0, 0, 255], 41, 240, 110),
        ];
        for (px, ey, eu, ev) in cases {
            let bgra: Vec<u8> = px.iter().copied().cycle().take(4 * 4 * 2).collect();
            let mut out = I420::default();
            bgra_to_i420(&bgra, 16, 4, 2, &mut out).unwrap();
            let (y, u, v) = out.planes();
            assert!(y.iter().all(|&s| s.abs_diff(ey) <= 1), "{px:?}: y {y:?} != {ey}");
            assert!(u.iter().all(|&s| s.abs_diff(eu) <= 1), "{px:?}: u {u:?} != {eu}");
            assert!(v.iter().all(|&s| s.abs_diff(ev) <= 1), "{px:?}: v {v:?} != {ev}");
        }
    }

    #[test]
    fn roundtrip_with_stride_and_odd_size() {
        for (w, h, pad) in [(64, 36, 0), (33, 17, 12), (1, 1, 0), (5, 3, 4), (1920, 1080, 64)] {
            let stride = w as usize * 4 + pad;
            let bgra = pattern(w, h, stride);
            let mut yuv = I420::default();
            bgra_to_i420(&bgra, stride, w, h, &mut yuv).unwrap();
            assert_eq!(yuv.data.len(), i420_len(w, h));
            let mut rgba = vec![0; (w * h * 4) as usize];
            i420_to_rgba(&yuv.data, w, h, &mut rgba).unwrap();
            assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
            let p = psnr(&rgb_of_bgra(&bgra, w, h, stride), &rgb_of_rgba(&rgba));
            assert!(p > 30.0, "{w}x{h}: psnr {p}");
            let mut bgra2 = vec![0; (w * h * 4) as usize];
            i420_to_bgra(&yuv.data, w, h, &mut bgra2).unwrap();
            assert_eq!(rgb_of_bgra(&bgra2, w, h, w as usize * 4), rgb_of_rgba(&rgba));
        }
    }

    #[test]
    fn nv12_matches_i420() {
        let (w, h, stride) = (35, 19, 35 * 4 + 8);
        let bgra = pattern(w, h, stride);
        let mut i420 = I420::default();
        bgra_to_i420(&bgra, stride, w, h, &mut i420).unwrap();
        let (cw, ch) = chroma_size(w, h);
        let (ys, uvs) = (40, 48);
        let mut y = vec![0u8; ys * h as usize];
        let mut uv = vec![0u8; uvs * ch as usize];
        bgra_to_nv12(&bgra, stride, w, h, &mut y, ys, &mut uv, uvs).unwrap();
        let (ey, eu, ev) = i420.planes();
        for r in 0..h as usize {
            assert_eq!(&y[r * ys..r * ys + w as usize], &ey[r * w as usize..(r + 1) * w as usize]);
        }
        for r in 0..ch as usize {
            for c in 0..cw as usize {
                assert_eq!(uv[r * uvs + 2 * c], eu[r * cw as usize + c]);
                assert_eq!(uv[r * uvs + 2 * c + 1], ev[r * cw as usize + c]);
            }
        }
    }

    #[test]
    fn rejects_short_buffers() {
        let mut out = I420::default();
        assert!(bgra_to_i420(&[0; 10], 16, 4, 2, &mut out).is_err());
        assert!(bgra_to_i420(&[0; 64], 8, 4, 2, &mut out).is_err());
        assert!(i420_to_rgba(&[0; 5], 4, 2, &mut [0; 32]).is_err());
    }

    #[test]
    fn pack_strided_planes() {
        let (w, h) = (3, 3);
        let y: Vec<u8> = (0..24).collect();
        let u: Vec<u8> = (100..116).collect();
        let v: Vec<u8> = (200..216).collect();
        let p = I420Planes { y: &y, u: &u, v: &v, y_stride: 8, u_stride: 8, v_stride: 8 };
        let mut out = Vec::new();
        pack_i420(&p, w, h, &mut out);
        assert_eq!(out, vec![0, 1, 2, 8, 9, 10, 16, 17, 18, 100, 101, 108, 109, 200, 201, 208, 209]);
    }
}
