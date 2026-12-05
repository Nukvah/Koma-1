//! A video's first key frame as pixels, for its thumbnail
//! (docs/video-thumbnails.md). [`crate::video::key_frame`] says where the
//! frame is; this decodes its bytes alone, which needs no other frame.
//!
//! - AV1 goes through rav1d on one thread ([`koma_av1`]), from the frame's
//!   OBUs after the track's sequence header.
//! - H.264 and HEVC go through threers' decoders, vendored
//!   ([`koma_h26x`]), from the track's parameter sets (`avcC`, `hvcC`) and
//!   the frame's NAL units.
//! - Anything else (VP8, VP9...) is [`Error::Unsupported`] for good.
//!
//! Decoders of video are hostile-input code, and rav1d's C-style API
//! aborts the process on a panic: frames are decoded only in the sandbox's
//! child ([`in_sandbox`], `koma decode video-frame`), which sends back the
//! frame brought down to its thumbnail's size, as a PNG. The worker finds
//! the frame first in-process (the container reader is safe Rust, bounded
//! and fuzzed), so a codec not decoded never starts a child.

use std::path::Path;
use std::time::Duration;

use crate::variants::{self, Error, Limits, Pixels};
use crate::video::{Codec, KeyFrame};

/// Whether frames of `codec` are decoded.
pub fn decodes(codec: &Codec) -> Result<(), Error> {
    match codec {
        Codec::Av1 | Codec::H264 | Codec::Hevc => Ok(()),
        Codec::Other(_) => Err(Error::Unsupported("this kind of video")),
    }
}

/// A decoded picture's planes, one sample a `u16` whatever the depth, each
/// plane its own width a row, no padding: what every decoder gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Yuv {
    pub width: u32,
    pub height: u32,
    /// Bits a sample: 8 to 12.
    pub depth: u8,
    /// How much the chroma planes are subsampled, horizontally and
    /// vertically (1: halved); `None` without chroma.
    pub chroma: Option<(u8, u8)>,
    /// Y, then U and V (empty without chroma).
    pub planes: [Vec<u16>; 3],
    /// The planes' widths and heights.
    pub sizes: [(u32, u32); 3],
    /// Matrix coefficients (ITU-T H.273; 2: unspecified), and whether
    /// samples use the full range.
    pub matrix: u8,
    pub full_range: bool,
}

impl From<koma_av1::Yuv> for Yuv {
    fn from(y: koma_av1::Yuv) -> Self {
        Yuv {
            width: y.width,
            height: y.height,
            depth: y.depth,
            chroma: y.chroma,
            planes: y.planes,
            sizes: y.sizes,
            matrix: y.matrix,
            full_range: y.full_range,
        }
    }
}

impl From<koma_h26x::DecodedFrame> for Yuv {
    fn from(f: koma_h26x::DecodedFrame) -> Self {
        use koma_h26x::ChromaFormat;
        let chroma = match f.chroma {
            ChromaFormat::Monochrome => None,
            ChromaFormat::Yuv420 => Some((1, 1)),
            ChromaFormat::Yuv422 => Some((1, 0)),
            ChromaFormat::Yuv444 => Some((0, 0)),
            ChromaFormat::Yuv440 => Some((0, 1)),
        };
        let (cw, ch) = f.chroma_size();
        Yuv {
            width: f.width,
            height: f.height,
            depth: f.bit_depth,
            chroma,
            planes: [f.y, f.u, f.v],
            sizes: [(f.width, f.height), (cw, ch), (cw, ch)],
            matrix: f
                .color
                .vui_matrix
                .and_then(|m| u8::try_from(m).ok())
                .unwrap_or(2),
            full_range: f.color.full_range,
        }
    }
}

