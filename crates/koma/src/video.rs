//! Videos in photo sets (M10): which files are videos, and what their
//! headers say (length, width and height), read without decoding anything.
//!
//! A video is taken as it is: never converted, never re-encoded. Its header
//! is hostile input like any archive's: every size read from it is checked
//! against the bytes there are, the walk is bounded, and nothing here panics
//! on malformed data. A header that cannot be read leaves the video playable
//! with its length unknown.

use std::io;

use crate::archive::ReadAt;
use crate::catalog::Size;

/// File extensions treated as videos.
pub const VIDEO_EXTENSIONS: [&str; 5] = ["mp4", "webm", "mkv", "mov", "m4v"];

/// Largest video taken in a set: 128 GiB (a set's ZIP uses ZIP64 sizes
/// for one of 4 GiB or more).
pub const MAX_VIDEO_BYTES: u64 = 128 << 30;

/// Whether a file name has a video's extension.
pub fn is_video_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(ext)))
}

/// The media type a video is served with.
pub fn content_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        _ => return None,
    })
}

/// What a video's header says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    /// Its length in milliseconds.
    pub duration_ms: Option<u64>,
    /// The first video track's picture size.
    pub size: Option<Size>,
}

/// Most boxes or elements looked at in one header.
const MAX_STEPS: usize = 4096;

/// Reads the header of the video of `len` bytes at `start` in `src`.
/// Never fails: what cannot be read is left unknown.
pub fn probe(src: &(impl ReadAt + ?Sized), start: u64, len: u64) -> Probe {
    let mut head = [0u8; 4];
    if len < 8 || src.read_exact_at(&mut head, start).is_err() {
        return Probe::default();
    }
    let r = Region { src, start, len };
    if head == [0x1A, 0x45, 0xDF, 0xA3] {
        matroska(&r).unwrap_or_default()
    } else {
        mp4(&r).unwrap_or_default()
    }
}

/// A window of `len` bytes at `start`: reads past its end fail.
struct Region<'a, R: ?Sized> {
    src: &'a R,
    start: u64,
    len: u64,
}

impl<R: ReadAt + ?Sized> Region<'_, R> {
    fn read(&self, at: u64, buf: &mut [u8]) -> io::Result<()> {
        let end = at.checked_add(buf.len() as u64);
        if end.is_none_or(|e| e > self.len) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.src.read_exact_at(buf, self.start + at)
    }

    fn bytes(&self, at: u64, n: u64) -> io::Result<Vec<u8>> {
        // Header boxes worth reading are small.
        if n > 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut b = vec![0; n as usize];
        self.read(at, &mut b)?;
        Ok(b)
    }
}

fn be(b: &[u8]) -> u64 {
    b.iter().fold(0, |n, &x| (n << 8) | u64::from(x))
}

// ISO base media (MP4, MOV, M4V): boxes of a 32-bit size (1: a 64-bit size
// follows; 0: to the end) and a four-letter type.

