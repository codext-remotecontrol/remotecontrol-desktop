//! CPU downscaling of BGRA frames (area average, fixed point, separable), shared by the Windows and Linux
//! backends where the OS does not scale for us. Included by path from those modules.

const SHIFT: u32 = 14;
const ONE: u32 = 1 << SHIFT;
/// The vertical pass keeps 8 fractional bits: `sum >> 6` of a 14 bit weighted sum fits in u16.
const VSHIFT: u32 = SHIFT - 8;

/// Output size for a `w` x `h` source limited to `max_width` (0 = native): aspect kept, both even.
pub fn fit(w: u32, h: u32, max_width: u32) -> (u32, u32) {
    if max_width == 0 || w <= max_width {
        return (even(w), even(h));
    }
    let ow = even(max_width);
    let oh = ((h as u64 * ow as u64 + w as u64 / 2) / w as u64) as u32;
    (ow, even(oh))
}

fn even(v: u32) -> u32 {
    if v >= 2 { v & !1 } else { v }
}

/// Weights of one axis: output `i` reads `count[i]` source pixels from `start[i]` with `weights[offset[i]..]`.
struct Taps {
    start: Vec<u32>,
    count: Vec<u16>,
    offset: Vec<u32>,
    weights: Vec<u16>,
    /// The same weights padded to exactly four taps (start shifted to stay inside the source), when every output
    /// pixel needs at most four. Lets the horizontal pass run without inner loops.
    fixed4: Option<Vec<(u32, [u16; 4])>>,
}

impl Taps {
    fn new(src: u32, dst: u32) -> Self {
        let scale = src as f64 / dst as f64;
        let mut t = Taps {
            start: Vec::with_capacity(dst as usize),
            count: Vec::with_capacity(dst as usize),
            offset: Vec::with_capacity(dst as usize),
            weights: Vec::new(),
            fixed4: None,
        };
        for i in 0..dst {
            let (a, b) = if scale >= 1.0 {
                (i as f64 * scale, ((i + 1) as f64 * scale).min(src as f64))
            } else {
                // Upscaling never happens in practice; fall back to nearest.
                let c = ((i as f64 + 0.5) * scale).floor().min(src as f64 - 1.0);
                (c, c + 1.0)
            };
            let first = a.floor() as u32;
            let last = (b.ceil() as u32).clamp(first + 1, src);
            let span = b - a;
            let off = t.weights.len();
            let mut sum = 0u32;
            let mut best = (0usize, 0u16);
            for j in first..last {
                let overlap = (b.min(j as f64 + 1.0) - a.max(j as f64)).max(0.0);
                let w = (overlap / span * ONE as f64).round() as u16;
                if w > best.1 {
                    best = (t.weights.len(), w);
                }
                sum += w as u32;
                t.weights.push(w);
            }
            let fix = ONE as i64 - sum as i64;
            let k = best.0;
            t.weights[k] = (t.weights[k] as i64 + fix) as u16;
            t.start.push(first);
            t.count.push((last - first) as u16);
            t.offset.push(off as u32);
        }
        if src >= 4 && t.count.iter().all(|&c| c <= 4) {
            let fixed = (0..dst as usize)
                .map(|i| {
                    let (start, w) = t.get(i);
                    let s = start.min(src as usize - 4);
                    let mut out = [0u16; 4];
                    out[start - s..start - s + w.len()].copy_from_slice(w);
                    (s as u32, out)
                })
                .collect();
            t.fixed4 = Some(fixed);
        }
        t
    }

    #[inline]
    fn get(&self, i: usize) -> (usize, &[u16]) {
        let off = self.offset[i] as usize;
        (
            self.start[i] as usize,
            &self.weights[off..off + self.count[i] as usize],
        )
    }
}

/// Scales BGRA pictures of one fixed size to another. Alpha of the output is always 255.
pub struct Scaler {
    pub src_w: u32,
    pub src_h: u32,
    pub dst_w: u32,
    pub dst_h: u32,
    h: Taps,
    v: Taps,
    threads: usize,
    /// Exactly half the size in both directions (4K -> 1080p): a plain 2x2 average.
    half: bool,
}

