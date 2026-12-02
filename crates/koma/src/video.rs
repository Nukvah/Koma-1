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
}
