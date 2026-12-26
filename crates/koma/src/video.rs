//! Videos in photo sets (M10): which files are videos, and what their
//! headers say (length, width and height), read without decoding anything.
//!
//! A video is taken as it is: never converted, never re-encoded. Its
//! container is read with mp4-tracer (MP4, MOV, M4V) or mkv-tracer (Matroska,
//! WebM), both safe Rust. It is hostile input like any archive's: an index
//! over [`MAX_INDEX`] is refused before it is read, and a panic is a file
//! that cannot be read. That leaves the video playable with its length
//! unknown.

use std::io::{self, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use mkv_tracer::MkvFile;
use mp4_tracer::Reader as Mp4File;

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

/// Largest index (`moov`, or a fragment's `moof`) of an MP4 that is read: a
/// two-hour film's is about 6 MB.
const MAX_INDEX: u64 = 64 << 20;

/// Most boxes looked at on an MP4's top level: a long fragmented file has a
/// few thousand.
const MAX_BOXES: usize = 1 << 16;

/// Largest key frame taken: a 4K intra frame is a few MB at most.
pub const MAX_FRAME: u64 = 64 << 20;

/// Packets read while looking for the first key frame.
const MAX_PACKETS: usize = 256;

/// The video of `len` bytes at `start` in `src` as a file of its own, for
/// the container readers.
struct Window<'a, R: ?Sized> {
    src: &'a R,
    start: u64,
    len: u64,
    at: u64,
}

impl<R: ReadAt + ?Sized> Read for Window<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.len.saturating_sub(self.at);
        let n = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        self.src
            .read_exact_at(&mut buf[..n], self.start + self.at)?;
        self.at += n as u64;
        Ok(n)
    }
}

