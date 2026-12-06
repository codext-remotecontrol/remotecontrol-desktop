//! Minimal MP4 (ISO BMFF) writer for one H.264 video track, plus a reader for its structure (tests, tools).
//!
//! Layout: `ftyp`, `free` + `mdat` (samples in arrival order, NAL units with 4 byte lengths), `moov` written by
//! [`Mp4Writer::finish`]. Parameter sets live in `avcC`; one chunk per sample; `stco`, or `co64` past 4 GiB.

use std::io::{self, Seek, SeekFrom, Write};

use rc_media::h264;

/// Media timescale of the video track (90 kHz, as in MPEG systems).
pub const TIMESCALE: u32 = 90_000;
const MOVIE_TIMESCALE: u32 = 1_000;
/// Seconds from 1904-01-01 (MP4 epoch) to 1970-01-01.
const MP4_EPOCH_OFFSET: u64 = 2_082_844_800;

/// Parameter sets and picture size of an H.264 stream; one per file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvcConfig {
    pub sps: Vec<u8>,
    pub pps: Vec<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

impl AvcConfig {
    /// The parameter sets in an Annex B access unit (first SPS, every PPS); `None` without both.
    pub fn from_annex_b(annex_b: &[u8]) -> Option<Self> {
        let mut sps = None;
        let mut pps: Vec<Vec<u8>> = Vec::new();
        for nal in h264::nal_units(annex_b) {
            match nal[0] & 0x1f {
                7 if sps.is_none() => sps = Some(nal.to_vec()),
                8 if !pps.iter().any(|p| p == nal) => pps.push(nal.to_vec()),
                _ => {}
            }
        }
        let sps = sps.filter(|s| s.len() >= 4)?;
        let info = h264::parse_sps(&sps)?;
        if pps.is_empty() || info.width == 0 || info.height == 0 {
            return None;
        }
        Some(Self {
            sps,
            pps,
            width: info.width,
            height: info.height,
        })
    }

    /// `AVCDecoderConfigurationRecord` (ISO/IEC 14496-15).
    fn record(&self) -> Vec<u8> {
        let mut b = vec![1, self.sps[1], self.sps[2], self.sps[3], 0xff, 0xe1];
        b.u16(self.sps.len() as u16);
        b.extend_from_slice(&self.sps);
        b.push(self.pps.len().min(31) as u8);
        for p in self.pps.iter().take(31) {
            b.u16(p.len() as u16);
            b.extend_from_slice(p);
        }
        if matches!(self.sps[1], 100 | 110 | 122 | 144) {
            let (chroma, luma_depth, chroma_depth) =
                high_profile_fields(&self.sps).unwrap_or((1, 0, 0));
            b.extend_from_slice(&[
                0xfc | (chroma & 3),
                0xf8 | (luma_depth & 7),
                0xf8 | (chroma_depth & 7),
                0,
            ]);
        }
        b
    }
}

/// `chroma_format_idc`, `bit_depth_luma_minus8`, `bit_depth_chroma_minus8` of a High profile SPS.
fn high_profile_fields(sps: &[u8]) -> Option<(u8, u8, u8)> {
    let mut r = Bits::new(sps.get(4..)?);
    r.ue()?;
    let chroma = r.ue()?;
    if chroma == 3 {
        r.bit()?;
    }
    Some((chroma as u8, r.ue()? as u8, r.ue()? as u8))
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
        let shift = 7 - self.pos % 8;
        self.pos += 1;
        Some(((byte >> shift) & 1) as u32)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let mut v = 0u64;
        for _ in 0..zeros {
            v = (v << 1) | self.bit()? as u64;
        }
        Some(((1u64 << zeros) - 1 + v) as u32)
    }
}

trait Put {
    fn u16(&mut self, v: u16);
    fn u32(&mut self, v: u32);
    fn u64(&mut self, v: u64);
    fn boxed(&mut self, kind: &[u8; 4], body: impl FnOnce(&mut Vec<u8>));
    fn full(&mut self, kind: &[u8; 4], version: u8, flags: u32, body: impl FnOnce(&mut Vec<u8>));
}