/// The boxes in `from..to`: `(type, body start, body end)`.
fn boxes<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    from: u64,
    to: u64,
    steps: &mut usize,
) -> io::Result<Vec<([u8; 4], u64, u64)>> {
    let mut out = Vec::new();
    let mut at = from;
    while at.saturating_add(8) <= to {
        *steps += 1;
        if *steps > MAX_STEPS {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut h = [0u8; 8];
        r.read(at, &mut h)?;
        let kind = [h[4], h[5], h[6], h[7]];
        let (body, end) = match be(&h[..4]) {
            0 => (at + 8, to),
            1 => {
                let mut l = [0u8; 8];
                r.read(at + 8, &mut l)?;
                (
                    at + 16,
                    at.checked_add(be(&l)).ok_or(io::ErrorKind::InvalidData)?,
                )
            }
            n => (at + 8, at + n),
        };
        if end < body || end > to {
            return Err(io::ErrorKind::InvalidData.into());
        }
        out.push((kind, body, end));
        at = end;
    }
    Ok(out)
}

fn mp4<R: ReadAt + ?Sized>(r: &Region<'_, R>) -> io::Result<Probe> {
    let mut steps = 0;
    let top = boxes(r, 0, r.len, &mut steps)?;
    if top.first().is_none_or(|(k, ..)| {
        k != b"ftyp" && k != b"moov" && k != b"wide" && k != b"mdat" && k != b"free"
    }) {
        return Ok(Probe::default());
    }
    let Some(&(_, mb, me)) = top.iter().find(|(k, ..)| k == b"moov") else {
        return Ok(Probe::default());
    };
    let mut probe = Probe::default();
    for (kind, b, e) in boxes(r, mb, me, &mut steps)? {
        match &kind {
            b"mvhd" => probe.duration_ms = mvhd(r, b, e).ok().flatten(),
            b"trak" if probe.size.is_none() => {
                if let Some((tb, te)) = boxes(r, b, e, &mut steps)?
                    .into_iter()
                    .find(|(k, ..)| k == b"tkhd")
                    .map(|(_, b, e)| (b, e))
                {
                    probe.size = tkhd(r, tb, te).ok().flatten();
                }
            }
            _ => {}
        }
    }
    Ok(probe)
}

/// The movie header: its time scale and duration.
fn mvhd<R: ReadAt + ?Sized>(r: &Region<'_, R>, b: u64, e: u64) -> io::Result<Option<u64>> {
    let body = r.bytes(b, (e - b).min(32))?;
    let (scale, duration) = match body.first() {
        Some(0) if body.len() >= 20 => (be(&body[12..16]), be(&body[16..20])),
        Some(1) if body.len() >= 32 => (be(&body[20..24]), be(&body[24..32])),
        _ => return Ok(None),
    };
    // All ones: unknown.
    if scale == 0 || duration == u64::from(u32::MAX) || duration == u64::MAX {
        return Ok(None);
    }
    Ok(Some(
        (u128::from(duration) * 1000 / u128::from(scale)) as u64,
    ))
}

/// A track header: its picture size, 16.16 fixed point; none for a track
/// without a picture (sound).
fn tkhd<R: ReadAt + ?Sized>(r: &Region<'_, R>, b: u64, e: u64) -> io::Result<Option<Size>> {
    let body = r.bytes(b, (e - b).min(92))?;
    let at = match body.first() {
        Some(0) => 76,
        Some(1) => 88,
        _ => return Ok(None),
    };
    if body.len() < at + 8 {
        return Ok(None);
    }
    let width = (be(&body[at..at + 4]) >> 16) as u32;
    let height = (be(&body[at + 4..at + 8]) >> 16) as u32;
    Ok((width > 0 && height > 0).then_some(Size { width, height }))
}

// Matroska and WebM: EBML elements, each an ID and a size, both of
// variable length.

const SEGMENT: u64 = 0x1853_8067;
const INFO: u64 = 0x1549_A966;
const TIMESCALE: u64 = 0x2A_D7B1;
const DURATION: u64 = 0x4489;
const TRACKS: u64 = 0x1654_AE6B;
const TRACK_ENTRY: u64 = 0xAE;
const VIDEO: u64 = 0xE0;
const PIXEL_WIDTH: u64 = 0xB0;
const PIXEL_HEIGHT: u64 = 0xBA;
const CLUSTER: u64 = 0x1F43_B675;

/// A variable-length number at `at`: its value (with the length marker kept
/// for IDs, dropped for sizes) and its length. `None` as a size: unknown.
fn vint<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    at: u64,
    id: bool,
) -> io::Result<(Option<u64>, u64)> {
    let mut first = [0u8; 1];
    r.read(at, &mut first)?;
    let n = u64::from(first[0].leading_zeros()) + 1;
    if n > 8 || (id && n > 4) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut buf = [0u8; 8];
    r.read(at, &mut buf[..n as usize])?;
    let mut v = be(&buf[..n as usize]);
    if id {
        return Ok((Some(v), n));
    }
    v &= (1u64 << (7 * n)) - 1;
    let unknown = v == (1u64 << (7 * n)) - 1;
    Ok(((!unknown).then_some(v), n))
}

/// The elements in `from..to`: `(id, body start, body end)`. An element of
/// unknown size runs to `to`.
fn elements<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    from: u64,
    to: u64,
    steps: &mut usize,
    stop_at: Option<u64>,
) -> io::Result<Vec<(u64, u64, u64)>> {
    let mut out = Vec::new();
    let mut at = from;
    while at < to {
        *steps += 1;
        if *steps > MAX_STEPS {
            break;
        }
        let (id, a) = vint(r, at, true)?;
        let id = id.unwrap_or(0);
        if Some(id) == stop_at {
            break;
        }
        let (size, b) = vint(r, at + a, false)?;
        let body = at + a + b;
        let end = match size {
            Some(s) => body.checked_add(s).ok_or(io::ErrorKind::InvalidData)?,
            None => to,
        };
        if end > to {
            return Err(io::ErrorKind::InvalidData.into());
        }
        out.push((id, body, end));
        at = end;
    }
    Ok(out)
}