impl Scaler {
    pub fn new(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Self {
        let work = src_w as usize * src_h as usize;
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let threads = if work >= 1_500_000 {
            cores.clamp(1, 4)
        } else {
            1
        };
        Self {
            src_w,
            src_h,
            dst_w,
            dst_h,
            h: Taps::new(src_w, dst_w),
            v: Taps::new(src_h, dst_h),
            threads,
            half: src_w == dst_w * 2 && src_h == dst_h * 2,
        }
    }

    /// `src` has `src_stride` bytes per row, `dst` gets `dst_stride` bytes per row.
    pub fn scale(&self, src: &[u8], src_stride: usize, dst: &mut [u8], dst_stride: usize) {
        let dh = self.dst_h as usize;
        assert!(src_stride >= self.src_w as usize * 4 && dst_stride >= self.dst_w as usize * 4);
        assert!(src.len() >= src_stride * (self.src_h as usize - 1) + self.src_w as usize * 4);
        assert!(dst.len() >= dst_stride * (dh - 1) + self.dst_w as usize * 4);
        if self.threads <= 1 {
            self.rows(src, src_stride, dst, dst_stride, 0, dh);
            return;
        }
        let per = dh.div_ceil(self.threads);
        std::thread::scope(|s| {
            let mut rest = &mut dst[..];
            let mut y0 = 0;
            while y0 < dh {
                let n = per.min(dh - y0);
                let take = if y0 + n == dh {
                    rest.len()
                } else {
                    n * dst_stride
                };
                let (band, tail) = rest.split_at_mut(take);
                rest = tail;
                let first = y0;
                s.spawn(move || self.rows(src, src_stride, band, dst_stride, first, n));
                y0 += n;
            }
        });
    }

    /// Picks the widest vector unit the CPU has: the same code compiled with AVX2 runs about twice as fast as the
    /// SSE2 baseline build.
    fn rows(
        &self,
        src: &[u8],
        src_stride: usize,
        dst: &mut [u8],
        dst_stride: usize,
        first: usize,
        n: usize,
    ) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU supports AVX2 (checked above).
            unsafe { self.rows_avx2(src, src_stride, dst, dst_stride, first, n) };
            return;
        }
        self.rows_impl(src, src_stride, dst, dst_stride, first, n);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn rows_avx2(
        &self,
        src: &[u8],
        src_stride: usize,
        dst: &mut [u8],
        dst_stride: usize,
        first: usize,
        n: usize,
    ) {
        self.rows_impl(src, src_stride, dst, dst_stride, first, n);
    }

    #[inline(always)]
    fn rows_half(
        &self,
        src: &[u8],
        src_stride: usize,
        dst: &mut [u8],
        dst_stride: usize,
        first: usize,
        n: usize,
    ) {
        let dw = self.dst_w as usize;
        for r in 0..n {
            let y = (first + r) * 2;
            let a = src[y * src_stride..][..dw * 8].as_chunks::<8>().0;
            let b = src[(y + 1) * src_stride..][..dw * 8].as_chunks::<8>().0;
            let out = dst[r * dst_stride..][..dw * 4].as_chunks_mut::<4>().0;
            for ((o, pa), pb) in out.iter_mut().zip(a).zip(b) {
                let avg = |c: usize| {
                    ((pa[c] as u16 + pa[c + 4] as u16 + pb[c] as u16 + pb[c + 4] as u16 + 2) >> 2)
                        as u8
                };
                *o = [avg(0), avg(1), avg(2), 255];
            }
        }
    }

    #[inline(always)]
    fn rows_impl(
        &self,
        src: &[u8],
        src_stride: usize,
        dst: &mut [u8],
        dst_stride: usize,
        first: usize,
        n: usize,
    ) {
        if self.half {
            self.rows_half(src, src_stride, dst, dst_stride, first, n);
            return;
        }
        let sw4 = self.src_w as usize * 4;
        let mut acc = vec![0u32; sw4];
        let mut row16 = vec![0u16; sw4];
        const ROUND: u32 = 1 << (SHIFT + 8 - 1);
        const OUT: u32 = SHIFT + 8;
        for r in 0..n {
            let (ys, yw) = self.v.get(first + r);
            let line = |k: usize| &src[(ys + k) * src_stride..][..sw4];
            match *yw {
                [w0] => {
                    let w0 = w0 as u32;
                    for (o, &a) in row16.iter_mut().zip(line(0)) {
                        *o = ((w0 * a as u32) >> VSHIFT) as u16;
                    }
                }
                [w0, w1] => {
                    let (w0, w1) = (w0 as u32, w1 as u32);
                    for ((o, &a), &b) in row16.iter_mut().zip(line(0)).zip(line(1)) {
                        *o = ((w0 * a as u32 + w1 * b as u32) >> VSHIFT) as u16;
                    }
                }
                [w0, w1, w2] => {
                    let (w0, w1, w2) = (w0 as u32, w1 as u32, w2 as u32);
                    for (((o, &a), &b), &c) in
                        row16.iter_mut().zip(line(0)).zip(line(1)).zip(line(2))
                    {
                        *o = ((w0 * a as u32 + w1 * b as u32 + w2 * c as u32) >> VSHIFT) as u16;
                    }
                }
                _ => {
                    acc.fill(0);
                    for (k, &w) in yw.iter().enumerate() {
                        let w = w as u32;
                        for (a, &v) in acc.iter_mut().zip(line(k)) {
                            *a += w * v as u32;
                        }
                    }
                    for (o, &a) in row16.iter_mut().zip(&acc) {
                        *o = (a >> VSHIFT) as u16;
                    }
                }
            }
            let out = &mut dst[r * dst_stride..][..self.dst_w as usize * 4];
            let px_out = out.as_chunks_mut::<4>().0;
            if let Some(fixed) = &self.h.fixed4 {
                for (px, (xs, w)) in px_out.iter_mut().zip(fixed) {
                    let p: &[u16; 16] = row16[*xs as usize * 4..][..16].try_into().unwrap();
                    let w = w.map(|v| v as u32);
                    let ch = |c: usize| {
                        let v = w[0] * p[c] as u32
                            + w[1] * p[4 + c] as u32
                            + w[2] * p[8 + c] as u32
                            + w[3] * p[12 + c] as u32;
                        ((v + ROUND) >> OUT) as u8
                    };
                    *px = [ch(0), ch(1), ch(2), 255];
                }
                continue;
            }
            for (ox, px) in px_out.iter_mut().enumerate() {
                let (xs, xw) = self.h.get(ox);
                let (mut b, mut g, mut rr) = (0u32, 0u32, 0u32);
                for (j, &w) in xw.iter().enumerate() {
                    let p = &row16[(xs + j) * 4..][..3];
                    let w = w as u32;
                    b += w * p[0] as u32;
                    g += w * p[1] as u32;
                    rr += w * p[2] as u32;
                }
                *px = [
                    ((b + ROUND) >> OUT) as u8,
                    ((g + ROUND) >> OUT) as u8,
                    ((rr + ROUND) >> OUT) as u8,
                    255,
                ];
            }
        }
    }
}