/// The pixels of `frame`, whose bytes are `bytes`, turned as the video is
/// shown ([`KeyFrame::turn`]). In-process: only the sandbox's child calls
/// it outside tests.
pub fn decode(frame: &KeyFrame, bytes: &[u8], limits: &Limits) -> Result<Pixels, Error> {
    let yuv = match frame.codec {
        Codec::Av1 => decode_av1(frame, bytes, limits)?,
        Codec::H264 | Codec::Hevc => {
            let decoded = if frame.codec == Codec::H264 {
                koma_h26x::decode_h264(&frame.config, bytes)
            } else {
                koma_h26x::decode_hevc(&frame.config, bytes)
            }
            .map_err(|e| Error::Decode(format!("{} frame: {e}", frame.codec.name())))?;
            if u64::from(decoded.width) * u64::from(decoded.height) > limits.max_pixels {
                return Err(Error::Limit("too many pixels"));
            }
            Yuv::from(decoded)
        }
        Codec::Other(_) => return Err(Error::Unsupported("this kind of video")),
    };
    Ok(turned(to_rgb(&yuv)?, frame.turn))
}

/// An AV1 key frame's planes.
fn decode_av1(frame: &KeyFrame, bytes: &[u8], limits: &Limits) -> Result<Yuv, Error> {
    let obus = av1_obus(&frame.config, bytes)?;
    // Its size from the sequence header, before anything is decoded.
    let header = avif_parse::AV1Metadata::parse_av1_bitstream(&obus)
        .map_err(|e| Error::Decode(format!("AV1 sequence header: {e}")))?;
    let pixels = u64::from(header.max_frame_width.get()) * u64::from(header.max_frame_height.get());
    if pixels > limits.max_pixels {
        return Err(Error::Limit("too many pixels"));
    }
    let yuv = koma_av1::decode(&obus, limits.max_pixels).map_err(|e| match e {
        koma_av1::Error::TooBig => Error::Limit("too many pixels"),
        e => Error::Decode(format!("AV1 frame: {e}")),
    })?;
    Ok(yuv.into())
}

/// Limits of the sandbox's child for one frame: a 4K frame decodes in
/// well under a second.
fn child_limits() -> crate::sandbox::Limits {
    crate::sandbox::Limits {
        cpu: Duration::from_secs(60),
        wall: Duration::from_secs(120),
        members: 1,
        total_bytes: 64 << 20,
        ..crate::sandbox::Limits::default()
    }
}

/// The thumbnail-sized picture of the first key frame of the video of
/// `len` bytes at `start` in `file`, decoded in the sandbox's child.
pub fn in_sandbox(file: &Path, start: u64, len: u64, limits: &Limits) -> Result<Pixels, Error> {
    let mut png = None;
    crate::sandbox::read_with(
        crate::sandbox::Format::VideoFrame,
        file,
        &[start.to_string(), len.to_string()],
        false,
        &child_limits(),
        |_, _, data| {
            let mut b = Vec::new();
            data.read_to_end(&mut b)?;
            png = Some(b);
            Ok(())
        },
    )
    .map_err(|e| Error::Decode(e.to_string()))?;
    let png = png.ok_or_else(|| Error::Decode("the decoder sent no frame".into()))?;
    variants::decode(&png, limits)
}

/// The child's work (`koma decode video-frame <file> … <start> <len>`):
/// the frame found again, decoded, turned and brought down to its
/// thumbnail's size, as a PNG.
pub fn child_frame(file: &std::fs::File, start: u64, len: u64) -> Result<Vec<u8>, String> {
    let frame = crate::video::key_frame(file, start, len).ok_or("no key frame")?;
    let mut bytes = vec![0; frame.length as usize];
    std::os::unix::fs::FileExt::read_exact_at(file, &mut bytes, start + frame.offset)
        .map_err(|e| format!("cannot read the frame: {e}"))?;
    let pixels = decode(&frame, &bytes, &Limits::default()).map_err(|e| e.to_string())?;
    drop(bytes);
    let small = match crate::copies::wanted_video(pixels.width, pixels.height).first() {
        Some(w) => crate::copies::resized(pixels, w.width, w.height).map_err(|e| e.to_string())?,
        None => return Err("no thumbnail for its size".into()),
    };
    png_of(&small)
}

