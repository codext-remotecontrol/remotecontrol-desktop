//! Minimal lossless H.264 (Annex B) encoder for synthetic test pictures.
//!
//! Constrained Baseline, CAVLC. Key frames are IDR slices made of I_PCM macroblocks; later frames are P slices
//! that skip unchanged macroblocks and resend changed ones as I_PCM. Every decoder reproduces the input exactly.

pub const LOG2_MAX_FRAME_NUM: u32 = 8;

const NAL_SPS: u8 = 0x67;
const NAL_PPS: u8 = 0x68;
const NAL_IDR: u8 = 0x65;
const NAL_P: u8 = 0x41;

const SLICE_P: u32 = 5;
const SLICE_I: u32 = 7;
const MB_I_PCM_IN_I: u32 = 25;
const MB_I_PCM_IN_P: u32 = 30;

/// A planar 4:2:0 picture (BT.601 limited range), chroma planes are `ceil(w/2) x ceil(h/2)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I420 {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl I420 {
    pub fn new(width: usize, height: usize) -> Self {
        let (cw, ch) = chroma_size(width, height);
        Self {
            width,
            height,
            y: vec![16; width * height],
            u: vec![128; cw * ch],
            v: vec![128; cw * ch],
        }
    }

    pub fn chroma_width(&self) -> usize {
        self.width.div_ceil(2)
    }

    pub fn chroma_height(&self) -> usize {
        self.height.div_ceil(2)
    }
}

pub fn chroma_size(width: usize, height: usize) -> (usize, usize) {
    (width.div_ceil(2), height.div_ceil(2))
}

#[derive(Default)]
pub struct BitWriter {
    out: Vec<u8>,
    acc: u8,
    used: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            out: Vec::with_capacity(bytes),
            acc: 0,
            used: 0,
        }
    }

    pub fn bit(&mut self, on: bool) {
        self.acc = (self.acc << 1) | on as u8;
        self.used += 1;
        if self.used == 8 {
            self.out.push(self.acc);
            self.acc = 0;
            self.used = 0;
        }
    }

    pub fn bits(&mut self, count: u32, value: u64) {
        for i in (0..count).rev() {
            self.bit((value >> i) & 1 == 1);
        }
    }

    pub fn ue(&mut self, value: u32) {
        let x = value as u64 + 1;
        let len = 64 - x.leading_zeros();
        self.bits(len - 1, 0);
        self.bits(len, x);
    }

    pub fn se(&mut self, value: i32) {
        let mapped = if value > 0 {
            2 * value as i64 - 1
        } else {
            -2 * value as i64
        };
        self.ue(mapped as u32);
    }

    pub fn is_aligned(&self) -> bool {
        self.used == 0
    }

    pub fn align_zero(&mut self) {
        while !self.is_aligned() {
            self.bit(false);
        }
    }

    pub fn trailing_bits(&mut self) {
        self.bit(true);
        self.align_zero();
    }

    /// Appends whole bytes; the writer must be byte aligned.
    pub fn bytes(&mut self, data: &[u8]) {
        debug_assert!(self.is_aligned());
        self.out.extend_from_slice(data);
    }

    pub fn len_bits(&self) -> usize {
        self.out.len() * 8 + self.used as usize
    }

    pub fn finish(mut self) -> Vec<u8> {
        if !self.is_aligned() {
            self.align_zero();
        }
        self.out
    }
}

/// Appends one NAL unit with a 4-byte start code, inserting emulation prevention bytes.
pub fn write_nal(out: &mut Vec<u8>, header: u8, rbsp: &[u8]) {
    out.reserve(rbsp.len() + rbsp.len() / 64 + 5);
    out.extend_from_slice(&[0, 0, 0, 1, header]);
    let mut zeros = 0u32;
    let mut start = 0;
    for (i, &b) in rbsp.iter().enumerate() {
        if zeros >= 2 && b <= 3 {
            out.extend_from_slice(&rbsp[start..i]);
            out.push(3);
            start = i;
            zeros = 0;
        }
        if b == 0 { zeros += 1 } else { zeros = 0 }
    }
    out.extend_from_slice(&rbsp[start..]);
}