fn matroska<R: ReadAt + ?Sized>(r: &Region<'_, R>) -> io::Result<Probe> {
    let mut steps = 0;
    let top = elements(r, 0, r.len, &mut steps, Some(CLUSTER))?;
    let Some(&(_, sb, se)) = top.iter().find(|(id, ..)| *id == SEGMENT) else {
        return Ok(Probe::default());
    };
    let mut probe = Probe::default();
    let (mut scale, mut duration) = (1_000_000u64, None);
    for (id, b, e) in elements(r, sb, se, &mut steps, Some(CLUSTER))? {
        match id {
            INFO => {
                for (id, b, e) in elements(r, b, e, &mut steps, None)? {
                    match id {
                        TIMESCALE => scale = be(&r.bytes(b, e - b)?),
                        DURATION => duration = float(&r.bytes(b, e - b)?),
                        _ => {}
                    }
                }
            }
            TRACKS => {
                for (id, b, e) in elements(r, b, e, &mut steps, None)? {
                    if id != TRACK_ENTRY || probe.size.is_some() {
                        continue;
                    }
                    for (id, b, e) in elements(r, b, e, &mut steps, None)? {
                        if id != VIDEO {
                            continue;
                        }
                        let (mut w, mut h) = (0, 0);
                        for (id, b, e) in elements(r, b, e, &mut steps, None)? {
                            match id {
                                PIXEL_WIDTH => w = be(&r.bytes(b, (e - b).min(8))?),
                                PIXEL_HEIGHT => h = be(&r.bytes(b, (e - b).min(8))?),
                                _ => {}
                            }
                        }
                        if let (Ok(width), Ok(height)) = (u32::try_from(w), u32::try_from(h))
                            && width > 0
                            && height > 0
                        {
                            probe.size = Some(Size { width, height });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // Duration counts in time-scale units of nanoseconds.
    probe.duration_ms = duration
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| (d * scale as f64 / 1_000_000.0) as u64);
    Ok(probe)
}

fn float(b: &[u8]) -> Option<f64> {
    match b.len() {
        4 => Some(f64::from(f32::from_bits(be(b) as u32))),
        8 => Some(f64::from_bits(be(b))),
        _ => None,
    }
}

// The first key frame (video thumbnails, docs/video-thumbnails.md): which
// codec the first video track is in, its configuration record, and where
// the bytes of its first key frame are. Only those bytes are read later,
// never the whole video.

/// A video track's codec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Codec {
    Av1,
    H264,
    Hevc,
    /// Any other, by its sample entry type (MP4) or codec ID (Matroska):
    /// shown as a placeholder.
    Other(String),
}

impl Codec {
    /// Its name, for logs and errors.
    pub fn name(&self) -> &str {
        match self {
            Codec::Av1 => "AV1",
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
            Codec::Other(s) => s,
        }
    }
}

/// Where a video's first key frame is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyFrame {
    pub codec: Codec,
    /// The track's configuration record, as stored: `av1C`, `avcC` or
    /// `hvcC` (MP4), or `CodecPrivate` (Matroska), which holds the same.
    /// Empty if it has none.
    pub config: Vec<u8>,
    /// The frame's offset from the video's start, and its length: one MP4
    /// sample, or one Matroska block's frame.
    pub offset: u64,
    pub length: u64,
    /// How far the picture is turned clockwise to be shown: 0, 90, 180 or
    /// 270 degrees, from the MP4 track header's matrix (phones film
    /// upright videos as landscape ones, turned). Mirroring is ignored.
    pub turn: u16,
}

/// Largest configuration record taken.
const MAX_CONFIG: u64 = 64 << 10;

/// Largest key frame taken: a 4K intra frame is a few MB at most.
pub const MAX_FRAME: u64 = 64 << 20;

/// The first key frame of the first video track of the video of `len`
/// bytes at `start` in `src`, if its container says where it is: MP4, MOV
/// and M4V (not fragmented), Matroska and WebM. `None` for anything that
/// cannot be read, a video without a picture, or a frame over
/// [`MAX_FRAME`].
pub fn key_frame(src: &(impl ReadAt + ?Sized), start: u64, len: u64) -> Option<KeyFrame> {
    let mut head = [0u8; 4];
    if len < 8 || src.read_exact_at(&mut head, start).is_err() {
        return None;
    }
    let r = Region { src, start, len };
    let frame = if head == [0x1A, 0x45, 0xDF, 0xA3] {
        matroska_key_frame(&r).ok().flatten()
    } else {
        mp4_key_frame(&r).ok().flatten()
    }?;
    let fits = frame
        .offset
        .checked_add(frame.length)
        .is_some_and(|end| end <= len);
    (fits && frame.length > 0 && frame.length <= MAX_FRAME).then_some(frame)
}

impl<R: ReadAt + ?Sized> Region<'_, R> {
    /// Up to [`MAX_CONFIG`] bytes.
    fn record(&self, at: u64, n: u64) -> io::Result<Vec<u8>> {
        if n > MAX_CONFIG {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut b = vec![0; n as usize];
        self.read(at, &mut b)?;
        Ok(b)
    }

    fn u32_at(&self, at: u64) -> io::Result<u64> {
        let mut b = [0u8; 4];
        self.read(at, &mut b)?;
        Ok(be(&b))
    }
}

/// The body of the first child of `kind` in `from..to`.
fn child<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    from: u64,
    to: u64,
    kind: &[u8; 4],
    steps: &mut usize,
) -> io::Result<Option<(u64, u64)>> {
    Ok(boxes(r, from, to, steps)?
        .into_iter()
        .find(|(k, ..)| k == kind)
        .map(|(_, b, e)| (b, e)))
}

/// The body of the box at `path` below `from..to`.
fn descend<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    (mut from, mut to): (u64, u64),
    path: &[&[u8; 4]],
    steps: &mut usize,
) -> io::Result<Option<(u64, u64)>> {
    for kind in path {
        match child(r, from, to, kind, steps)? {
            Some((b, e)) => (from, to) = (b, e),
            None => return Ok(None),
        }
    }
    Ok(Some((from, to)))
}

/// Most entries of a sample table walked to find one sample.
const MAX_ENTRIES: u64 = 1 << 16;

fn mp4_key_frame<R: ReadAt + ?Sized>(r: &Region<'_, R>) -> io::Result<Option<KeyFrame>> {
    let mut steps = 0;
    let Some(moov) = child(r, 0, r.len, b"moov", &mut steps)? else {
        return Ok(None);
    };
    for (kind, b, e) in boxes(r, moov.0, moov.1, &mut steps)? {
        if &kind != b"trak" {
            continue;
        }
        let Some(mdia) = descend(r, (b, e), &[b"mdia"], &mut steps)? else {
            continue;
        };
        // The handler says what the track is: `vide` for pictures.
        let Some((hb, he)) = child(r, mdia.0, mdia.1, b"hdlr", &mut steps)? else {
            continue;
        };
        if he < hb + 12 || r.bytes(hb + 8, 4)? != b"vide" {
            continue;
        }
        let Some(stbl) = descend(r, mdia, &[b"minf", b"stbl"], &mut steps)? else {
            return Ok(None);
        };
        let turn = match child(r, b, e, b"tkhd", &mut steps)? {
            Some((tb, te)) => turn(r, tb, te)?,
            None => 0,
        };
        return Ok(mp4_track_frame(r, stbl, &mut steps)?.map(|f| KeyFrame { turn, ..f }));
    }
    Ok(None)
}

/// The clockwise turn a track header's matrix says, in degrees: its first
/// two rows, `a b` and `c d` (16.16 fixed point), are one of the four
/// quarter turns; anything else (mirrored, scaled, skewed) counts as none.
fn turn<R: ReadAt + ?Sized>(r: &Region<'_, R>, b: u64, e: u64) -> io::Result<u16> {
    let body = r.bytes(b, (e - b).min(92))?;
    let at = match body.first() {
        Some(0) => 40,
        Some(1) => 52,
        _ => return Ok(0),
    };
    let Some(m) = body.get(at..at + 20) else {
        return Ok(0);
    };
    let n = |i: usize| i32::from_be_bytes([m[i], m[i + 1], m[i + 2], m[i + 3]]);
    const ONE: i32 = 1 << 16;
    const MINUS_ONE: i32 = -ONE;
    Ok(match (n(0), n(4), n(12), n(16)) {
        (0, ONE, MINUS_ONE, 0) => 90,
        (MINUS_ONE, 0, 0, MINUS_ONE) => 180,
        (0, MINUS_ONE, ONE, 0) => 270,
        _ => 0,
    })
}

/// The first key frame of a video track, from its sample table.
fn mp4_track_frame<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    stbl: (u64, u64),
    steps: &mut usize,
) -> io::Result<Option<KeyFrame>> {
    let table = |kind| child(r, stbl.0, stbl.1, kind, &mut 0);
    // The sample description: its first entry's type is the codec, and its
    // configuration a box among the entry's children, after the 78 bytes
    // of a visual sample entry.
    let Some((db, de)) = table(b"stsd")? else {
        return Ok(None);
    };
    let Some(&(entry, eb, ee)) = boxes(r, db + 8, de, steps)?.first() else {
        return Ok(None);
    };
    let (codec, record): (Codec, &[u8; 4]) = match &entry {
        b"av01" => (Codec::Av1, b"av1C"),
        b"avc1" | b"avc3" => (Codec::H264, b"avcC"),
        b"hvc1" | b"hev1" => (Codec::Hevc, b"hvcC"),
        other => (
            Codec::Other(String::from_utf8_lossy(other).into_owned()),
            b"\0\0\0\0",
        ),
    };
    let config = match child(r, eb + 78, ee, record, steps)? {
        Some((b, e)) => r.record(b, e - b)?,
        None => Vec::new(),
    };
    // The first sync sample (1-based); without `stss`, every sample is one.
    let sample = match table(b"stss")? {
        Some((b, e)) if e >= b + 12 => {
            if r.u32_at(b + 4)? == 0 {
                return Ok(None);
            }
            r.u32_at(b + 8)?
        }
        Some(_) => return Ok(None),
        None => 1,
    };
    if sample == 0 || sample > MAX_ENTRIES {
        return Ok(None);
    }
    // Which chunk holds it, and which sample of that chunk it is.
    let Some((cb, ce)) = table(b"stsc")? else {
        return Ok(None);
    };
    let runs = r.u32_at(cb + 4)?.min((ce.saturating_sub(cb + 8)) / 12);
    let mut found = None;
    let mut before = 0u64;
    for i in 0..runs.min(MAX_ENTRIES) {
        let at = cb + 8 + i * 12;
        let first = r.u32_at(at)?;
        let per_chunk = r.u32_at(at + 4)?;
        let next = if i + 1 < runs {
            r.u32_at(at + 12)?
        } else {
            u64::MAX
        };
        if first == 0 || per_chunk == 0 || next <= first {
            return Ok(None);
        }
        let in_run = (next - first).saturating_mul(per_chunk);
        if sample <= before.saturating_add(in_run) {
            let k = sample - before - 1;
            found = Some((first + k / per_chunk, k % per_chunk));
            break;
        }
        before += in_run;
    }
    let Some((chunk, index)) = found else {
        return Ok(None);
    };
    // Where that chunk starts.
    let chunk_offset = if let Some((ob, oe)) = table(b"stco")? {
        let at = ob + 8 + (chunk - 1) * 4;
        if at + 4 > oe {
            return Ok(None);
        }
        r.u32_at(at)?
    } else if let Some((ob, oe)) = table(b"co64")? {
        let at = ob + 8 + (chunk - 1) * 8;
        if at + 8 > oe {
            return Ok(None);
        }
        (r.u32_at(at)? << 32) | r.u32_at(at + 4)?
    } else {
        return Ok(None);
    };
    // The samples before it in the chunk, and its own size.
    let Some((zb, ze)) = table(b"stsz")? else {
        return Ok(None);
    };
    let fixed = r.u32_at(zb + 4)?;
    let (skip, length) = if fixed != 0 {
        (fixed * index, fixed)
    } else {
        let first = sample - index;
        let at = |n: u64| zb + 12 + (n - 1) * 4;
        if at(sample) + 4 > ze || at(sample) + 4 > zb + 12 + r.u32_at(zb + 8)? * 4 {
            return Ok(None);
        }
        let sizes = r.record(at(first), index * 4)?;
        let skip = sizes.as_chunks::<4>().0.iter().map(|c| be(c)).sum();
        (skip, r.u32_at(at(sample))?)
    };
    let Some(offset) = chunk_offset.checked_add(skip) else {
        return Ok(None);
    };
    Ok(Some(KeyFrame {
        codec,
        config,
        offset,
        length,
        turn: 0,
    }))
}

