//! Buffers on the viewer's video channel (docs/APP_API.md, "Video channel"), little endian:
//!
//! ```text
//! webcodecs: [u32 seq][u8 flags: bit0 = key][3 x u8 0][u64 ts_us][H.264 Annex B ...]
//! native:    [u32 seq][u8 flags: bit1 = i420 (bit0 = key)][3 x u8 0][u64 ts_us][u32 width][u32 height][Y][U][V]
//! audio:     [u32 seq][u8 flags: bit2 = opus][3 x u8 0][u64 ts_us][one Opus packet, 20 ms, 48 kHz]
//! ```

pub const FLAG_KEY: u8 = 1;
pub const FLAG_I420: u8 = 2;
pub const FLAG_OPUS: u8 = 4;
pub const WEBCODECS_HEADER: usize = 16;
pub const NATIVE_HEADER: usize = 24;

pub fn webcodecs_packet(seq: u32, key: bool, ts_us: u64, annex_b: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(WEBCODECS_HEADER + annex_b.len());
    b.extend_from_slice(&seq.to_le_bytes());
    b.push(if key { FLAG_KEY } else { 0 });
    b.extend_from_slice(&[0, 0, 0]);
    b.extend_from_slice(&ts_us.to_le_bytes());
    b.extend_from_slice(annex_b);
    b
}

pub fn native_packet(
    seq: u32,
    key: bool,
    ts_us: u64,
    width: u32,
    height: u32,
    i420: &[u8],
) -> Vec<u8> {
    let mut b = Vec::with_capacity(NATIVE_HEADER + i420.len());
    b.extend_from_slice(&seq.to_le_bytes());
    b.push(FLAG_I420 | if key { FLAG_KEY } else { 0 });
    b.extend_from_slice(&[0, 0, 0]);
    b.extend_from_slice(&ts_us.to_le_bytes());
    b.extend_from_slice(&width.to_le_bytes());
    b.extend_from_slice(&height.to_le_bytes());
    b.extend_from_slice(i420);
    b
}

/// One Opus packet for the video channel (audio has its own sequence numbers).
pub fn audio_packet(seq: u32, ts_us: u64, opus: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(WEBCODECS_HEADER + opus.len());
    b.extend_from_slice(&seq.to_le_bytes());
    b.push(FLAG_OPUS);
    b.extend_from_slice(&[0, 0, 0]);
    b.extend_from_slice(&ts_us.to_le_bytes());
    b.extend_from_slice(opus);
    b
}

/// Parsed header of a video channel buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoHeader {
    pub seq: u32,
    pub key: bool,
    pub i420: bool,
    /// An Opus audio packet, not video.
    pub audio: bool,
    pub ts_us: u64,
    /// Only for I420 buffers.
    pub size: Option<(u32, u32)>,
    pub payload_offset: usize,
}

pub fn parse_header(b: &[u8]) -> Option<VideoHeader> {
    if b.len() < WEBCODECS_HEADER {
        return None;
    }
    let seq = u32::from_le_bytes(b[0..4].try_into().ok()?);
    let flags = b[4];
    let ts_us = u64::from_le_bytes(b[8..16].try_into().ok()?);
    let i420 = flags & FLAG_I420 != 0;
    let (size, payload_offset) = if i420 {
        if b.len() < NATIVE_HEADER {
            return None;
        }
        let w = u32::from_le_bytes(b[16..20].try_into().ok()?);
        let h = u32::from_le_bytes(b[20..24].try_into().ok()?);
        (Some((w, h)), NATIVE_HEADER)
    } else {
        (None, WEBCODECS_HEADER)
    };
    Some(VideoHeader {
        seq,
        key: flags & FLAG_KEY != 0,
        i420,
        audio: flags & FLAG_OPUS != 0,
        ts_us,
        size,
        payload_offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        let b = webcodecs_packet(0x01020304, true, 0x1122334455667788, &[0, 0, 0, 1, 0x65]);
        assert_eq!(
            &b[..16],
            &[
                4, 3, 2, 1, 1, 0, 0, 0, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11
            ]
        );
        assert_eq!(&b[16..], &[0, 0, 0, 1, 0x65]);
        let h = parse_header(&b).unwrap();
        assert_eq!(
            (h.seq, h.key, h.i420, h.ts_us, h.payload_offset),
            (0x01020304, true, false, 0x1122334455667788, 16)
        );

        let n = native_packet(7, false, 9, 4, 2, &[1u8; 12]);
        assert_eq!(n[4], FLAG_I420);
        assert_eq!(&n[16..24], &[4, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(n.len(), 24 + 12);
        let h = parse_header(&n).unwrap();
        assert_eq!(h.size, Some((4, 2)));
        assert!(parse_header(&n[..20]).is_none());

        let a = audio_packet(3, 20_000, &[9, 9]);
        let h = parse_header(&a).unwrap();
        assert!(h.audio && !h.i420 && !h.key);
        assert_eq!(
            (h.seq, h.ts_us, &a[h.payload_offset..]),
            (3, 20_000, &[9u8, 9][..])
        );
    }
}