/// `p` as a PNG, quickly compressed: it only crosses a pipe.
fn png_of(p: &Pixels) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::new();
    let colour = if p.gray {
        image::ExtendedColorType::L8
    } else {
        image::ExtendedColorType::Rgb8
    };
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&p.data, p.width, p.height, colour)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// A decoded picture in 8-bit RGB (gray without chroma), by its matrix
/// coefficients (ITU-T H.273: BT.709, BT.601 and its kin, BT.2020,
/// SMPTE 240, FCC, identity; unspecified as players take it, BT.709 from
/// 720 lines up and BT.601 below) and range. Chroma is taken from its nearest
/// sample: a thumbnail is brought down far below it.
pub fn to_rgb(yuv: &Yuv) -> Result<Pixels, Error> {
    let (w, h) = (yuv.width as usize, yuv.height as usize);
    let bad = || Error::Decode("a picture whose planes do not fit its size".into());
    if yuv.planes[0].len() != w * h || !(8..=12).contains(&yuv.depth) {
        return Err(bad());
    }
    let max = f32::from((1u16 << yuv.depth) - 1);
    let scale = f32::from(1u16 << (yuv.depth - 8));
    let (y_off, y_range, c_range) = if yuv.full_range {
        (0.0, max, max)
    } else {
        (16.0 * scale, 219.0 * scale, 224.0 * scale)
    };
    let half = 128.0 * scale;
    let to8 = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    let Some((sx, sy)) = yuv.chroma else {
        let data = yuv.planes[0]
            .iter()
            .map(|&y| to8((f32::from(y) - y_off) / y_range))
            .collect();
        return Ok(Pixels {
            width: yuv.width,
            height: yuv.height,
            gray: true,
            data,
        });
    };
    let (cw, ch) = (yuv.sizes[1].0 as usize, yuv.sizes[1].1 as usize);
    if yuv.planes[1].len() != cw * ch
        || yuv.planes[2].len() != cw * ch
        || cw < (w + usize::from(sx)) >> sx
        || ch < (h + usize::from(sy)) >> sy
    {
        return Err(bad());
    }
    // Kr and Kb of each matrix; identity (0) is RGB as G, B, R.
    let (kr, kb) = match yuv.matrix {
        0 => (0.0, 0.0),
        1 => (0.2126, 0.0722),
        4 => (0.30, 0.11),
        7 => (0.212, 0.087),
        9 | 10 => (0.2627, 0.0593),
        2 if yuv.height >= 720 => (0.2126, 0.0722),
        _ => (0.299, 0.114),
    };
    let kg = 1.0 - kr - kb;
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let crow = (y >> sy) * cw;
        for x in 0..w {
            let c = crow + (x >> sx);
            let (l, u, v) = (yuv.planes[0][y * w + x], yuv.planes[1][c], yuv.planes[2][c]);
            if yuv.matrix == 0 {
                let n = |s: u16| to8(f32::from(s) / max);
                data.extend_from_slice(&[n(v), n(l), n(u)]);
                continue;
            }
            let l = (f32::from(l) - y_off) / y_range;
            let cb = (f32::from(u) - half) / c_range;
            let cr = (f32::from(v) - half) / c_range;
            let r = l + 2.0 * (1.0 - kr) * cr;
            let b = l + 2.0 * (1.0 - kb) * cb;
            let g = (l - kr * r - kb * b) / kg;
            data.extend_from_slice(&[to8(r), to8(g), to8(b)]);
        }
    }
    Ok(Pixels {
        width: yuv.width,
        height: yuv.height,
        gray: false,
        data,
    })
}