/// Splits an Annex B stream into NAL payloads (header byte included, emulation prevention kept).
pub fn split_nals(stream: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= stream.len() {
        if stream[i] == 0 && stream[i + 1] == 0 && stream[i + 2] == 1 {
            starts.push((i, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut nals = Vec::with_capacity(starts.len());
    for (k, &(_, body)) in starts.iter().enumerate() {
        let mut end = starts
            .get(k + 1)
            .map(|&(code, _)| code)
            .unwrap_or(stream.len());
        while end > body && stream[end - 1] == 0 {
            end -= 1;
        }
        nals.push(&stream[body..end]);
    }
    nals
}

/// The smallest level whose frame size limit fits (assuming up to 60 fps for 1080p).
pub fn level_for(mbs: usize) -> u8 {
    match mbs {
        0..=8704 => 42,
        8705..=22080 => 50,
        22081..=36864 => 51,
        _ => 60,
    }
}

pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub key: bool,
}

pub struct H264TestEncoder {
    width: usize,
    height: usize,
    mb_w: usize,
    mb_h: usize,
    prev: Option<I420>,
    frame_num: u32,
    idr_pic_id: u32,
}

impl H264TestEncoder {
    pub fn new(width: usize, height: usize) -> Self {
        let width = width.max(2);
        let height = height.max(2);
        Self {
            width,
            height,
            mb_w: width.div_ceil(16),
            mb_h: height.div_ceil(16),
            prev: None,
            frame_num: 0,
            idr_pic_id: 0,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn level_idc(&self) -> u8 {
        level_for(self.mb_w * self.mb_h)
    }

    /// WebCodecs codec string, e.g. `avc1.42C02A`.
    pub fn codec_string(&self) -> String {
        format!("avc1.42C0{:02X}", self.level_idc())
    }

    pub fn sps(&self) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.bits(8, 66);
        w.bits(8, 0b1100_0000);
        w.bits(8, self.level_idc() as u64);
        w.ue(0);
        w.ue(LOG2_MAX_FRAME_NUM - 4);
        w.ue(2);
        w.ue(1);
        w.bit(false);
        w.ue(self.mb_w as u32 - 1);
        w.ue(self.mb_h as u32 - 1);
        w.bit(true);
        w.bit(true);
        let crop_right = (self.mb_w * 16 - self.width) / 2;
        let crop_bottom = (self.mb_h * 16 - self.height) / 2;
        let cropping = crop_right > 0 || crop_bottom > 0;
        w.bit(cropping);
        if cropping {
            w.ue(0);
            w.ue(crop_right as u32);
            w.ue(0);
            w.ue(crop_bottom as u32);
        }
        w.bit(true);
        self.write_vui(&mut w);
        w.trailing_bits();
        w.finish()
    }

    fn write_vui(&self, w: &mut BitWriter) {
        w.bit(true);
        w.bits(8, 1);
        w.bit(false);
        w.bit(true);
        w.bits(3, 5);
        w.bit(false);
        w.bit(true);
        w.bits(8, 1);
        w.bits(8, 1);
        w.bits(8, 6);
        w.bit(false);
        w.bit(false);
        w.bit(false);
        w.bit(false);
        w.bit(false);
        w.bit(true);
        w.bit(true);
        w.ue(0);
        w.ue(0);
        w.ue(16);
        w.ue(16);
        w.ue(0);
        w.ue(1);
    }

    pub fn pps(&self) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(0);
        w.bit(false);
        w.bit(false);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.bit(false);
        w.bits(2, 0);
        w.se(0);
        w.se(0);
        w.se(0);
        w.bit(true);
        w.bit(false);
        w.bit(false);
        w.trailing_bits();
        w.finish()
    }

    /// Encodes one picture. Returns `None` when nothing changed and no key frame was requested.
    pub fn encode(&mut self, frame: &I420, force_key: bool) -> Option<EncodedFrame> {
        if frame.width != self.width || frame.height != self.height {
            *self = Self::new(frame.width, frame.height);
        }
        let key = force_key || self.prev.is_none();
        let changed = if key {
            Vec::new()
        } else {
            let prev = self.prev.as_ref()?;
            let changed = self.changed_macroblocks(prev, frame);
            if !changed.iter().any(|&c| c) {
                return None;
            }
            changed
        };

        let mut out = Vec::new();
        if key {
            write_nal(&mut out, NAL_SPS, &self.sps());
            write_nal(&mut out, NAL_PPS, &self.pps());
        }

        let coded = if key {
            self.mb_w * self.mb_h
        } else {
            changed.iter().filter(|&&c| c).count()
        };
        let mut w = BitWriter::with_capacity(coded * 388 + 32);
        w.ue(0);
        w.ue(if key { SLICE_I } else { SLICE_P });
        w.ue(0);
        let frame_num = if key { 0 } else { self.frame_num };
        w.bits(LOG2_MAX_FRAME_NUM, frame_num as u64);
        if key {
            w.ue(self.idr_pic_id);
        } else {
            w.bit(false);
            w.bit(false);
        }
        if key {
            w.bit(false);
            w.bit(false);
        } else {
            w.bit(false);
        }
        w.se(0);
        w.ue(1);

        let mut mb = [0u8; 384];
        if key {
            for my in 0..self.mb_h {
                for mx in 0..self.mb_w {
                    w.ue(MB_I_PCM_IN_I);
                    w.align_zero();
                    self.pcm_samples(frame, mx, my, &mut mb);
                    w.bytes(&mb);
                }
            }
        } else {
            let mut skip = 0u32;
            for (addr, &is_changed) in changed.iter().enumerate() {
                if !is_changed {
                    skip += 1;
                    continue;
                }
                w.ue(skip);
                skip = 0;
                w.ue(MB_I_PCM_IN_P);
                w.align_zero();
                self.pcm_samples(frame, addr % self.mb_w, addr / self.mb_w, &mut mb);
                w.bytes(&mb);
            }
            if skip > 0 {
                w.ue(skip);
            }
        }
        w.trailing_bits();
        write_nal(&mut out, if key { NAL_IDR } else { NAL_P }, &w.finish());

        let max_frame_num = 1u32 << LOG2_MAX_FRAME_NUM;
        self.frame_num = (frame_num + 1) % max_frame_num;
        if key {
            self.idr_pic_id = (self.idr_pic_id + 1) % 65536;
        }
        match &mut self.prev {
            Some(prev) => {
                prev.y.copy_from_slice(&frame.y);
                prev.u.copy_from_slice(&frame.u);
                prev.v.copy_from_slice(&frame.v);
            }
            None => self.prev = Some(frame.clone()),
        }
        Some(EncodedFrame { data: out, key })
    }

    fn changed_macroblocks(&self, prev: &I420, cur: &I420) -> Vec<bool> {
        let mut changed = vec![false; self.mb_w * self.mb_h];
        let (w, h) = (self.width, self.height);
        let cw = cur.chroma_width();
        let ch = cur.chroma_height();
        for my in 0..self.mb_h {
            let y0 = my * 16;
            let y1 = (y0 + 16).min(h);
            let cy0 = my * 8;
            let cy1 = (cy0 + 8).min(ch);
            let band_same = cur.y[y0 * w..y1 * w] == prev.y[y0 * w..y1 * w]
                && cur.u[cy0 * cw..cy1 * cw] == prev.u[cy0 * cw..cy1 * cw]
                && cur.v[cy0 * cw..cy1 * cw] == prev.v[cy0 * cw..cy1 * cw];
            if band_same {
                continue;
            }
            for mx in 0..self.mb_w {
                let x0 = mx * 16;
                let x1 = (x0 + 16).min(w);
                let cx0 = mx * 8;
                let cx1 = (cx0 + 8).min(cw);
                let luma = (y0..y1)
                    .any(|y| cur.y[y * w + x0..y * w + x1] != prev.y[y * w + x0..y * w + x1]);
                let chroma = || {
                    (cy0..cy1).any(|y| {
                        let r = y * cw + cx0..y * cw + cx1;
                        cur.u[r.clone()] != prev.u[r.clone()] || cur.v[r.clone()] != prev.v[r]
                    })
                };
                changed[my * self.mb_w + mx] = luma || chroma();
            }
        }
        changed
    }

    fn pcm_samples(&self, frame: &I420, mx: usize, my: usize, out: &mut [u8; 384]) {
        let (w, h) = (frame.width, frame.height);
        let cw = frame.chroma_width();
        let ch = frame.chroma_height();
        let mut i = 0;
        for row in 0..16 {
            let y = (my * 16 + row).min(h - 1);
            for col in 0..16 {
                let x = (mx * 16 + col).min(w - 1);
                out[i] = frame.y[y * w + x].max(1);
                i += 1;
            }
        }
        for plane in [&frame.u, &frame.v] {
            for row in 0..8 {
                let y = (my * 8 + row).min(ch - 1);
                for col in 0..8 {
                    let x = (mx * 8 + col).min(cw - 1);
                    out[i] = plane[y * cw + x].max(1);
                    i += 1;
                }
            }
        }
    }
}

/// BT.601 limited range conversion of one RGB colour.
pub fn rgb_to_yuv(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (
        y.clamp(16, 235) as u8,
        u.clamp(16, 240) as u8,
        v.clamp(16, 240) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BitReader<'a> {
        data: &'a [u8],
        pos: usize,
    }

    impl<'a> BitReader<'a> {
        fn new(data: &'a [u8]) -> Self {
            Self { data, pos: 0 }
        }
        fn bit(&mut self) -> u32 {
            let b = (self.data[self.pos / 8] >> (7 - self.pos % 8)) & 1;
            self.pos += 1;
            b as u32
        }
        fn bits(&mut self, n: u32) -> u32 {
            (0..n).fold(0, |acc, _| (acc << 1) | self.bit())
        }
        fn ue(&mut self) -> u32 {
            let mut zeros = 0;
            while self.bit() == 0 {
                zeros += 1;
            }
            ((1u64 << zeros) - 1 + self.bits(zeros) as u64) as u32
        }
        fn se(&mut self) -> i32 {
            let k = self.ue() as i64;
            if k % 2 == 1 {
                ((k + 1) / 2) as i32
            } else {
                (-(k / 2)) as i32
            }
        }
    }

    fn unescape(nal: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(nal.len());
        let mut zeros = 0;
        for &b in nal {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            out.push(b);
        }
        out
    }

    fn test_frame(w: usize, h: usize, t: u8) -> I420 {
        let mut f = I420::new(w, h);
        for y in 0..h {
            for x in 0..w {
                f.y[y * w + x] = 16 + ((x + y + t as usize) % 200) as u8;
            }
        }
        for (i, s) in f.u.iter_mut().enumerate() {
            *s = 16 + (i % 224) as u8;
        }
        f
    }

    #[test]
    fn exp_golomb() {
        let mut w = BitWriter::new();
        for v in [0u32, 1, 2, 3, 7, 8, 255, 4096, 100_000] {
            w.ue(v);
        }
        for v in [0i32, 1, -1, 2, -2, 26, -26] {
            w.se(v);
        }
        w.trailing_bits();
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        for v in [0u32, 1, 2, 3, 7, 8, 255, 4096, 100_000] {
            assert_eq!(r.ue(), v);
        }
        for v in [0i32, 1, -1, 2, -2, 26, -26] {
            assert_eq!(r.se(), v);
        }
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(1);
        w.ue(2);
        w.ue(3);
        assert_eq!(w.len_bits(), 1 + 3 + 3 + 5);
        assert_eq!(w.finish(), vec![0b1010_0110, 0b0100_0000]);
    }

    #[test]
    fn emulation_prevention() {
        let mut out = Vec::new();
        write_nal(
            &mut out,
            0x65,
            &[0, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0x80],
        );
        assert_eq!(
            out,
            vec![
                0, 0, 0, 1, 0x65, 0, 0, 3, 0, 0, 3, 0, 1, 0, 0, 3, 2, 0, 0, 3, 3, 0, 0, 4, 0x80
            ]
        );
        let nals = split_nals(&out);
        assert_eq!(nals.len(), 1);
        assert_eq!(
            unescape(&nals[0][1..]),
            vec![0, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0x80]
        );
    }

    #[test]
    fn sps_fields() {
        let enc = H264TestEncoder::new(1920, 1080);
        assert_eq!(enc.codec_string(), "avc1.42C02A");
        let sps = enc.sps();
        let mut r = BitReader::new(&sps);
        assert_eq!(r.bits(8), 66);
        assert_eq!(r.bits(8), 0xC0);
        assert_eq!(r.bits(8), 42);
        assert_eq!(r.ue(), 0);
        assert_eq!(r.ue(), LOG2_MAX_FRAME_NUM - 4);
        assert_eq!(r.ue(), 2);
        assert_eq!(r.ue(), 1);
        assert_eq!(r.bit(), 0);
        assert_eq!(r.ue(), 119);
        assert_eq!(r.ue(), 67);
        assert_eq!(r.bit(), 1);
        assert_eq!(r.bit(), 1);
        assert_eq!(r.bit(), 1);
        assert_eq!((r.ue(), r.ue(), r.ue(), r.ue()), (0, 0, 0, 4));
        assert_eq!(r.bit(), 1);
        let no_crop = H264TestEncoder::new(1280, 800).sps();
        let mut r = BitReader::new(&no_crop);
        r.bits(24);
        for _ in 0..4 {
            r.ue();
        }
        r.bit();
        assert_eq!((r.ue(), r.ue()), (79, 49));
        r.bits(2);
        assert_eq!(r.bit(), 0);
    }

    #[test]
    fn key_frame_structure() {
        let mut enc = H264TestEncoder::new(64, 40);
        let f = test_frame(64, 40, 0);
        let out = enc.encode(&f, false).expect("first frame");
        assert!(out.key);
        assert_eq!(&out.data[..4], &[0, 0, 0, 1]);
        let nals = split_nals(&out.data);
        let types: Vec<u8> = nals.iter().map(|n| n[0] & 0x1f).collect();
        assert_eq!(types, vec![7, 8, 5]);
        assert_eq!(nals[2][0] >> 5, 3);
        let slice = unescape(&nals[2][1..]);
        let mut r = BitReader::new(&slice);
        assert_eq!(r.ue(), 0);
        assert_eq!(r.ue(), 7);
        assert_eq!(r.ue(), 0);
        assert_eq!(r.bits(LOG2_MAX_FRAME_NUM), 0);
        assert_eq!(r.ue(), 0);
        assert_eq!((r.bit(), r.bit()), (0, 0));
        assert_eq!(r.se(), 0);
        assert_eq!(r.ue(), 1);
        assert_eq!(r.ue(), 25);
        while !r.pos.is_multiple_of(8) {
            assert_eq!(r.bit(), 0);
        }
        let first = r.pos / 8;
        assert_eq!(&slice[first..first + 16], &f.y[..16]);
        let mbs = 4 * 3;
        assert!(slice.len() >= mbs * 384);
        assert_eq!(*slice.last().unwrap(), 0x80);
    }

    #[test]
    fn p_frames_skip_unchanged() {
        let mut enc = H264TestEncoder::new(64, 48);
        let mut f = test_frame(64, 48, 0);
        enc.encode(&f, false).unwrap();
        assert!(enc.encode(&f, false).is_none());
        f.y[20 * 64 + 40] = 200;
        let p = enc.encode(&f, false).expect("changed frame");
        assert!(!p.key);
        let nals = split_nals(&p.data);
        assert_eq!(nals.len(), 1);
        assert_eq!(nals[0][0], 0x41);
        let slice = unescape(&nals[0][1..]);
        let mut r = BitReader::new(&slice);
        assert_eq!(r.ue(), 0);
        assert_eq!(r.ue(), 5);
        assert_eq!(r.ue(), 0);
        assert_eq!(r.bits(LOG2_MAX_FRAME_NUM), 1);
        assert_eq!((r.bit(), r.bit(), r.bit()), (0, 0, 0));
        assert_eq!(r.se(), 0);
        assert_eq!(r.ue(), 1);
        assert_eq!(r.ue(), 6);
        assert_eq!(r.ue(), 30);
        while !r.pos.is_multiple_of(8) {
            assert_eq!(r.bit(), 0);
        }
        r.pos += 384 * 8;
        assert_eq!(r.ue(), 5);
        assert_eq!(r.bit(), 1);
        let forced = enc.encode(&f, true).unwrap();
        assert!(forced.key);
        let types: Vec<u8> = split_nals(&forced.data)
            .iter()
            .map(|n| n[0] & 0x1f)
            .collect();
        assert_eq!(types, vec![7, 8, 5]);
    }

    #[test]
    fn no_zero_pcm_samples_and_no_start_code_emulation() {
        let mut enc = H264TestEncoder::new(32, 32);
        let mut f = I420::new(32, 32);
        f.y.fill(0);
        f.u.fill(0);
        f.v.fill(0);
        let out = enc.encode(&f, true).unwrap();
        assert_eq!(split_nals(&out.data).len(), 3);
    }

    fn ffmpeg_available() -> bool {
        std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn roundtrip_with_ffmpeg(width: usize, height: usize, frames: usize, key_at: usize) {
        use crate::mock::scene::{Dot, Scene, SceneInput};
        let dir =
            std::env::temp_dir().join(format!("rc-h264-{}-{width}x{height}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut scene = Scene::new(width, height);
        let mut enc = H264TestEncoder::new(width, height);
        let mut stream = Vec::new();
        let mut expected = Vec::new();
        let mut dots = Vec::new();
        for i in 0..frames {
            if i % 5 == 3 {
                dots.push(Dot {
                    x: (i as f64 * 0.07) % 1.0,
                    y: 0.4,
                    color: i as u8,
                });
            }
            let input = SceneInput {
                t: i as f64 / 30.0,
                clock: (9, 41, (i / 10) as u32 % 60),
                dots: &dots,
                typed: i / 3,
            };
            let frame = scene.render(&input);
            if let Some(out) = enc.encode(frame, i == key_at) {
                assert_eq!(out.key, i == 0 || i == key_at);
                stream.extend_from_slice(&out.data);
                expected.extend_from_slice(&frame.y);
                expected.extend_from_slice(&frame.u);
                expected.extend_from_slice(&frame.v);
            }
            if i == frames / 2 {
                assert!(enc.encode(scene.frame(), false).is_none());
            }
        }
        let input = dir.join("stream.h264");
        let output = dir.join("decoded.yuv");
        std::fs::write(&input, &stream).unwrap();
        let run = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(&input)
            .args([
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&output)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            run.status.success() && stderr.trim().is_empty(),
            "ffmpeg: {stderr}"
        );
        let decoded = std::fs::read(&output).unwrap();
        assert_eq!(decoded.len(), expected.len());
        assert!(
            decoded == expected,
            "decoded pictures differ from the input"
        );
        let _ = std::fs::remove_file(&output);
        eprintln!("stream kept at {}", input.display());
    }

    #[test]
    fn ffmpeg_decodes_bit_exact() {
        if !ffmpeg_available() {
            eprintln!("ffmpeg not found, skipping");
            return;
        }
        roundtrip_with_ffmpeg(1920, 1080, 14, 7);
        roundtrip_with_ffmpeg(642, 362, 40, 25);
    }
}
