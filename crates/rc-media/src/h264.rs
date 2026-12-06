//! Small H.264 bitstream helpers: Annex B splitting, AVCC -> Annex B, SPS fields.

const START: [u8; 4] = [0, 0, 0, 1];

/// The frame rate to tell an encoder for a `width` x `height` picture: at most `fps`, and low enough that the level
/// it derives stays at 5.2 or below (2,073,600 macroblocks per second). OpenH264 and many hardware decoders refuse
/// level 6 streams, which encoders signal for 1920 x 1246 at 240 fps; the real frame rate may still be higher.
pub fn level_fps(width: u32, height: u32, fps: u32) -> u32 {
    const MAX_MBPS: u64 = 2_073_600;
    let mbs = (width.div_ceil(16) as u64 * height.div_ceil(16) as u64).max(1);
    (MAX_MBPS / mbs).clamp(1, fps.max(1) as u64) as u32
}

/// NAL units of an Annex B buffer (without start codes).
pub fn nal_units(annex_b: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 2 < annex_b.len() {
        if annex_b[i] == 0 && annex_b[i + 1] == 0 && annex_b[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .map(|&s| {
            let mut e = s - 3;
            while e > 0 && annex_b[e - 1] == 0 {
                e -= 1;
            }
            e
        })
        .chain(std::iter::once(annex_b.len()))
        .collect();
    starts.into_iter().zip(ends).filter(|(s, e)| s < e).map(move |(s, e)| &annex_b[s..e])
}

/// NAL unit types of an Annex B buffer, in order.
pub fn nal_types(annex_b: &[u8]) -> Vec<u8> {
    nal_units(annex_b).map(|n| n[0] & 0x1f).collect()
}

/// The first NAL unit of type `nal_type`.
pub fn find_nal(annex_b: &[u8], nal_type: u8) -> Option<&[u8]> {
    nal_units(annex_b).find(|n| n[0] & 0x1f == nal_type)
}

/// Appends one NAL unit with a 4 byte start code.
pub fn push_nal(out: &mut Vec<u8>, nal: &[u8]) {
    out.extend_from_slice(&START);
    out.extend_from_slice(nal);
}

/// Converts length-prefixed NAL units (AVCC / MP4 style) to Annex B.
pub fn avcc_to_annex_b(avcc: &[u8], len_size: usize, out: &mut Vec<u8>) -> Result<(), &'static str> {
    if !(1..=4).contains(&len_size) {
        return Err("bad NAL length size");
    }
    let mut i = 0;
    while i < avcc.len() {
        if i + len_size > avcc.len() {
            return Err("truncated NAL length");
        }
        let len = avcc[i..i + len_size].iter().fold(0usize, |a, &b| (a << 8) | b as usize);
        i += len_size;
        if len == 0 || i + len > avcc.len() {
            return Err("bad NAL length");
        }
        push_nal(out, &avcc[i..i + len]);
        i += len;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorInfo {
    pub full_range: bool,
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpsInfo {
    pub profile_idc: u8,
    pub constraints: u8,
    pub level_idc: u8,
    pub width: u32,
    pub height: u32,
    pub color: Option<ColorInfo>,
    /// `max_num_reorder_frames` from the VUI bitstream restriction, when present.
    pub max_reorder: Option<u32>,
}

struct Bits {
    data: Vec<u8>,
    pos: usize,
}

impl Bits {
    fn new(nal: &[u8]) -> Self {
        let mut data = Vec::with_capacity(nal.len());
        let mut zeros = 0;
        for &b in nal {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            data.push(b);
        }
        Self { data, pos: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(b as u32)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0, |a, _| Some((a << 1) | self.bit()?))
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u64 << zeros) as u32 - 1 + self.bits(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let v = self.ue()? as i64;
        Some(if v % 2 == 1 { ((v + 1) / 2) as i32 } else { -(v / 2) as i32 })
    }
}

/// Whether a PPS NAL unit (with its header byte) selects CABAC (`entropy_coding_mode_flag`).
pub fn pps_cabac(nal: &[u8]) -> Option<bool> {
    if nal.first()? & 0x1f != 8 {
        return None;
    }
    let mut r = Bits::new(&nal[1..]);
    r.ue()?;
    r.ue()?;
    Some(r.bit()? == 1)
}

/// Parses the fields of an SPS NAL unit (with its header byte) that matter to us.
pub fn parse_sps(nal: &[u8]) -> Option<SpsInfo> {
    if nal.first()? & 0x1f != 7 {
        return None;
    }
    let mut r = Bits::new(&nal[1..]);
    let profile_idc = r.bits(8)? as u8;
    let constraints = r.bits(8)? as u8;
    let level_idc = r.bits(8)? as u8;
    r.ue()?;
    let mut chroma_format_idc = 1;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile_idc) {
        chroma_format_idc = r.ue()?;
        if chroma_format_idc == 3 {
            r.bit()?;
        }
        r.ue()?;
        r.ue()?;
        r.bit()?;
        if r.bit()? == 1 {
            for i in 0..if chroma_format_idc == 3 { 12 } else { 8 } {
                if r.bit()? == 1 {
                    let size = if i < 6 { 16 } else { 64 };
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..size {
                        if next != 0 {
                            next = (last + r.se()? + 256) % 256;
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.bit()?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()? {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?;
    r.bit()?;
    let w_mbs = r.ue()? + 1;
    let h_units = r.ue()? + 1;
    let frame_mbs_only = r.bit()?;
    if frame_mbs_only == 0 {
        r.bit()?;
    }
    r.bit()?;
    let (mut cl, mut cr, mut ct, mut cb) = (0, 0, 0, 0);
    if r.bit()? == 1 {
        cl = r.ue()?;
        cr = r.ue()?;
        ct = r.ue()?;
        cb = r.ue()?;
    }
    let (sub_w, sub_h) = match chroma_format_idc {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let crop_y = sub_h * (2 - frame_mbs_only);
    let width = w_mbs * 16 - sub_w * (cl + cr);
    let height = h_units * 16 * (2 - frame_mbs_only) - crop_y * (ct + cb);
    let mut info = SpsInfo { profile_idc, constraints, level_idc, width, height, color: None, max_reorder: None };
    if r.bit()? == 0 {
        return Some(info);
    }
    if r.bit()? == 1 && r.bits(8)? == 255 {
        r.bits(32)?;
    }
    if r.bit()? == 1 {
        r.bit()?;
    }
    if r.bit()? == 1 {
        r.bits(3)?;
        let full_range = r.bit()? == 1;
        let (mut primaries, mut transfer, mut matrix) = (2, 2, 2);
        if r.bit()? == 1 {
            primaries = r.bits(8)? as u8;
            transfer = r.bits(8)? as u8;
            matrix = r.bits(8)? as u8;
        }
        info.color = Some(ColorInfo { full_range, primaries, transfer, matrix });
    }
    let Some(chroma_loc) = r.bit() else {
        return Some(info);
    };
    if chroma_loc == 1 {
        r.ue()?;
        r.ue()?;
    }
    if r.bit()? == 1 {
        r.bits(32)?;
        r.bits(32)?;
        r.bit()?;
    }
    let mut hrd = false;
    for _ in 0..2 {
        if r.bit()? == 1 {
            hrd = true;
            let count = r.ue()? + 1;
            r.bits(8)?;
            for _ in 0..count {
                r.ue()?;
                r.ue()?;
                r.bit()?;
            }
            r.bits(20)?;
        }
    }
    if hrd {
        r.bit()?;
    }
    r.bit()?;
    if r.bit()? == 1 {
        r.bit()?;
        for _ in 0..4 {
            r.ue()?;
        }
        info.max_reorder = Some(r.ue()?);
    }
    Some(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_fps_stays_within_level_5_2() {
        assert_eq!(level_fps(1920, 1246, 120), 120);
        assert_eq!(level_fps(1920, 1080, 240), 240);
        assert_eq!(level_fps(1920, 1246, 240), 221);
        assert_eq!(level_fps(3840, 2160, 120), 64);
        assert_eq!(level_fps(16, 16, 0), 1);
    }

    #[test]
    fn split_and_convert() {
        let avcc = [0, 0, 0, 2, 0x67, 0xAA, 0, 0, 0, 1, 0x68, 0, 0, 0, 3, 0x65, 0, 0];
        let mut out = Vec::new();
        avcc_to_annex_b(&avcc, 4, &mut out).unwrap();
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0xAA, 0, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 0, 0]);
        assert_eq!(nal_types(&out), vec![7, 8, 5]);
        assert_eq!(find_nal(&out, 8), Some(&[0x68][..]));
        // pps_id 0, sps_id 0, then entropy_coding_mode_flag
        assert_eq!(pps_cabac(&[0x68, 0b1110_0000]), Some(true));
        assert_eq!(pps_cabac(&[0x68, 0b1100_0000]), Some(false));
        assert_eq!(pps_cabac(&[0x67, 0b1110_0000]), None);
        assert!(avcc_to_annex_b(&[0, 0, 0, 9, 1], 4, &mut out).is_err());
        let three = [0, 0, 1, 0x41, 7, 0, 0, 1, 0x41, 8];
        assert_eq!(nal_units(&three).collect::<Vec<_>>(), vec![&[0x41, 7][..], &[0x41, 8][..]]);
    }

    #[test]
    fn parses_known_sps() {
        // 1280x720 baseline SPS from x264 without VUI
        let sps = [
            0x67, 0x42, 0xc0, 0x1f, 0xda, 0x01, 0x40, 0x16, 0xec, 0x04, 0x40, 0x00, 0x00, 0x03, 0x00, 0x40, 0x00, 0x00,
            0x0f, 0x03, 0xc6, 0x0c, 0xa8,
        ];
        let info = parse_sps(&sps).unwrap();
        assert_eq!((info.profile_idc, info.level_idc), (66, 31));
        assert_eq!((info.width, info.height), (1280, 720));
    }
}