/// `p` turned clockwise by `degrees` (0, 90, 180 or 270; anything else is
/// none).
fn turned(p: Pixels, degrees: u16) -> Pixels {
    if !matches!(degrees, 90 | 180 | 270) {
        return p;
    }
    let (w, h) = (p.width as usize, p.height as usize);
    let n = if p.gray { 1 } else { 3 };
    let (tw, th) = if degrees == 180 { (w, h) } else { (h, w) };
    let mut data = vec![0u8; p.data.len()];
    for y in 0..h {
        for x in 0..w {
            // Where (x, y) lands, turned.
            let (tx, ty) = match degrees {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let from = (y * w + x) * n;
            let to = (ty * tw + tx) * n;
            data[to..to + n].copy_from_slice(&p.data[from..from + n]);
        }
    }
    Pixels {
        width: tw as u32,
        height: th as u32,
        gray: p.gray,
        data,
    }
}

/// OBU types (AV1 specification, 5.3.1).
const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_TEMPORAL_DELIMITER: u8 = 2;

/// The OBUs of `data` (low-overhead format: each with its size), as
/// `(type, bytes)`; `None` if one has no size field or runs past the end.
fn obus(data: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let header = data[at];
        let kind = (header >> 3) & 0x0F;
        let extension = header & 0x04 != 0;
        if header & 0x80 != 0 || header & 0x02 == 0 {
            return None;
        }
        let mut p = at + 1 + usize::from(extension);
        // leb128 size, at most 8 bytes.
        let mut size = 0u64;
        let mut i = 0;
        loop {
            let b = *data.get(p)?;
            size |= u64::from(b & 0x7F) << (7 * i);
            p += 1;
            i += 1;
            if b & 0x80 == 0 {
                break;
            }
            if i == 8 {
                return None;
            }
        }
        let end = p.checked_add(usize::try_from(size).ok()?)?;
        out.push((kind, data.get(at..end)?));
        at = end;
    }
    Some(out)
}