impl<R> Seek for Window<'_, R>
where
    R: ?Sized,
{
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// An opened container.
enum File<'a, R: ?Sized> {
    Mp4(Box<Mp4File<Window<'a, R>>>),
    Mkv(Box<MkvFile<Window<'a, R>>>),
}

/// Opens the video of `len` bytes at `start` in `src`; `None` if neither
/// reader can.
fn open<R: ReadAt + ?Sized>(src: &R, start: u64, len: u64) -> Option<File<'_, R>> {
    let mut head = [0u8; 4];
    if len < 8 || start.checked_add(len).is_none() || src.read_exact_at(&mut head, start).is_err() {
        return None;
    }
    let window = Window {
        src,
        start,
        len,
        at: 0,
    };
    if head == [0x1A, 0x45, 0xDF, 0xA3] {
        // It reads no part of the header over 64 MiB.
        MkvFile::open(window).ok().map(|f| File::Mkv(Box::new(f)))
    } else if index_fits(src, start, len) {
        // Fragments are read as they are needed, where the file has an index.
        Mp4File::open_indexed(window)
            .ok()
            .map(|f| File::Mp4(Box::new(f)))
    } else {
        None
    }
}

/// Whether no index box of an MP4 is over [`MAX_INDEX`]: mp4-tracer holds
/// them in memory whole.
fn index_fits<R: ReadAt + ?Sized>(src: &R, start: u64, len: u64) -> bool {
    let mut at = 0u64;
    for _ in 0..MAX_BOXES {
        let left = len - at;
        let mut h = [0u8; 16];
        let n = left.min(16) as usize;
        if n < 8 {
            return true;
        }
        if src.read_exact_at(&mut h[..n], start + at).is_err() {
            return false;
        }
        let [a, b, c, d, k0, k1, k2, k3, long @ ..] = h;
        let size = match u32::from_be_bytes([a, b, c, d]) {
            0 => left,
            1 => u64::from_be_bytes(long),
            n => u64::from(n),
        };
        if matches!(&[k0, k1, k2, k3], b"moov" | b"moof") && size.min(left) > MAX_INDEX {
            return false;
        }
        // Too small to be a box: the reader stops here too.
        if size < 8 || size >= left {
            return true;
        }
        at += size;
    }
    false
}

/// The first video track of an MP4, chapters' pictures aside.
fn mp4_video<R: Read + Seek>(file: &Mp4File<R>) -> Option<usize> {
    file.tracks()
        .iter()
        .position(|t| t.kind() == mp4_tracer::TrackKind::Video && !t.is_chapters())
}

/// The first video track of a Matroska file.
fn mkv_video<R: Read + Seek>(file: &MkvFile<R>) -> Option<&mkv_tracer::Track> {
    file.tracks()
        .iter()
        .find(|t| t.kind == mkv_tracer::TrackKind::Video)
}

/// Reads the header of the video of `len` bytes at `start` in `src`.
/// Never fails: what cannot be read is left unknown.
pub fn probe(src: &(impl ReadAt + ?Sized), start: u64, len: u64) -> Probe {
    let read = || match open(src, start, len)? {
        File::Mp4(file) => {
            let info = mp4_video(&file)
                .and_then(|t| file.tracks()[t].descriptions().first()?.video().cloned());
            Some(Probe {
                duration_ms: millis(file.duration()),
                size: info.and_then(|v| shown(v.width, v.height, v.pixel_aspect)),
            })
        }
        File::Mkv(file) => {
            let size = mkv_video(&file).and_then(|t| {
                let v = t.video.as_ref()?;
                let width = u32::try_from(v.pixel_width).ok()?;
                let height = u32::try_from(v.pixel_height).ok()?;
                shown(width, height, (1, 1))
            });
            let nanos = file.info().duration.and_then(|d| u64::try_from(d).ok());
            Some(Probe {
                duration_ms: nanos.map(|n| n / 1_000_000),
                size,
            })
        }
    };
    catch_unwind(AssertUnwindSafe(read))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// A length in milliseconds; 0 is not known.
fn millis(d: Duration) -> Option<u64> {
    u64::try_from(d.as_millis()).ok().filter(|&ms| ms > 0)
}

/// The size a picture is shown at: its width by the shape of its pixels.
fn shown(width: u32, height: u32, (across, down): (u32, u32)) -> Option<Size> {
    let (across, down) = (u64::from(across), u64::from(down.max(1)));
    let width = (u64::from(width) * across + down / 2) / down;
    let width = u32::try_from(width).ok()?;
    (width > 0 && height > 0).then_some(Size { width, height })
}

// The first key frame (video thumbnails, docs/video-thumbnails.md): which
// codec the first video track is in, its configuration record, and the
// bytes of its first key frame. Only the index and those bytes are read,
// never the whole video.

/// A video track's codec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Codec {
    Av1,
    H264,
    Hevc,
    Vp8,
    Vp9,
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
            Codec::Vp8 => "VP8",
            Codec::Vp9 => "VP9",
            Codec::Other(s) => s,
        }
    }

    fn of_mp4(d: &mp4_tracer::SampleDescription) -> Self {
        match d.codec() {
            mp4_tracer::Codec::Av1 => Codec::Av1,
            mp4_tracer::Codec::H264 => Codec::H264,
            mp4_tracer::Codec::Hevc => Codec::Hevc,
            mp4_tracer::Codec::Vp8 => Codec::Vp8,
            mp4_tracer::Codec::Vp9 => Codec::Vp9,
            _ => Codec::Other(String::from_utf8_lossy(&d.format().0).into_owned()),
        }
    }

    fn of_mkv(t: &mkv_tracer::Track) -> Self {
        match t.codec_id.as_str() {
            "V_AV1" => Codec::Av1,
            "V_MPEG4/ISO/AVC" => Codec::H264,
            "V_MPEGH/ISO/HEVC" => Codec::Hevc,
            "V_VP8" => Codec::Vp8,
            "V_VP9" => Codec::Vp9,
            other => Codec::Other(other.to_owned()),
        }
    }
}