impl Put for Vec<u8> {
    fn u16(&mut self, v: u16) {
        self.extend_from_slice(&v.to_be_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.extend_from_slice(&v.to_be_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.extend_from_slice(&v.to_be_bytes());
    }

    fn boxed(&mut self, kind: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
        let start = self.len();
        self.extend_from_slice(&[0; 4]);
        self.extend_from_slice(kind);
        body(self);
        let size = (self.len() - start) as u32;
        self[start..start + 4].copy_from_slice(&size.to_be_bytes());
    }

    fn full(&mut self, kind: &[u8; 4], version: u8, flags: u32, body: impl FnOnce(&mut Vec<u8>)) {
        self.boxed(kind, |b| {
            b.u32(((version as u32) << 24) | (flags & 0xff_ffff));
            body(b);
        })
    }
}

const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

struct Sample {
    offset: u64,
    size: u32,
    ticks: u64,
    key: bool,
}

/// A finished file.
pub struct Finished<W> {
    pub out: W,
    /// File size in bytes.
    pub size: u64,
    pub duration_us: u64,
}

/// Writes one H.264 track. Samples go to the file as they come; the index is kept in memory (about 17 bytes per
/// frame) until [`Mp4Writer::finish`].
pub struct Mp4Writer<W: Write + Seek> {
    out: W,
    config: AvcConfig,
    mdat_at: u64,
    pos: u64,
    base_us: Option<u64>,
    samples: Vec<Sample>,
    created: u64,
}

impl<W: Write + Seek> Mp4Writer<W> {
    pub fn new(mut out: W, config: AvcConfig) -> io::Result<Self> {
        let mut head = Vec::with_capacity(48);
        head.boxed(b"ftyp", |b| {
            b.extend_from_slice(b"isom");
            b.u32(0x200);
            for brand in [b"isom", b"iso2", b"avc1", b"mp41"] {
                b.extend_from_slice(brand);
            }
        });
        let mdat_at = head.len() as u64;
        // `free` + `mdat` header; `finish` turns them into one 64-bit `mdat` header when the data passes 4 GiB.
        head.extend_from_slice(&[0, 0, 0, 8]);
        head.extend_from_slice(b"free");
        head.extend_from_slice(&[0, 0, 0, 0]);
        head.extend_from_slice(b"mdat");
        out.write_all(&head)?;
        let created = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
            + MP4_EPOCH_OFFSET;
        Ok(Self {
            out,
            config,
            mdat_at,
            pos: head.len() as u64,
            base_us: None,
            samples: Vec::new(),
            created,
        })
    }

    pub fn config(&self) -> &AvcConfig {
        &self.config
    }

    /// Bytes written so far.
    pub fn size(&self) -> u64 {
        self.pos
    }

    pub fn frames(&self) -> usize {
        self.samples.len()
    }

    /// Time from the first to the last frame.
    pub fn duration_us(&self) -> u64 {
        self.samples.last().map_or(0, |s| ticks_to_us(s.ticks))
    }

    /// Appends one access unit (Annex B). `time_us` is its presentation time; the first frame starts the file at 0
    /// and must be a key frame. SPS / PPS that are in `avcC` and access unit delimiters are left out.
    pub fn write_frame(&mut self, time_us: u64, key: bool, annex_b: &[u8]) -> io::Result<()> {
        if self.samples.is_empty() && !key {
            return Ok(());
        }
        let mut sample = Vec::with_capacity(annex_b.len() + 16);
        for nal in h264::nal_units(annex_b) {
            let in_config = match nal[0] & 0x1f {
                7 => nal == self.config.sps.as_slice(),
                8 => self.config.pps.iter().any(|p| p == nal),
                9 => true,
                _ => false,
            };
            if !in_config {
                sample.u32(nal.len() as u32);
                sample.extend_from_slice(nal);
            }
        }
        if sample.is_empty() {
            return Ok(());
        }
        let base = *self.base_us.get_or_insert(time_us);
        let mut ticks = us_to_ticks(time_us.saturating_sub(base));
        if let Some(last) = self.samples.last() {
            ticks = ticks.max(last.ticks + 1);
        }
        self.out.write_all(&sample)?;
        self.samples.push(Sample {
            offset: self.pos,
            size: sample.len() as u32,
            ticks,
            key,
        });
        self.pos += sample.len() as u64;
        Ok(())
    }

    /// Completes the file: `mdat` size and the index (`moov`). The last frame lasts until `end_us`.
    pub fn finish(mut self, end_us: u64) -> io::Result<Finished<W>> {
        let base = self.base_us.unwrap_or(0);
        let last = self.samples.last().map_or(0, |s| s.ticks);
        let end = us_to_ticks(end_us.saturating_sub(base)).max(last + 1);
        let moov = self.moov(end);
        self.out.write_all(&moov)?;
        let payload = self.pos - (self.mdat_at + 16);
        if payload + 8 <= u32::MAX as u64 {
            self.out.seek(SeekFrom::Start(self.mdat_at + 8))?;
            self.out.write_all(&((payload + 8) as u32).to_be_bytes())?;
        } else {
            let mut h = Vec::with_capacity(16);
            h.u32(1);
            h.extend_from_slice(b"mdat");
            h.u64(payload + 16);
            self.out.seek(SeekFrom::Start(self.mdat_at))?;
            self.out.write_all(&h)?;
        }
        self.out.seek(SeekFrom::End(0))?;
        self.out.flush()?;
        Ok(Finished {
            out: self.out,
            size: self.pos + moov.len() as u64,
            duration_us: ticks_to_us(end),
        })
    }

    fn moov(&self, end: u64) -> Vec<u8> {
        let movie = end.div_ceil((TIMESCALE / MOVIE_TIMESCALE) as u64);
        let v1 = end > u32::MAX as u64;
        let (w, h) = (self.config.width, self.config.height);
        let created = self.created;
        let mut b = Vec::with_capacity(64 * 1024 + self.samples.len() * 20);
        b.boxed(b"moov", |b| {
            b.full(b"mvhd", v1 as u8, 0, |b| {
                times(b, v1, created, MOVIE_TIMESCALE, None, movie);
                b.u32(0x0001_0000);
                b.u16(0x0100);
                b.extend_from_slice(&[0; 10]);
                MATRIX.iter().for_each(|&m| b.u32(m));
                b.extend_from_slice(&[0; 24]);
                b.u32(2);
            });
            b.boxed(b"trak", |b| {
                b.full(b"tkhd", v1 as u8, 3, |b| {
                    times(b, v1, created, 0, Some(1), movie);
                    b.extend_from_slice(&[0; 8]);
                    b.u16(0);
                    b.u16(0);
                    b.u16(0);
                    b.u16(0);
                    MATRIX.iter().for_each(|&m| b.u32(m));
                    b.u32(w << 16);
                    b.u32(h << 16);
                });
                b.boxed(b"mdia", |b| {
                    b.full(b"mdhd", v1 as u8, 0, |b| {
                        times(b, v1, created, TIMESCALE, None, end);
                        b.u16(0x55c4);
                        b.u16(0);
                    });
                    b.full(b"hdlr", 0, 0, |b| {
                        b.u32(0);
                        b.extend_from_slice(b"vide");
                        b.extend_from_slice(&[0; 12]);
                        b.extend_from_slice(b"VideoHandler\0");
                    });
                    b.boxed(b"minf", |b| {
                        b.full(b"vmhd", 0, 1, |b| b.extend_from_slice(&[0; 8]));
                        b.boxed(b"dinf", |b| {
                            b.full(b"dref", 0, 0, |b| {
                                b.u32(1);
                                b.full(b"url ", 0, 1, |_| {});
                            })
                        });
                        b.boxed(b"stbl", |b| self.stbl(b, end));
                    });
                });
            });
        });
        b
    }

    fn stbl(&self, b: &mut Vec<u8>, end: u64) {
        let (w, h) = (self.config.width, self.config.height);
        b.full(b"stsd", 0, 0, |b| {
            b.u32(1);
            b.boxed(b"avc1", |b| {
                b.extend_from_slice(&[0; 6]);
                b.u16(1);
                b.extend_from_slice(&[0; 16]);
                b.u16(w.min(u16::MAX as u32) as u16);
                b.u16(h.min(u16::MAX as u32) as u16);
                b.u32(0x0048_0000);
                b.u32(0x0048_0000);
                b.u32(0);
                b.u16(1);
                b.extend_from_slice(&[0; 32]);
                b.u16(0x0018);
                b.u16(0xffff);
                b.boxed(b"avcC", |b| b.extend_from_slice(&self.config.record()));
                b.boxed(b"pasp", |b| {
                    b.u32(1);
                    b.u32(1);
                });
            });
        });
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (i, s) in self.samples.iter().enumerate() {
            let next = self.samples.get(i + 1).map_or(end, |n| n.ticks);
            let d = (next - s.ticks).min(u32::MAX as u64) as u32;
            match runs.last_mut() {
                Some((n, delta)) if *delta == d => *n += 1,
                _ => runs.push((1, d)),
            }
        }
        b.full(b"stts", 0, 0, |b| {
            b.u32(runs.len() as u32);
            for (n, d) in runs {
                b.u32(n);
                b.u32(d);
            }
        });
        let sync: Vec<u32> = (1..)
            .zip(&self.samples)
            .filter(|(_, s)| s.key)
            .map(|(i, _)| i)
            .collect();
        b.full(b"stss", 0, 0, |b| {
            b.u32(sync.len() as u32);
            sync.iter().for_each(|&i| b.u32(i));
        });
        b.full(b"stsc", 0, 0, |b| {
            b.u32(1);
            b.u32(1);
            b.u32(1);
            b.u32(1);
        });
        b.full(b"stsz", 0, 0, |b| {
            b.u32(0);
            b.u32(self.samples.len() as u32);
            self.samples.iter().for_each(|s| b.u32(s.size));
        });
        if self
            .samples
            .last()
            .is_some_and(|s| s.offset > u32::MAX as u64)
        {
            b.full(b"co64", 0, 0, |b| {
                b.u32(self.samples.len() as u32);
                self.samples.iter().for_each(|s| b.u64(s.offset));
            });
        } else {
            b.full(b"stco", 0, 0, |b| {
                b.u32(self.samples.len() as u32);
                self.samples.iter().for_each(|s| b.u32(s.offset as u32));
            });
        }
    }
}

/// Creation / modification time, then the timescale (`mvhd`, `mdhd`) or the track id (`tkhd`), then the duration.
fn times(
    b: &mut Vec<u8>,
    v1: bool,
    created: u64,
    timescale: u32,
    track: Option<u32>,
    duration: u64,
) {
    if v1 {
        b.u64(created);
        b.u64(created);
    } else {
        b.u32(created as u32);
        b.u32(created as u32);
    }
    match track {
        Some(id) => {
            b.u32(id);
            b.u32(0);
        }
        None => b.u32(timescale),
    }
    if v1 {
        b.u64(duration);
    } else {
        b.u32(duration as u32);
    }
}

fn us_to_ticks(us: u64) -> u64 {
    (us as u128 * TIMESCALE as u128 / 1_000_000) as u64
}

fn ticks_to_us(ticks: u64) -> u64 {
    (ticks as u128 * 1_000_000 / TIMESCALE as u128) as u64
}

/// What [`probe`] found in a file.
#[derive(Clone, Debug, Default)]
pub struct Mp4Info {
    /// Top level boxes in file order.
    pub boxes: Vec<String>,
    pub major_brand: String,
    pub compatible_brands: Vec<String>,
    /// `tkhd` size.
    pub width: u32,
    pub height: u32,
    /// `avc1` size.
    pub coded_width: u32,
    pub coded_height: u32,
    pub timescale: u32,
    /// `mdhd` duration in `timescale` units.
    pub duration: u64,
    /// `mvhd` duration in ms.
    pub movie_duration_ms: u64,
    pub sps: Vec<u8>,
    pub pps: Vec<Vec<u8>>,
    pub nal_length_size: usize,
    /// Per sample.
    pub durations: Vec<u32>,
    pub sizes: Vec<u32>,
    pub offsets: Vec<u64>,
    /// 1-based numbers of the sync samples.
    pub sync: Vec<u32>,
}

impl Mp4Info {
    /// Sample `i` as Annex B, with the parameter sets in front of sync samples.
    pub fn annex_b(&self, file: &[u8], i: usize) -> Option<Vec<u8>> {
        let start = *self.offsets.get(i)? as usize;
        let data = file.get(start..start + *self.sizes.get(i)? as usize)?;
        let mut out = Vec::with_capacity(data.len() + 64);
        if self.sync.contains(&(i as u32 + 1)) {
            h264::push_nal(&mut out, &self.sps);
            self.pps.iter().for_each(|p| h264::push_nal(&mut out, p));
        }
        h264::avcc_to_annex_b(data, self.nal_length_size, &mut out).ok()?;
        Some(out)
    }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.b.len())
            .ok_or("truncated box")?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    /// Version, then a 32 or 64 bit value depending on it.
    fn versioned(&mut self, v1: bool) -> Result<u64, String> {
        if v1 {
            self.u64()
        } else {
            self.u32().map(u64::from)
        }
    }
}

/// A box: kind, offset of the payload in the parsed buffer, payload.
type Bx<'a> = ([u8; 4], usize, &'a [u8]);

