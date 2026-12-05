//! Framing of packets on a session's video channel (little endian, see docs/APP_API.md).

use crate::h264::I420;

pub const FLAG_KEY: u8 = 1;
pub const FLAG_I420: u8 = 2;
pub const HEADER_LEN: usize = 16;

/// `[u32 seq][u8 flags][0 0 0][u64 ts_us][H.264 Annex B]`
pub fn h264_packet(seq: u32, key: bool, ts_us: u64, annexb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + annexb.len());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&[if key { FLAG_KEY } else { 0 }, 0, 0, 0]);
    out.extend_from_slice(&ts_us.to_le_bytes());
    out.extend_from_slice(annexb);
    out
}

/// `[u32 seq][u8 flags][0 0 0][u64 ts_us][u32 width][u32 height][Y][U][V]`
pub fn i420_packet(seq: u32, ts_us: u64, frame: &I420) -> Vec<u8> {
    let mut out =
        Vec::with_capacity(HEADER_LEN + 8 + frame.y.len() + frame.u.len() + frame.v.len());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&[FLAG_I420, 0, 0, 0]);
    out.extend_from_slice(&ts_us.to_le_bytes());
    out.extend_from_slice(&(frame.width as u32).to_le_bytes());
    out.extend_from_slice(&(frame.height as u32).to_le_bytes());
    out.extend_from_slice(&frame.y);
    out.extend_from_slice(&frame.u);
    out.extend_from_slice(&frame.v);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h264_header_layout() {
        let p = h264_packet(
            0x0102_0304,
            true,
            0x1122_3344_5566_7788,
            &[0, 0, 0, 1, 0x67],
        );
        assert_eq!(&p[0..4], &[4, 3, 2, 1]);
        assert_eq!(&p[4..8], &[1, 0, 0, 0]);
        assert_eq!(&p[8..16], &[0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
        assert_eq!(&p[16..], &[0, 0, 0, 1, 0x67]);
        assert_eq!(h264_packet(7, false, 0, &[])[4], 0);
    }

    #[test]
    fn i420_header_layout() {
        let f = I420::new(4, 2);
        let p = i420_packet(9, 1000, &f);
        assert_eq!(&p[0..4], &[9, 0, 0, 0]);
        assert_eq!(p[4], FLAG_I420);
        assert_eq!(&p[5..8], &[0, 0, 0]);
        assert_eq!(u64::from_le_bytes(p[8..16].try_into().unwrap()), 1000);
        assert_eq!(u32::from_le_bytes(p[16..20].try_into().unwrap()), 4);
        assert_eq!(u32::from_le_bytes(p[20..24].try_into().unwrap()), 2);
        assert_eq!(p.len(), 24 + 8 + 2 + 2);
    }
}