/// A video's first key frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyFrame {
    pub codec: Codec,
    /// The track's configuration record, as stored: `av1C`, `avcC` or
    /// `hvcC` (MP4), or `CodecPrivate` (Matroska), which holds the same.
    /// Empty if it has none.
    pub config: Vec<u8>,
    /// The frame's bytes: one MP4 sample, or one Matroska frame.
    pub data: Vec<u8>,
    /// How far the picture is turned clockwise to be shown: 0, 90, 180 or
    /// 270 degrees, from the MP4 track header's matrix (phones film
    /// upright videos as landscape ones, turned). Mirroring is ignored.
    pub turn: u16,
}

/// The codec of the first video track of the video of `len` bytes at
/// `start` in `src`. Reads no frame.
pub fn codec(src: &(impl ReadAt + ?Sized), start: u64, len: u64) -> Option<Codec> {
    let read = || match open(src, start, len)? {
        File::Mp4(file) => {
            let track = &file.tracks()[mp4_video(&file)?];
            track.descriptions().first().map(Codec::of_mp4)
        }
        File::Mkv(file) => mkv_video(&file).map(Codec::of_mkv),
    };
    catch_unwind(AssertUnwindSafe(read)).ok().flatten()
}

/// The first key frame of the first video track of the video of `len`
/// bytes at `start` in `src`. `None` for anything that cannot be read, a
/// video without a picture, or a frame over [`MAX_FRAME`].
pub fn key_frame(src: &(impl ReadAt + ?Sized), start: u64, len: u64) -> Option<KeyFrame> {
    let read = || match open(src, start, len)? {
        File::Mp4(file) => mp4_key_frame(*file),
        File::Mkv(file) => mkv_key_frame(*file),
    };
    let frame = catch_unwind(AssertUnwindSafe(read)).ok().flatten()?;
    (!frame.data.is_empty() && frame.data.len() as u64 <= MAX_FRAME).then_some(frame)
}

fn mp4_key_frame<R: Read + Seek>(mut file: Mp4File<R>) -> Option<KeyFrame> {
    let n = mp4_video(&file)?;
    let track = &file.tracks()[n];
    let turn = u16::try_from(track.rotation()).unwrap_or(0);
    let first = track.samples().enumerate().find(|(_, s)| s.is_key);
    let (description, data) = if let Some((index, sample)) = first {
        if u64::from(sample.size) > MAX_FRAME {
            return None;
        }
        (sample.description, file.read_sample(n, index).ok()?)
    } else {
        // In a fragment that is not read yet.
        file.select(&[n]);
        let mut packets = (0..MAX_PACKETS).map_while(|_| file.next_packet().ok().flatten());
        let packet = packets.find(|p| p.sample.is_key)?;
        (packet.sample.description, packet.data)
    };
    let description = file.tracks()[n].descriptions().get(description as usize)?;
    Some(KeyFrame {
        codec: Codec::of_mp4(description),
        config: description.config().unwrap_or_default().to_vec(),
        data,
        turn,
    })
}