fn boxes(data: &[u8]) -> Result<Vec<Bx<'_>>, String> {
    let mut out = Vec::new();
    let mut r = Reader::new(data);
    while r.pos < data.len() {
        let start = r.pos;
        let size = r.u32()? as u64;
        let kind: [u8; 4] = r.take(4)?.try_into().unwrap();
        let (size, header) = match size {
            1 => (r.u64()?, 16),
            0 => ((data.len() - start) as u64, 8),
            s => (s, 8),
        };
        if size < header as u64 || start as u64 + size > data.len() as u64 {
            return Err(format!(
                "bad size of box {}",
                String::from_utf8_lossy(&kind)
            ));
        }
        let end = start + size as usize;
        out.push((kind, start + header, &data[start + header..end]));
        r.pos = end;
    }
    Ok(out)
}

fn child<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Result<&'a [u8], String> {
    let mut cur = data;
    for kind in path {
        cur = boxes(cur)?
            .into_iter()
            .find(|(k, _, _)| k == *kind)
            .map(|(_, _, p)| p)
            .ok_or_else(|| format!("no {} box", String::from_utf8_lossy(*kind)))?;
    }
    Ok(cur)
}

/// Reads the structure of a file written by [`Mp4Writer`] (one video track) and checks that every sample lies in
/// `mdat` and consists of complete length-prefixed NAL units.
pub fn probe(file: &[u8]) -> Result<Mp4Info, String> {
    let top = boxes(file)?;
    let mut info = Mp4Info {
        boxes: top
            .iter()
            .map(|(k, _, _)| String::from_utf8_lossy(k).into_owned())
            .collect(),
        ..Default::default()
    };
    let ftyp = child(file, &[b"ftyp"])?;
    let mut r = Reader::new(ftyp);
    info.major_brand = String::from_utf8_lossy(r.take(4)?).into_owned();
    r.u32()?;
    while r.pos < ftyp.len() {
        info.compatible_brands
            .push(String::from_utf8_lossy(r.take(4)?).into_owned());
    }
    let (mdat_start, mdat_len) = top
        .iter()
        .find(|(k, _, _)| k == b"mdat")
        .map(|(_, at, p)| (*at, p.len()))
        .ok_or("no mdat box")?;
    let moov = child(file, &[b"moov"])?;

    let mut r = Reader::new(child(moov, &[b"mvhd"])?);
    let v1 = r.u32()? >> 24 == 1;
    r.versioned(v1)?;
    r.versioned(v1)?;
    let movie_scale = r.u32()?.max(1) as u64;
    info.movie_duration_ms = r.versioned(v1)? * 1000 / movie_scale;

    let trak = child(moov, &[b"trak"])?;
    let tkhd = child(trak, &[b"tkhd"])?;
    let v1 = tkhd.first() == Some(&1);
    let size_at = (if v1 {
        4 + 8 + 8 + 4 + 4 + 8
    } else {
        4 + 4 + 4 + 4 + 4 + 4
    }) + 8
        + 8
        + 36;
    let mut r = Reader::new(tkhd.get(size_at..).ok_or("short tkhd")?);
    info.width = r.u32()? >> 16;
    info.height = r.u32()? >> 16;

    let mut r = Reader::new(child(trak, &[b"mdia", b"mdhd"])?);
    let v1 = r.u32()? >> 24 == 1;
    r.versioned(v1)?;
    r.versioned(v1)?;
    info.timescale = r.u32()?;
    info.duration = r.versioned(v1)?;
    let hdlr = child(trak, &[b"mdia", b"hdlr"])?;
    if hdlr.get(8..12) != Some(b"vide") {
        return Err("not a video track".into());
    }

    let stbl = child(trak, &[b"mdia", b"minf", b"stbl"])?;
    let stsd = child(stbl, &[b"stsd"])?;
    let entries = boxes(stsd.get(8..).ok_or("short stsd")?)?;
    let (kind, _, avc1) = entries.first().ok_or("empty stsd")?;
    if kind != b"avc1" {
        return Err(format!("sample entry {}", String::from_utf8_lossy(kind)));
    }
    let mut r = Reader::new(avc1);
    r.take(24)?;
    info.coded_width = r.u16()? as u32;
    info.coded_height = r.u16()? as u32;
    let avcc = child(avc1.get(78..).ok_or("short avc1")?, &[b"avcC"])?;
    let mut r = Reader::new(avcc);
    r.take(4)?;
    info.nal_length_size = (r.u8()? & 3) as usize + 1;
    for _ in 0..(r.u8()? & 0x1f) {
        let n = r.u16()? as usize;
        let sps = r.take(n)?.to_vec();
        if info.sps.is_empty() {
            info.sps = sps;
        }
    }
    for _ in 0..r.u8()? {
        let n = r.u16()? as usize;
        info.pps.push(r.take(n)?.to_vec());
    }

    let mut r = Reader::new(child(stbl, &[b"stts"])?);
    r.u32()?;
    for _ in 0..r.u32()? {
        let (n, d) = (r.u32()?, r.u32()?);
        info.durations.extend(std::iter::repeat_n(d, n as usize));
    }
    if let Ok(stss) = child(stbl, &[b"stss"]) {
        let mut r = Reader::new(stss);
        r.u32()?;
        for _ in 0..r.u32()? {
            info.sync.push(r.u32()?);
        }
    } else {
        info.sync = (1..=info.durations.len() as u32).collect();
    }
    let mut r = Reader::new(child(stbl, &[b"stsz"])?);
    r.u32()?;
    let fixed = r.u32()?;
    let count = r.u32()? as usize;
    for _ in 0..count {
        info.sizes.push(if fixed > 0 { fixed } else { r.u32()? });
    }
    let chunks: Vec<u64> = if let Ok(stco) = child(stbl, &[b"stco"]) {
        let mut r = Reader::new(stco);
        r.u32()?;
        (0..r.u32()?)
            .map(|_| r.u32().map(u64::from))
            .collect::<Result<_, _>>()?
    } else {
        let mut r = Reader::new(child(stbl, &[b"co64"])?);
        r.u32()?;
        (0..r.u32()?).map(|_| r.u64()).collect::<Result<_, _>>()?
    };
    let mut r = Reader::new(child(stbl, &[b"stsc"])?);
    r.u32()?;
    let stsc: Vec<(u32, u32)> = (0..r.u32()?)
        .map(|_| {
            let first = r.u32()?;
            let per = r.u32()?;
            r.u32()?;
            Ok((first, per))
        })
        .collect::<Result<_, String>>()?;
    let mut sample = 0;
    for (c, &chunk_at) in chunks.iter().enumerate() {
        let per = stsc
            .iter()
            .rev()
            .find(|(first, _)| *first as usize <= c + 1)
            .map_or(0, |(_, p)| *p);
        let mut at = chunk_at;
        for _ in 0..per {
            let Some(&size) = info.sizes.get(sample) else {
                break;
            };
            info.offsets.push(at);
            at += size as u64;
            sample += 1;
        }
    }

    if info.durations.len() != count || info.offsets.len() != count {
        return Err(format!(
            "{count} samples, {} durations, {} offsets",
            info.durations.len(),
            info.offsets.len()
        ));
    }
    let mdat_end = (mdat_start + mdat_len) as u64;
    for (i, (&at, &size)) in info.offsets.iter().zip(&info.sizes).enumerate() {
        if at < mdat_start as u64 || at + size as u64 > mdat_end {
            return Err(format!("sample {i} lies outside mdat"));
        }
        let mut r = Reader::new(&file[at as usize..(at + size as u64) as usize]);
        while r.pos < size as usize {
            let n = match info.nal_length_size {
                4 => r.u32()? as usize,
                2 => r.u16()? as usize,
                _ => r.u8()? as usize,
            };
            if n == 0 {
                return Err(format!("sample {i} has an empty NAL unit"));
            }
            r.take(n)
                .map_err(|_| format!("sample {i} has a truncated NAL unit"))?;
        }
    }
    Ok(info)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;
    use std::time::Instant;

    use rc_media::openh264_codec::{OpenH264Decoder, OpenH264Encoder};
    use rc_media::{EncoderConfig, FrameRef, VideoDecoder, VideoEncoder};

    use super::*;

    /// A screen-like BGRA picture with a block that moves every frame.
    pub(crate) fn pattern(w: u32, h: u32, t: u32) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let (bx, by) = ((t * 9) % (w - 40), (t * 5) % (h - 30));
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let block = x >= bx && x < bx + 40 && y >= by && y < by + 30;
                let px = if block {
                    [40, 60, 230, 255]
                } else {
                    [180, (y * 200 / h) as u8 + 30, (x * 200 / w) as u8 + 30, 255]
                };
                buf[i..i + 4].copy_from_slice(&px);
            }
        }
        buf
    }

    /// Real H.264 from OpenH264: `n` frames, key frames at `keys`.
    pub(crate) fn encode(w: u32, h: u32, n: u32, keys: &[u32]) -> Vec<(bool, Vec<u8>)> {
        let cfg = EncoderConfig {
            width: w,
            height: h,
            fps: 30,
            bitrate_bps: 2_000_000,
            hardware: false,
        };
        let mut enc = OpenH264Encoder::new(&cfg).unwrap();
        (0..n)
            .map(|t| {
                let src = pattern(w, h, t);
                let frame = FrameRef {
                    width: w,
                    height: h,
                    stride: w as usize * 4,
                    bgra: &src,
                    captured_at: Instant::now(),
                };
                let out = enc
                    .encode(&frame, keys.contains(&t))
                    .unwrap()
                    .expect("no skipped frames");
                (out.key, out.data)
            })
            .collect()
    }

    fn mux(frames: &[(bool, Vec<u8>)], times: &[u64], end_us: u64) -> Vec<u8> {
        let config = AvcConfig::from_annex_b(&frames[0].1).unwrap();
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), config).unwrap();
        for ((key, data), &t) in frames.iter().zip(times) {
            w.write_frame(t, *key, data).unwrap();
        }
        w.finish(end_us).unwrap().out.into_inner()
    }

    #[test]
    fn muxes_real_h264() {
        let (w, h) = (320, 240);
        let frames = encode(w, h, 30, &[0, 15]);
        assert_eq!(frames.iter().filter(|f| f.0).count(), 2);
        // 30 fps capture times with jitter, starting at an arbitrary host time.
        let times: Vec<u64> = (0..30u64)
            .map(|i| 5_000_000 + i * 33_333 + (i % 3) * 500)
            .collect();
        let end = times[29] + 33_333;
        let file = mux(&frames, &times, end);

        let info = probe(&file).unwrap();
        assert_eq!(info.boxes, ["ftyp", "free", "mdat", "moov"]);
        assert_eq!(info.major_brand, "isom");
        assert!(info.compatible_brands.iter().any(|b| b == "avc1"));
        assert_eq!((info.width, info.height), (w, h));
        assert_eq!((info.coded_width, info.coded_height), (w, h));
        assert_eq!(info.timescale, TIMESCALE);
        assert_eq!(info.sizes.len(), 30);
        assert_eq!(info.sync, [1, 16]);
        assert_eq!(info.nal_length_size, 4);

        let config = AvcConfig::from_annex_b(&frames[0].1).unwrap();
        assert_eq!(info.sps, config.sps);
        assert_eq!(info.pps, config.pps);
        let avcc = config.record();
        assert_eq!(&avcc[1..4], &config.sps[1..4]);

        // Durations follow the timestamps; together they span first frame to `end`.
        let total: u64 = info.durations.iter().map(|&d| d as u64).sum();
        assert_eq!(total, info.duration);
        assert_eq!(total, us_to_ticks(end - times[0]));
        for (i, &d) in info.durations.iter().enumerate().take(29) {
            let want = us_to_ticks(times[i + 1] - times[0]) - us_to_ticks(times[i] - times[0]);
            assert_eq!(d as u64, want, "duration of sample {i}");
        }
        assert_eq!(info.movie_duration_ms, (end - times[0]).div_ceil(1000));

        // Samples carry no parameter sets; decoding them all gives every picture back.
        let mut dec = OpenH264Decoder::new().unwrap();
        let mut decoded = 0;
        for i in 0..30 {
            let start = info.offsets[i] as usize;
            let raw = &file[start..start + info.sizes[i] as usize];
            let mut annex_b = Vec::new();
            h264::avcc_to_annex_b(raw, 4, &mut annex_b).unwrap();
            let types = h264::nal_types(&annex_b);
            assert!(
                !types.contains(&7) && !types.contains(&8),
                "sample {i}: {types:?}"
            );
            assert_eq!(types.contains(&5), info.sync.contains(&(i as u32 + 1)));
            if let Some(pic) = dec.decode(&info.annex_b(&file, i).unwrap()).unwrap() {
                assert_eq!((pic.width, pic.height), (w, h));
                decoded += 1;
            }
        }
        assert_eq!(decoded, 30);
    }

    #[test]
    fn timestamps_never_go_backwards() {
        let frames = encode(160, 128, 4, &[0]);
        let file = mux(&frames, &[100, 100, 50, 40_000], 30_000);
        let info = probe(&file).unwrap();
        assert!(
            info.durations.iter().all(|&d| d >= 1),
            "{:?}",
            info.durations
        );
        assert_eq!(info.durations[..2], [1, 1]);
        // The end may not cut the last frame off either.
        assert_eq!(*info.durations.last().unwrap(), 1);
    }

    #[test]
    fn starts_with_a_key_frame() {
        let frames = encode(160, 128, 3, &[0]);
        let config = AvcConfig::from_annex_b(&frames[0].1).unwrap();
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), config).unwrap();
        w.write_frame(0, false, &frames[1].1).unwrap();
        assert_eq!(w.frames(), 0);
        w.write_frame(10_000, true, &frames[0].1).unwrap();
        w.write_frame(20_000, false, &frames[1].1).unwrap();
        assert_eq!(w.duration_us(), 10_000);
        let file = w.finish(30_000).unwrap().out.into_inner();
        let info = probe(&file).unwrap();
        assert_eq!(info.sync, [1]);
        assert_eq!(info.durations, [900, 900]);
    }

    #[test]
    fn large_files_use_64_bit_offsets() {
        let frames = encode(160, 128, 1, &[0]);
        let config = AvcConfig::from_annex_b(&frames[0].1).unwrap();
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), config).unwrap();
        w.write_frame(0, true, &frames[0].1).unwrap();
        w.samples.push(Sample {
            offset: 5 << 30,
            size: 10,
            ticks: 3000,
            key: false,
        });
        let moov = w.moov(6000);
        let has = |kind: &[u8]| moov.windows(4).any(|x| x == kind);
        assert!(has(b"co64") && !has(b"stco"));
        let stts = child(
            &moov,
            &[b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stts"],
        )
        .unwrap();
        assert_eq!(stts, [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0x0b, 0xb8]);
    }

    #[test]
    fn parameter_sets_and_high_profile_record() {
        assert!(AvcConfig::from_annex_b(&[0, 0, 0, 1, 0x65, 0x88]).is_none());
        let frames = encode(176, 144, 1, &[0]);
        let c = AvcConfig::from_annex_b(&frames[0].1).unwrap();
        assert_eq!((c.width, c.height), (176, 144));
        let rec = c.record();
        assert_eq!((rec[0], rec[4], rec[5] & 0x1f), (1, 0xff, 1));

        // High profile SPS start: sps id 0, chroma_format_idc 1, 8 bit luma and chroma (ue: 1, 010, 1, 1).
        assert_eq!(
            high_profile_fields(&[0x67, 100, 0, 40, 0b1010_1100]),
            Some((1, 0, 0))
        );
        let high = AvcConfig {
            sps: vec![0x67, 100, 0, 40, 0b1010_1100],
            pps: vec![vec![0x68, 0xce]],
            width: 16,
            height: 16,
        };
        assert_eq!(
            high.record()[high.record().len() - 4..],
            [0xfd, 0xf8, 0xf8, 0]
        );
    }

    #[test]
    fn probe_rejects_broken_files() {
        let frames = encode(160, 128, 2, &[0]);
        let file = mux(&frames, &[0, 33_333], 66_666);
        assert!(probe(&file).is_ok());
        assert!(probe(&file[..file.len() - 10]).is_err());
        let mdat_cut = {
            let mut f = file.clone();
            // An index pointing past the data.
            let at = f.windows(4).position(|w| w == b"stco").unwrap() + 4 + 4 + 4;
            f[at..at + 4].copy_from_slice(&(file.len() as u32).to_be_bytes());
            f
        };
        assert!(probe(&mdat_cut).is_err());
    }
}