const TRACK_NUMBER: u64 = 0xD7;
const TRACK_TYPE: u64 = 0x83;
const CODEC_ID: u64 = 0x86;
const CODEC_PRIVATE: u64 = 0x63A2;
const CONTENT_ENCODINGS: u64 = 0x6D80;
const SIMPLE_BLOCK: u64 = 0xA3;
const BLOCK_GROUP: u64 = 0xA0;
const BLOCK: u64 = 0xA1;
const REFERENCE_BLOCK: u64 = 0xFB;

/// Clusters looked through for a key frame.
const MAX_CLUSTERS: usize = 8;

/// A Matroska video track: its number and its codec.
struct MkvTrack {
    number: u64,
    codec: Codec,
    config: Vec<u8>,
}

fn matroska_key_frame<R: ReadAt + ?Sized>(r: &Region<'_, R>) -> io::Result<Option<KeyFrame>> {
    let mut steps = 0;
    let top = elements(r, 0, r.len, &mut steps, Some(CLUSTER))?;
    let Some(&(_, sb, se)) = top.iter().find(|(id, ..)| *id == SEGMENT) else {
        return Ok(None);
    };
    let mut track = None;
    let mut clusters = 0;
    let mut at = sb;
    // The segment's children one by one: its clusters run to its end.
    while at < se {
        steps += 1;
        if steps > MAX_STEPS {
            break;
        }
        let (id, a) = vint(r, at, true)?;
        let (size, b) = vint(r, at + a, false)?;
        let body = at + a + b;
        let end = match size {
            Some(s) => body.checked_add(s).ok_or(io::ErrorKind::InvalidData)?,
            None if id == Some(CLUSTER) => se,
            None => return Ok(None),
        };
        if end > se {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match id {
            Some(TRACKS) => track = mkv_video_track(r, body, end, &mut steps)?,
            Some(CLUSTER) => {
                let Some(t) = &track else {
                    return Ok(None);
                };
                // A cluster of unknown size ends where the next one starts.
                let children = elements(r, body, end, &mut steps, Some(CLUSTER))?;
                for &(id, b, e) in &children {
                    let frame = match id {
                        SIMPLE_BLOCK => mkv_block(r, b, e, t.number, true)?,
                        BLOCK_GROUP => {
                            let group = elements(r, b, e, &mut steps, None)?;
                            if group.iter().any(|(id, ..)| *id == REFERENCE_BLOCK) {
                                None
                            } else if let Some(&(_, b, e)) =
                                group.iter().find(|(id, ..)| *id == BLOCK)
                            {
                                mkv_block(r, b, e, t.number, false)?
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some((offset, length)) = frame {
                        return Ok(Some(KeyFrame {
                            codec: t.codec.clone(),
                            config: t.config.clone(),
                            offset,
                            length,
                            turn: 0,
                        }));
                    }
                }
                clusters += 1;
                if clusters >= MAX_CLUSTERS {
                    break;
                }
                at = if size.is_some() {
                    end
                } else {
                    children.last().map_or(body, |c| c.2)
                };
                if at == body && size.is_none() {
                    break;
                }
                continue;
            }
            _ => {}
        }
        at = end;
    }
    Ok(None)
}

/// The first video track in `Tracks`; none if it is compressed or
/// encrypted (`ContentEncodings`).
fn mkv_video_track<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    from: u64,
    to: u64,
    steps: &mut usize,
) -> io::Result<Option<MkvTrack>> {
    for (id, b, e) in elements(r, from, to, steps, None)? {
        if id != TRACK_ENTRY {
            continue;
        }
        let (mut number, mut kind, mut codec, mut config, mut encoded) =
            (0, 0, Vec::new(), Vec::new(), false);
        for (id, b, e) in elements(r, b, e, steps, None)? {
            match id {
                TRACK_NUMBER => number = be(&r.bytes(b, (e - b).min(8))?),
                TRACK_TYPE => kind = be(&r.bytes(b, (e - b).min(8))?),
                CODEC_ID => codec = r.bytes(b, e - b)?,
                CODEC_PRIVATE => config = r.record(b, e - b)?,
                CONTENT_ENCODINGS => encoded = true,
                _ => {}
            }
        }
        if kind != 1 {
            continue;
        }
        if encoded || number == 0 {
            return Ok(None);
        }
        let name = String::from_utf8_lossy(&codec)
            .trim_end_matches('\0')
            .to_owned();
        let codec = match name.as_str() {
            "V_AV1" => Codec::Av1,
            "V_MPEG4/ISO/AVC" => Codec::H264,
            "V_MPEGH/ISO/HEVC" => Codec::Hevc,
            _ => Codec::Other(name),
        };
        return Ok(Some(MkvTrack {
            number,
            codec,
            config,
        }));
    }
    Ok(None)
}

/// The frame of a block of `track` in `from..to`, if it is one: not laced,
/// and a key frame (a `SimpleBlock`'s flag; a `Block` is one when its
/// group has no reference, checked by the caller).
fn mkv_block<R: ReadAt + ?Sized>(
    r: &Region<'_, R>,
    from: u64,
    to: u64,
    track: u64,
    simple: bool,
) -> io::Result<Option<(u64, u64)>> {
    let (number, n) = vint(r, from, false)?;
    if number != Some(track) {
        return Ok(None);
    }
    let mut head = [0u8; 3];
    r.read(from + n, &mut head)?;
    let flags = head[2];
    let lacing = flags & 0x06 != 0;
    if lacing || (simple && flags & 0x80 == 0) {
        return Ok(None);
    }
    let start = from + n + 3;
    Ok((start < to).then_some((start, to - start)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    }

    /// A made-up MP4 header: 12.5 s at time scale 1000, 1280 × 720.
    pub(crate) fn tiny_mp4() -> Vec<u8> {
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&12_500u32.to_be_bytes());
        let mut tkhd = vec![0u8; 84];
        tkhd[76..80].copy_from_slice(&(1280u32 << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(720u32 << 16).to_be_bytes());
        let mut sound = vec![0u8; 84];
        sound[0] = 0;
        let trak_a = boxed(b"trak", &boxed(b"tkhd", &sound));
        let trak_v = boxed(b"trak", &boxed(b"tkhd", &tkhd));
        let moov = boxed(b"moov", &[boxed(b"mvhd", &mvhd), trak_a, trak_v].concat());
        [
            boxed(b"ftyp", b"isom\0\0\0\0"),
            boxed(b"mdat", &[0; 64]),
            moov,
        ]
        .concat()
    }

    fn el(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut b = id.to_vec();
        b.push(0x80 | body.len() as u8);
        b.extend_from_slice(body);
        b
    }

    #[test]
    fn mp4_headers() {
        let b = tiny_mp4();
        let p = probe(b.as_slice(), 0, b.len() as u64);
        assert_eq!(p.duration_ms, Some(12_500));
        assert_eq!(
            p.size,
            Some(Size {
                width: 1280,
                height: 720
            })
        );
        // Inside a bigger file, at an offset.
        let mut padded = vec![7u8; 33];
        padded.extend_from_slice(&b);
        assert_eq!(probe(padded.as_slice(), 33, b.len() as u64), p);
    }

    #[test]
    fn webm_headers() {
        let info = el(
            &[0x15, 0x49, 0xA9, 0x66],
            &[
                el(&[0x2A, 0xD7, 0xB1], &[0x0F, 0x42, 0x40]),
                el(&[0x44, 0x89], &4500.0f32.to_bits().to_be_bytes()),
            ]
            .concat(),
        );
        let video = el(
            &[0xE0],
            &[el(&[0xB0], &[0x02, 0x80]), el(&[0xBA], &[0x01, 0xE0])].concat(),
        );
        let tracks = el(&[0x16, 0x54, 0xAE, 0x6B], &el(&[0xAE], &video));
        let segment = [
            0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        ];
        let b = [
            el(&[0x1A, 0x45, 0xDF, 0xA3], &el(&[0x42, 0x82], b"webm")),
            segment.to_vec(),
            info,
            tracks,
            el(&[0x1F, 0x43, 0xB6, 0x75], &[0; 8]),
        ]
        .concat();
        let p = probe(b.as_slice(), 0, b.len() as u64);
        assert_eq!(p.duration_ms, Some(4500));
        assert_eq!(
            p.size,
            Some(Size {
                width: 640,
                height: 480
            })
        );
    }

    #[test]
    fn hostile_headers_read_as_unknown() {
        let b = tiny_mp4();
        for cut in 0..b.len() {
            let _ = probe(&b[..cut], 0, cut as u64);
        }
        let mut wrong = b.clone();
        wrong[0..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(probe(wrong.as_slice(), 0, b.len() as u64), Probe::default());
        assert_eq!(probe(&[0u8; 3][..], 0, 3), Probe::default());
        // Every byte flipped in turn: never a panic.
        for i in 0..b.len() {
            let mut m = b.clone();
            m[i] ^= 0xA5;
            let _ = probe(m.as_slice(), 0, m.len() as u64);
        }
        assert!(is_video_name("Beach.MP4") && !is_video_name("beach.jpg"));
    }
    /// Made-up clips (ffmpeg's `geq` of four flat colours, 96 x 64, 1 s),
    /// each with a sound track: in the MP4 and the HEVC MKV, before the
    /// picture.
    const CLIPS: [(&str, &[u8]); 7] = [
        ("av1.mp4", include_bytes!("../tests/clips/av1.mp4")),
        ("av1.webm", include_bytes!("../tests/clips/av1.webm")),
        ("h264.mp4", include_bytes!("../tests/clips/h264.mp4")),
        ("h264.mkv", include_bytes!("../tests/clips/h264.mkv")),
        ("hevc.mp4", include_bytes!("../tests/clips/hevc.mp4")),
        ("hevc.mkv", include_bytes!("../tests/clips/hevc.mkv")),
        ("vp9.webm", include_bytes!("../tests/clips/vp9.webm")),
    ];

    #[test]
    fn key_frames_are_found_in_mp4_and_matroska() {
        for (name, clip) in CLIPS {
            let f = key_frame(clip, 0, clip.len() as u64).unwrap_or_else(|| panic!("{name}"));
            let codec = match name.split('.').next() {
                Some("av1") => Codec::Av1,
                Some("h264") => Codec::H264,
                Some("hevc") => Codec::Hevc,
                _ => Codec::Other("V_VP9".into()),
            };
            assert_eq!(f.codec, codec, "{name}");
            let frame = &clip[f.offset as usize..(f.offset + f.length) as usize];
            match f.codec {
                // A frame of length-prefixed NAL units, the first an IDR
                // or parameter sets / SEI before it.
                Codec::H264 | Codec::Hevc => {
                    let first = u32::from_be_bytes(frame[..4].try_into().unwrap()) as usize;
                    assert!(first + 4 <= frame.len(), "{name}");
                    assert!(!f.config.is_empty(), "{name}");
                }
                // OBUs with their sizes.
                Codec::Av1 => assert_eq!(frame[0] & 0x82, 0x02, "{name}"),
                Codec::Other(_) => {}
            }
            let p = probe(clip, 0, clip.len() as u64);
            assert_eq!(
                p.size,
                Some(Size {
                    width: 96,
                    height: 64
                }),
                "{name}"
            );
            // At an offset in a bigger file, the frame is where it was.
            let mut padded = vec![0x55u8; 17];
            padded.extend_from_slice(clip);
            assert_eq!(key_frame(padded.as_slice(), 17, clip.len() as u64), Some(f));
        }
    }

    #[test]
    fn a_turned_video_says_how_far() {
        let clip = include_bytes!("../tests/clips/av1-turned.mp4");
        // Made with `ffmpeg -display_rotation 90`: a quarter turn
        // anticlockwise, so three clockwise.
        let f = key_frame(&clip[..], 0, clip.len() as u64).unwrap();
        assert_eq!((f.codec, f.turn), (Codec::Av1, 270));
        for (_, clip) in CLIPS {
            assert_eq!(key_frame(clip, 0, clip.len() as u64).unwrap().turn, 0);
        }
    }

    #[test]
    fn hostile_containers_give_no_key_frame_or_one_inside() {
        for (_, clip) in CLIPS {
            for cut in (0..clip.len()).step_by(7) {
                if let Some(f) = key_frame(&clip[..cut], 0, cut as u64) {
                    assert!(f.offset + f.length <= cut as u64);
                }
            }
            for i in 0..clip.len().min(1500) {
                let mut m = clip.to_vec();
                m[i] ^= 0xA5;
                if let Some(f) = key_frame(m.as_slice(), 0, m.len() as u64) {
                    assert!(f.offset + f.length <= m.len() as u64 && f.length <= MAX_FRAME);
                }
            }
        }
        let b = tiny_mp4();
        assert_eq!(key_frame(b.as_slice(), 0, b.len() as u64), None);
    }
}