/// Copies `h` rows of `w` BGRA pixels and forces alpha to 255.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn copy_opaque(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    w: usize,
    h: usize,
) {
    for y in 0..h {
        let s = &src[y * src_stride..][..w * 4];
        let d = &mut dst[y * dst_stride..][..w * 4];
        d.copy_from_slice(s);
        for a in d.iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
    }
}

/// Alpha-blends a straight-alpha RGBA image (`iw` x `ih`) onto a BGRA picture at (x, y), scaled by `scale`
/// with nearest-neighbour sampling. Used to draw the cursor into frames when asked to.
#[allow(clippy::too_many_arguments)]
pub fn blend_rgba(
    dst: &mut [u8],
    dst_stride: usize,
    dst_w: u32,
    dst_h: u32,
    rgba: &[u8],
    iw: u32,
    ih: u32,
    x: f32,
    y: f32,
    scale: f32,
) {
    let ow = ((iw as f32 * scale).round() as i64).max(1);
    let oh = ((ih as f32 * scale).round() as i64).max(1);
    let x0 = x.round() as i64;
    let y0 = y.round() as i64;
    for oy in 0..oh {
        let dy = y0 + oy;
        if dy < 0 || dy >= dst_h as i64 {
            continue;
        }
        let sy = ((oy as f32 / scale) as u32).min(ih - 1);
        for ox in 0..ow {
            let dx = x0 + ox;
            if dx < 0 || dx >= dst_w as i64 {
                continue;
            }
            let sx = ((ox as f32 / scale) as u32).min(iw - 1);
            let s = &rgba[((sy * iw + sx) * 4) as usize..][..4];
            let a = s[3] as u32;
            if a == 0 {
                continue;
            }
            let d = &mut dst[dy as usize * dst_stride + dx as usize * 4..][..4];
            for (c, sc) in [(0usize, 2usize), (1, 1), (2, 0)] {
                d[c] = ((s[sc] as u32 * a + d[c] as u32 * (255 - a) + 127) / 255) as u8;
            }
            d[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_aspect_and_even() {
        assert_eq!(fit(1920, 1080, 0), (1920, 1080));
        assert_eq!(fit(1920, 1080, 1920), (1920, 1080));
        assert_eq!(fit(3840, 2160, 1920), (1920, 1080));
        assert_eq!(fit(2560, 1600, 1280), (1280, 800));
        assert_eq!(fit(1366, 768, 1000), (1000, 562));
        assert_eq!(fit(1365, 767, 0), (1364, 766));
        let (w, h) = fit(2880, 1800, 1333);
        assert_eq!((w % 2, h % 2), (0, 0));
        assert_eq!(w, 1332);
    }

    #[test]
    fn weights_sum_to_one() {
        for (s, d) in [
            (3840, 1920),
            (2560, 1920),
            (1366, 1000),
            (1000, 999),
            (7, 3),
            (1080, 1080),
        ] {
            let t = Taps::new(s, d);
            for i in 0..d as usize {
                let (start, w) = t.get(i);
                assert_eq!(
                    w.iter().map(|&x| x as u32).sum::<u32>(),
                    ONE,
                    "{s}->{d} at {i}"
                );
                assert!(start + w.len() <= s as usize);
            }
        }
    }

    fn solid(w: u32, h: u32, px: [u8; 4], stride: usize) -> Vec<u8> {
        let mut v = vec![0u8; stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                v[y * stride + x * 4..][..4].copy_from_slice(&px);
            }
        }
        v
    }

    #[test]
    fn solid_color_survives() {
        let (sw, sh) = (1000, 700);
        let src = solid(sw, sh, [10, 128, 250, 0], sw as usize * 4 + 64);
        for (dw, dh) in [(500, 350), (640, 448), (998, 698)] {
            let s = Scaler::new(sw, sh, dw, dh);
            let mut dst = vec![0u8; dw as usize * 4 * dh as usize];
            s.scale(&src, sw as usize * 4 + 64, &mut dst, dw as usize * 4);
            assert!(
                dst.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p == &[10, 128, 250, 255]),
                "{dw}x{dh}"
            );
        }
    }

    #[test]
    fn halving_averages_pixels() {
        let (sw, sh) = (8, 4);
        let mut src = vec![0u8; 8 * 4 * 4];
        for y in 0..sh {
            for x in 0..sw {
                let v = if (x + y) % 2 == 0 { 255 } else { 0 };
                src[(y * sw + x) * 4..][..4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let s = Scaler::new(8, 4, 4, 2);
        let mut dst = vec![0u8; 4 * 2 * 4];
        s.scale(&src, 32, &mut dst, 16);
        for p in dst.as_chunks::<4>().0 {
            assert!((127..=128).contains(&p[0]), "{p:?}");
        }
    }

    #[test]
    fn large_frame_multithreaded_matches_single() {
        let (sw, sh, dw, dh) = (2560u32, 1600u32, 1280u32, 800u32);
        let mut src = vec![0u8; (sw * sh * 4) as usize];
        for (i, b) in src.iter_mut().enumerate() {
            *b = (i * 7 % 251) as u8;
        }
        let mt = Scaler::new(sw, sh, dw, dh);
        let mut st = Scaler::new(sw, sh, dw, dh);
        st.threads = 1;
        let mut a = vec![0u8; (dw * dh * 4) as usize];
        let mut b = a.clone();
        mt.scale(&src, sw as usize * 4, &mut a, dw as usize * 4);
        st.scale(&src, sw as usize * 4, &mut b, dw as usize * 4);
        assert!(a == b);
    }

    #[test]
    fn half_size_fast_path_matches_area_filter() {
        let (sw, sh) = (640u32, 360u32);
        let src: Vec<u8> = (0..sw * sh * 4).map(|i| (i * 7 % 251) as u8).collect();
        let fast = Scaler::new(sw, sh, sw / 2, sh / 2);
        assert!(fast.half);
        let mut general = Scaler::new(sw, sh, sw / 2, sh / 2);
        general.half = false;
        let mut a = vec![0u8; (sw * sh) as usize];
        let mut b = a.clone();
        fast.scale(&src, sw as usize * 4, &mut a, sw as usize * 2);
        general.scale(&src, sw as usize * 4, &mut b, sw as usize * 2);
        assert!(a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 1));
    }

    #[test]
    fn blend_draws_inside_bounds_only() {
        let mut dst = vec![0u8; 4 * 4 * 4];
        let img = vec![
            255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 255, 255, 255, 255,
        ];
        blend_rgba(&mut dst, 16, 4, 4, &img, 2, 2, 3.0, 3.0, 1.0);
        assert_eq!(&dst[(3 * 4 + 3) * 4..][..4], &[0, 0, 255, 255]);
        assert!(dst[..(3 * 4 + 3) * 4].iter().all(|&b| b == 0));
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore]
    fn scale_bench() {
        for (sw, sh, dw, dh) in [
            (1920, 1080, 1280, 720),
            (2560, 1440, 1920, 1080),
            (3840, 2160, 1920, 1080),
            (1920, 1080, 960, 540),
        ] {
            let mut src = vec![0u8; (sw * sh * 4) as usize];
            for (i, b) in src.iter_mut().enumerate() {
                *b = (i * 31 % 253) as u8;
            }
            let mut dst = vec![0u8; (dw * dh * 4) as usize];
            for threads in [1, 0] {
                let mut s = Scaler::new(sw, sh, dw, dh);
                if threads == 1 {
                    s.threads = 1;
                }
                s.scale(&src, sw as usize * 4, &mut dst, dw as usize * 4);
                let t = Instant::now();
                for _ in 0..20 {
                    s.scale(&src, sw as usize * 4, &mut dst, dw as usize * 4);
                }
                println!(
                    "scale {sw}x{sh} -> {dw}x{dh}, {} thread(s): {:.2?}",
                    s.threads,
                    t.elapsed() / 20
                );
            }
        }
    }
}