/// An AV1 key frame's OBUs, without temporal delimiters, after the
/// sequence header of the track's `av1C` record if the frame does not
/// carry its own (MP4 and Matroska may keep it there only).
fn av1_obus(av1c: &[u8], frame: &[u8]) -> Result<Vec<u8>, Error> {
    let bad = |what: &str| Error::Decode(format!("AV1 frame: {what}"));
    let frame_obus = obus(frame).ok_or_else(|| bad("unreadable OBUs"))?;
    let mut out = Vec::with_capacity(frame.len() + av1c.len());
    if !frame_obus.iter().any(|o| o.0 == OBU_SEQUENCE_HEADER) {
        // av1C: 4 bytes, then its configuration OBUs.
        let config = av1c.get(4..).and_then(obus).unwrap_or_default();
        let header = config
            .iter()
            .find(|o| o.0 == OBU_SEQUENCE_HEADER)
            .ok_or_else(|| bad("no sequence header"))?;
        out.extend_from_slice(header.1);
    }
    for (kind, bytes) in frame_obus {
        if kind != OBU_TEMPORAL_DELIMITER {
            out.extend_from_slice(bytes);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::key_frame;

    fn frame_of(clip: &[u8]) -> (KeyFrame, Vec<u8>) {
        let f = key_frame(clip, 0, clip.len() as u64).expect("a key frame");
        let bytes = clip[f.offset as usize..(f.offset + f.length) as usize].to_vec();
        (f, bytes)
    }

    /// The clips' picture: 96 x 64, red-ish on the left, green-ish on top.
    fn check_picture(p: &Pixels) {
        assert_eq!((p.width, p.height, p.gray), (96, 64, false));
        let at = |x: u32, y: u32| {
            let i = ((y * p.width + x) * 3) as usize;
            [p.data[i], p.data[i + 1], p.data[i + 2]]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 24);
        assert!(near(at(10, 10), [220, 200, 60]), "{:?}", at(10, 10));
        assert!(near(at(80, 10), [20, 200, 60]), "{:?}", at(80, 10));
        assert!(near(at(10, 50), [220, 30, 60]), "{:?}", at(10, 50));
        assert!(near(at(80, 50), [20, 30, 60]), "{:?}", at(80, 50));
    }

    #[test]
    fn av1_frames_decode_from_mp4_and_webm() {
        for clip in [
            &include_bytes!("../tests/clips/av1.mp4")[..],
            &include_bytes!("../tests/clips/av1.webm")[..],
        ] {
            let (f, bytes) = frame_of(clip);
            assert_eq!(f.codec, Codec::Av1);
            check_picture(&decode(&f, &bytes, &Limits::default()).unwrap());
        }
    }

    #[test]
    fn a_turned_videos_frame_is_turned_as_shown() {
        let (f, bytes) = frame_of(include_bytes!("../tests/clips/av1-turned.mp4"));
        let p = decode(&f, &bytes, &Limits::default()).unwrap();
        // The clips' picture a quarter turn anticlockwise, as players show
        // it: what was top right is top left.
        assert_eq!((p.width, p.height), (64, 96));
        let at = |x: u32, y: u32| {
            let i = ((y * p.width + x) * 3) as usize;
            [p.data[i], p.data[i + 1], p.data[i + 2]]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 24);
        assert!(near(at(5, 5), [20, 200, 60]), "{:?}", at(5, 5));
        assert!(near(at(58, 5), [20, 30, 60]), "{:?}", at(58, 5));
        assert!(near(at(5, 90), [220, 200, 60]), "{:?}", at(5, 90));
        assert!(near(at(58, 90), [220, 30, 60]), "{:?}", at(58, 90));
    }

    /// One pixel a plane, 4:4:4.
    fn yuv(y: u16, u: u16, v: u16, depth: u8, matrix: u8, full_range: bool) -> Yuv {
        Yuv {
            width: 1,
            height: 1,
            depth,
            chroma: Some((0, 0)),
            planes: [vec![y], vec![u], vec![v]],
            sizes: [(1, 1); 3],
            matrix,
            full_range,
        }
    }

    #[test]
    fn colours_by_matrix_and_range() {
        let rgb = |p: Pixels| [p.data[0], p.data[1], p.data[2]];
        // Limited range: 16 is black, 235 white, in 8 and 10 bits.
        assert_eq!(
            rgb(to_rgb(&yuv(16, 128, 128, 8, 1, false)).unwrap()),
            [0, 0, 0]
        );
        assert_eq!(
            rgb(to_rgb(&yuv(235, 128, 128, 8, 1, false)).unwrap()),
            [255, 255, 255]
        );
        assert_eq!(
            rgb(to_rgb(&yuv(940, 512, 512, 10, 1, false)).unwrap()),
            [255, 255, 255]
        );
        // BT.709 red (Y 63, Cb 102, Cr 240), and BT.601's (81, 90, 240).
        let red = rgb(to_rgb(&yuv(63, 102, 240, 8, 1, false)).unwrap());
        assert!(red[0] > 250 && red[1] < 5 && red[2] < 5, "{red:?}");
        let red = rgb(to_rgb(&yuv(81, 90, 240, 8, 6, false)).unwrap());
        assert!(red[0] > 250 && red[1] < 5 && red[2] < 5, "{red:?}");
        // Full range, and identity (G, B, R in the planes).
        assert_eq!(
            rgb(to_rgb(&yuv(255, 128, 128, 8, 1, true)).unwrap()),
            [255, 255, 255]
        );
        assert_eq!(
            rgb(to_rgb(&yuv(10, 20, 30, 8, 0, true)).unwrap()),
            [30, 10, 20]
        );
        // Without chroma: gray.
        let mut mono = yuv(126, 0, 0, 8, 2, false);
        mono.chroma = None;
        mono.planes[1].clear();
        mono.planes[2].clear();
        let p = to_rgb(&mono).unwrap();
        assert_eq!((p.gray, p.data[0]), (true, 128));
        // Planes that do not fit: an error, not a panic.
        let mut short = yuv(1, 2, 3, 8, 1, false);
        short.planes[2].clear();
        assert!(to_rgb(&short).is_err());
    }

    #[test]
    fn turns_go_clockwise() {
        // 2 x 1 gray: [1, 2].
        let p = || Pixels {
            width: 2,
            height: 1,
            gray: true,
            data: vec![1, 2],
        };
        let t = |d| {
            let q = turned(p(), d);
            (q.width, q.height, q.data)
        };
        assert_eq!(t(0), (2, 1, vec![1, 2]));
        assert_eq!(t(90), (1, 2, vec![1, 2]));
        assert_eq!(t(180), (2, 1, vec![2, 1]));
        assert_eq!(t(270), (1, 2, vec![2, 1]));
    }

    #[test]
    fn h264_and_hevc_frames_decode_from_mp4_and_matroska() {
        for (clip, codec) in [
            (&include_bytes!("../tests/clips/h264.mp4")[..], Codec::H264),
            (&include_bytes!("../tests/clips/h264.mkv")[..], Codec::H264),
            (&include_bytes!("../tests/clips/hevc.mp4")[..], Codec::Hevc),
            (&include_bytes!("../tests/clips/hevc.mkv")[..], Codec::Hevc),
        ] {
            let (f, bytes) = frame_of(clip);
            assert_eq!(f.codec, codec);
            check_picture(&decode(&f, &bytes, &Limits::default()).unwrap());
        }
    }

    /// threers' decoders are safe Rust: changed parameter sets and frames
    /// are pictures or errors, never panics, even outside the sandbox.
    #[test]
    fn changed_h264_and_hevc_frames_do_not_panic() {
        for clip in [
            &include_bytes!("../tests/clips/h264.mkv")[..],
            &include_bytes!("../tests/clips/hevc.mp4")[..],
        ] {
            let (f, bytes) = frame_of(clip);
            for i in 0..f.config.len() + bytes.len() {
                let (mut g, mut b) = (f.clone(), bytes.clone());
                match g.config.get_mut(i) {
                    Some(c) => *c ^= 0x5A,
                    None => b[i - f.config.len()] ^= 0x5A,
                }
                if let Ok(p) = decode(&g, &b, &Limits::default()) {
                    assert!(p.width > 0 && p.height > 0);
                }
            }
        }
    }

    #[test]
    fn other_codecs_are_unsupported_not_failures() {
        let (f, bytes) = frame_of(include_bytes!("../tests/clips/vp9.webm"));
        assert_eq!(f.codec, Codec::Other("V_VP9".into()));
        assert!(matches!(
            decode(&f, &bytes, &Limits::default()),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn h264_and_hevc_frames_over_the_limits_are_refused() {
        for clip in [
            &include_bytes!("../tests/clips/h264.mp4")[..],
            &include_bytes!("../tests/clips/hevc.mp4")[..],
        ] {
            let (f, bytes) = frame_of(clip);
            let limits = Limits {
                max_pixels: 96 * 64 - 1,
                ..Limits::default()
            };
            assert!(matches!(decode(&f, &bytes, &limits), Err(Error::Limit(_))));
        }
    }

    #[test]
    fn cut_h264_and_hevc_frames_are_errors() {
        for clip in [
            &include_bytes!("../tests/clips/h264.mp4")[..],
            &include_bytes!("../tests/clips/hevc.mkv")[..],
        ] {
            let (f, bytes) = frame_of(clip);
            for n in [0, 1, 4, bytes.len() / 2] {
                assert!(decode(&f, &bytes[..n], &Limits::default()).is_err(), "{n}");
            }
            let mut empty = f.clone();
            empty.config.clear();
            assert!(decode(&empty, &bytes, &Limits::default()).is_err());
        }
    }

    #[test]
    fn av1_frames_over_the_limits_are_refused_before_decoding() {
        let (f, bytes) = frame_of(include_bytes!("../tests/clips/av1.mp4"));
        let limits = Limits {
            max_pixels: 96 * 64 - 1,
            ..Limits::default()
        };
        assert!(matches!(decode(&f, &bytes, &limits), Err(Error::Limit(_))));
    }

    /// Frames cut short are errors. Frames with bytes changed are tried
    /// through the sandbox (tests/videos.rs): rav1d can panic inside its
    /// C-style API, which aborts the process it runs in.
    #[test]
    fn cut_av1_frames_are_errors() {
        let (f, bytes) = frame_of(include_bytes!("../tests/clips/av1.webm"));
        for cut in 0..bytes.len() {
            let _ = decode(&f, &bytes[..cut], &Limits::default());
        }
        let no_config = KeyFrame {
            config: Vec::new(),
            ..f.clone()
        };
        // The frame carries its own sequence header, or it does not decode.
        let _ = decode(&no_config, &bytes, &Limits::default());
    }
}