fn mkv_key_frame<R: Read + Seek>(mut file: MkvFile<R>) -> Option<KeyFrame> {
    let track = mkv_video(&file)?;
    let (number, codec) = (track.number, Codec::of_mkv(track));
    let config = track.codec_private.clone().unwrap_or_default();
    file.select_tracks(|t| t.number == number);
    let mut frames = (0..MAX_PACKETS).map_while(|_| file.next_frame().ok().flatten());
    let frame = frames.find(|f| f.is_key())?;
    Some(KeyFrame {
        codec,
        config,
        data: frame.into_data(),
        turn: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up MP4: 12.5 s at time scale 1000, 1280 × 720, one sample of
    /// no picture.
    pub(crate) fn tiny_mp4() -> Vec<u8> {
        use mp4_tracer::{Codec, Format, SampleDescription, SampleInfo, TrackSettings, Writer};
        let mut w = Writer::new(io::Cursor::new(Vec::new()), Format::Mp4).unwrap();
        let kind = SampleDescription::for_video(Codec::H264, &[1, 2, 3], 1280, 720);
        let track = w.add_track(TrackSettings::new(1000, kind)).unwrap();
        w.write_sample(track, SampleInfo::new(0, 12_500), &[0; 64])
            .unwrap();
        w.finish().unwrap().into_inner()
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
        // Its number, its kind (video) and its codec.
        let kind = [el(&[0xD7], &[1]), el(&[0x83], &[1]), el(&[0x86], b"V_VP9")].concat();
        let entry = el(&[0xAE], &[kind, video].concat());
        let tracks = el(&[0x16, 0x54, 0xAE, 0x6B], &entry);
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
    const CLIPS: [(&str, &[u8]); 10] = [
        ("av1.mp4", include_bytes!("../tests/clips/av1.mp4")),
        ("av1.webm", include_bytes!("../tests/clips/av1.webm")),
        ("h264.mp4", include_bytes!("../tests/clips/h264.mp4")),
        ("h264.mkv", include_bytes!("../tests/clips/h264.mkv")),
        ("hevc.mp4", include_bytes!("../tests/clips/hevc.mp4")),
        ("hevc.mkv", include_bytes!("../tests/clips/hevc.mkv")),
        ("vp8.webm", include_bytes!("../tests/clips/vp8.webm")),
        ("vp9.webm", include_bytes!("../tests/clips/vp9.webm")),
        ("h264.mov", include_bytes!("../tests/clips/h264.mov")),
        // Fragmented, as recorded in pieces: no sample in its `moov`.
        (
            "h264-.mp4",
            include_bytes!("../tests/clips/h264-fragments.mp4"),
        ),
    ];

    #[test]
    fn key_frames_are_found_in_mp4_and_matroska() {
        for (name, clip) in CLIPS {
            let f = key_frame(clip, 0, clip.len() as u64).unwrap_or_else(|| panic!("{name}"));
            let codec = match name.split(['.', '-']).next() {
                Some("av1") => Codec::Av1,
                Some("h264") => Codec::H264,
                Some("hevc") => Codec::Hevc,
                Some("vp8") => Codec::Vp8,
                _ => Codec::Vp9,
            };
            assert_eq!(f.codec, codec, "{name}");
            assert_eq!(super::codec(clip, 0, clip.len() as u64), Some(codec));
            let frame = &f.data;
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
                _ => {}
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
            let ms = p.duration_ms.unwrap();
            assert!((900..1300).contains(&ms), "{name}: {ms}");
            // At an offset in a bigger file: the same frame.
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
    fn hostile_containers_give_no_key_frame_or_a_small_one() {
        for (_, clip) in CLIPS {
            for cut in (0..clip.len()).step_by(7) {
                if let Some(f) = key_frame(&clip[..cut], 0, cut as u64) {
                    assert!(f.data.len() <= cut);
                }
            }
            for i in 0..clip.len().min(1500) {
                let mut m = clip.to_vec();
                m[i] ^= 0xA5;
                if let Some(f) = key_frame(m.as_slice(), 0, m.len() as u64) {
                    assert!(f.data.len() <= m.len());
                }
            }
        }
    }

    /// A file of nothing but zeros after its head, `len` bytes long.
    struct Hollow(Vec<u8>, u64);

    impl ReadAt for Hollow {
        fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
            assert!(buf.len() < 1 << 20, "read a hollow index");
            for (n, b) in buf.iter_mut().enumerate() {
                let at = usize::try_from(offset).unwrap() + n;
                assert!((at as u64) < self.1);
                *b = self.0.get(at).copied().unwrap_or(0);
            }
            Ok(())
        }
    }

    #[test]
    fn an_index_too_large_is_refused_before_it_is_read() {
        let len = 5u64 << 30;
        for kind in [b"moov", b"moof"] {
            let mut head = b"\0\0\0\x10ftypisom\0\0\0\0\0\0\0\x01".to_vec();
            head.extend_from_slice(kind);
            head.extend_from_slice(&(len - 16).to_be_bytes());
            let file = Hollow(head, len);
            assert_eq!(probe(&file, 0, len), Probe::default());
            assert_eq!(codec(&file, 0, len), None);
            assert_eq!(key_frame(&file, 0, len), None);
        }
    }
}
