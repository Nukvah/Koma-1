//! A video's first key frame as pixels, for its thumbnail
//! (docs/video-thumbnails.md). [`crate::video::key_frame`] reads the
//! frame's bytes; this decodes them alone, which needs no other frame.
//!
//! - AV1 goes through av1-tracer, from the frame's OBUs after the track's
//!   sequence header; H.264 through r264-tracer, HEVC through r265-tracer,
//!   VP8 and VP9 through vpx-tracer: Rust, on one thread.
//! - Anything else is [`Error::Unsupported`] for good.
//!
//! Decoders of video are hostile-input code: frames are decoded only in the
//! sandbox's child ([`in_sandbox`], `koma decode video-frame`), which sends back the
//! frame brought down to its thumbnail's size, as a PNG. The worker reads
//! the codec first in-process (the container readers are safe Rust), so a
//! codec not decoded never starts a child.

use std::path::Path;
use std::time::Duration;

use crate::variants::{self, Error, Limits, Pixels};
use crate::video::{Codec, KeyFrame};

/// A video no frame of which is decoded. Its words are kept in the catalogue:
/// those left with "this kind of video" are from before VP8, VP9 and
/// fragmented MP4 were read, and are tried again (`VIDEOS_NEEDING`).
pub const UNSUPPORTED: Error = Error::Unsupported("another kind of video");

/// Whether frames of `codec` are decoded.
pub fn decodes(codec: &Codec) -> Result<(), Error> {
    match codec {
        Codec::Av1 | Codec::H264 | Codec::Hevc | Codec::Vp8 | Codec::Vp9 => Ok(()),
        Codec::Other(_) => Err(UNSUPPORTED),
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

/// The pixels of `frame`, turned as the video is shown
/// ([`KeyFrame::turn`]). In-process: only the sandbox's child calls it
/// outside tests.
pub fn decode(frame: &KeyFrame, limits: &Limits) -> Result<Pixels, Error> {
    let yuv = match frame.codec {
        Codec::Av1 => decode_av1(frame, limits)?,
        Codec::H264 => decode_h264(frame, limits)?,
        Codec::Hevc => decode_hevc(frame, limits)?,
        Codec::Vp8 | Codec::Vp9 => decode_vpx(frame, limits)?,
        Codec::Other(_) => return Err(UNSUPPORTED),
    };
    Ok(turned(to_rgb(&yuv)?, frame.turn))
}

/// Refuses a picture over [`Limits::max_pixels`].
fn check_size(width: usize, height: usize, limits: &Limits) -> Result<(), Error> {
    if width as u64 * height as u64 > limits.max_pixels {
        return Err(Error::Limit("too many pixels"));
    }
    Ok(())
}

/// A plane of `depth` bits a sample brought to `to` bits.
fn to_depth(plane: &mut [u16], depth: u8, to: u8) {
    match depth.cmp(&to) {
        std::cmp::Ordering::Less => plane.iter_mut().for_each(|s| *s <<= to - depth),
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Greater => plane.iter_mut().for_each(|s| *s >>= depth - to),
    }
}

/// An H.264 track's sequence parameter set: the first in its `avcC` record,
/// or, if that has none, in the frame.
fn h264_header(avcc: &[u8], frame: &[u8]) -> Option<r264_tracer::sps::Sps> {
    use r264_tracer::nal::{NalType, NalUnit};
    let mut unit = None;
    if avcc.get(5)? & 0x1F > 0 {
        let length = usize::from(u16::from_be_bytes([*avcc.get(6)?, *avcc.get(7)?]));
        unit = NalUnit::parse(avcc.get(8..8 + length)?).ok();
    } else {
        let length_size = usize::from(avcc[4] & 3) + 1;
        let mut rest = frame;
        while unit.is_none() {
            let (u, after) = next_unit(rest, length_size)?;
            rest = after;
            unit = NalUnit::parse(u).ok().filter(|u| u.kind == NalType::Sps);
        }
    }
    r264_tracer::sps::Sps::parse(&unit?.rbsp).ok()
}

/// The first NAL unit of `data`, each after its length of `length_size`
/// bytes, and what follows it; `None` at the end or if it is cut.
fn next_unit(data: &[u8], length_size: usize) -> Option<(&[u8], &[u8])> {
    let (length, rest) = data.split_at_checked(length_size)?;
    let length = length.iter().fold(0, |n, &b| n << 8 | usize::from(b));
    rest.split_at_checked(length)
}

/// An H.264 key frame's planes.
fn decode_h264(frame: &KeyFrame, limits: &Limits) -> Result<Yuv, Error> {
    let error = |e: r264_tracer::Error| Error::Decode(format!("H.264 frame: {e}"));
    let bad = |what: &str| Error::Decode(format!("H.264 frame: {what}"));
    // Its size and its colours, which the decoder does not hand on.
    let header =
        h264_header(&frame.config, &frame.data).ok_or_else(|| bad("no sequence header"))?;
    let width = header.pic_width_in_mbs as usize * 16;
    check_size(width, header.frame_height_in_mbs() as usize * 16, limits)?;
    let mut decoder = r264_tracer::Decoder::new();
    decoder.configure(&frame.config).map_err(error)?;
    decoder.decode_sample(&frame.data, None).map_err(error)?;
    decoder.flush();
    let picture = decoder.next_frame().ok_or_else(|| bad("no picture"))?;
    drop(decoder);
    if picture.is_damaged() {
        return Err(bad("damaged"));
    }
    // One in the frame's own bytes may ask for another size.
    check_size(picture.width(), picture.height(), limits)?;
    let depth = picture.bit_depth(0);
    let gray = header.chroma_array_type() == 0;
    let mut planes: [Vec<u16>; 3] = Default::default();
    let mut sizes = [(0, 0); 3];
    for n in 0..if gray { 1 } else { 3 } {
        let (w, h) = picture.plane_size(n);
        let mut plane = Vec::with_capacity(w * h);
        if let Some(rows) = picture.rows(n) {
            rows.for_each(|row| plane.extend(row.iter().map(|&s| u16::from(s))));
        } else if let Some(rows) = picture.rows_16(n) {
            rows.for_each(|row| plane.extend_from_slice(row));
        }
        to_depth(&mut plane, picture.bit_depth(n), depth);
        planes[n] = plane;
        sizes[n] = (w as u32, h as u32);
    }
    let vui = header.vui.unwrap_or_default();
    Ok(Yuv {
        width: picture.width() as u32,
        height: picture.height() as u32,
        depth,
        chroma: match picture.chroma_format() {
            _ if gray => None,
            r264_tracer::ChromaFormat::Yuv420 => Some((1, 1)),
            r264_tracer::ChromaFormat::Yuv422 => Some((1, 0)),
            _ => return Err(bad("chroma format")),
        },
        planes,
        sizes,
        matrix: vui.colour_description.map_or(2, |c| c.matrix_coefficients),
        full_range: vui.video_full_range_flag,
    })
}

/// The parameter sets in an `hvcC` record, and how many bytes the length
/// before each NAL unit takes.
fn hevc_config(hvcc: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    let (head, mut rest) = hvcc.split_at_checked(23)?;
    let mut take = |n: usize| {
        let (taken, after) = rest.split_at_checked(n)?;
        rest = after;
        Some(taken)
    };
    let mut sets = Vec::new();
    // Arrays of NAL units of one type each.
    for _ in 0..head[22] {
        let count = take(3)?;
        for _ in 0..u16::from_be_bytes([count[1], count[2]]) {
            let length = take(2)?;
            sets.push(take(usize::from(u16::from_be_bytes([
                length[0], length[1],
            ])))?);
        }
    }
    Some((sets, usize::from(head[21] & 3) + 1))
}

/// An HEVC key frame's planes.
fn decode_hevc(frame: &KeyFrame, limits: &Limits) -> Result<Yuv, Error> {
    use r265_tracer::ChromaFormat as C;
    let error = |e| match e {
        r265_tracer::Error::TooLarge => Error::Limit("too many pixels"),
        e => Error::Decode(format!("HEVC frame: {e}")),
    };
    let bad = |what: &str| Error::Decode(format!("HEVC frame: {what}"));
    let (sets, length_size) =
        hevc_config(&frame.config).ok_or_else(|| bad("the configuration record is cut"))?;
    let mut options = r265_tracer::Options::default();
    options.max_pixels = usize::try_from(limits.max_pixels).unwrap_or(usize::MAX);
    let mut decoder = r265_tracer::Decoder::new(options);
    for set in sets {
        decoder.push_nal(set).map_err(error)?;
    }
    let mut rest = &frame.data[..];
    while !rest.is_empty() {
        let unit;
        (unit, rest) = next_unit(rest, length_size).ok_or_else(|| bad("a NAL unit is cut"))?;
        if !unit.is_empty() {
            decoder.push_nal(unit).map_err(error)?;
        }
    }
    decoder.flush();
    let picture = decoder.next_frame().ok_or_else(|| bad("no picture"))?;
    drop(decoder);
    if picture.damaged {
        return Err(bad("damaged"));
    }
    let depth = |bits: u32| u8::try_from(bits).map_err(|_| bad("bit depth"));
    let luma = depth(picture.bit_depth_luma)?;
    let chroma = depth(picture.bit_depth_chroma)?;
    let mut planes: [Vec<u16>; 3] = Default::default();
    let mut sizes = [(0, 0); 3];
    for (n, mut plane) in picture.planes.into_iter().take(3).enumerate() {
        if n > 0 {
            to_depth(&mut plane.data, chroma, luma);
        }
        sizes[n] = (plane.width as u32, plane.height as u32);
        planes[n] = plane.data;
    }
    Ok(Yuv {
        width: picture.width as u32,
        height: picture.height as u32,
        depth: luma,
        chroma: match picture.chroma {
            C::Monochrome => None,
            C::Yuv420 => Some((1, 1)),
            C::Yuv422 => Some((1, 0)),
            C::Yuv444 => Some((0, 0)),
        },
        planes,
        sizes,
        matrix: picture
            .color
            .and_then(|c| u8::try_from(c.matrix).ok())
            .unwrap_or(2),
        full_range: picture.color.is_some_and(|c| c.full_range),
    })
}

/// A VP8 or VP9 key frame's planes.
fn decode_vpx(frame: &KeyFrame, limits: &Limits) -> Result<Yuv, Error> {
    use vpx_tracer::{ChromaLayout, ColorSpace, vp8, vp9};
    let name = frame.codec.name();
    let bad = |what: &str| Error::Decode(format!("{name} frame: {what}"));
    // The size is checked by the decoder, before it takes memory for it.
    let most = usize::try_from(limits.max_pixels).unwrap_or(usize::MAX);
    let pictures = if frame.codec == Codec::Vp8 {
        let mut decoder = vp8::Decoder::new();
        decoder.set_max_samples(most);
        decoder.decode(&frame.data)
    } else {
        let mut decoder = vp9::Decoder::new();
        decoder.set_threads(1);
        decoder.set_max_samples(most);
        decoder.decode(&frame.data)
    };
    let picture = pictures
        .map_err(|e| bad(&e.to_string()))?
        .pop()
        .ok_or_else(|| bad("no picture"))?;
    let mut planes: [Vec<u16>; 3] = Default::default();
    let mut sizes = [(0, 0); 3];
    for (n, plane) in picture.planes().take(3).enumerate() {
        let mut samples = Vec::with_capacity(plane.width() * plane.height());
        plane.rows().for_each(|row| samples.extend_from_slice(row));
        sizes[n] = (plane.width() as u32, plane.height() as u32);
        planes[n] = samples;
    }
    Ok(Yuv {
        width: picture.width() as u32,
        height: picture.height() as u32,
        depth: picture.bit_depth(),
        chroma: Some(match picture.layout() {
            ChromaLayout::Yuv420 => (1, 1),
            ChromaLayout::Yuv422 => (1, 0),
            ChromaLayout::Yuv440 => (0, 1),
            ChromaLayout::Yuv444 => (0, 0),
            _ => return Err(bad("chroma layout")),
        }),
        planes,
        sizes,
        matrix: match picture.color_space() {
            // VP8 has one bit for this, which says BT.601 whatever it holds.
            _ if frame.codec == Codec::Vp8 => 2,
            ColorSpace::Srgb => 0,
            ColorSpace::Bt709 => 1,
            ColorSpace::Bt601 | ColorSpace::Smpte170 => 6,
            ColorSpace::Smpte240 => 7,
            ColorSpace::Bt2020 => 9,
            _ => 2,
        },
        full_range: picture.full_range(),
    })
}

/// An AV1 key frame's planes.
fn decode_av1(frame: &KeyFrame, limits: &Limits) -> Result<Yuv, Error> {
    use av1_tracer::ChromaLayout;
    let bad = |what: &str| Error::Decode(format!("AV1 frame: {what}"));
    let obus = av1_obus(&frame.config, &frame.data)?;
    // Its size from the sequence header, before anything is decoded.
    let header = av1_tracer::read_info(&obus).map_err(|e| bad(&e.to_string()))?;
    if u64::from(header.max_width) * u64::from(header.max_height) > limits.max_pixels {
        return Err(Error::Limit("too many pixels"));
    }
    let mut decoder = av1_tracer::Decoder::new();
    decoder.set_threads(1);
    decoder.set_max_samples(usize::try_from(limits.max_pixels).unwrap_or(usize::MAX));
    let pictures = decoder.decode(&obus).map_err(|e| match e {
        av1_tracer::DecodeError::TooLarge => Error::Limit("too many pixels"),
        e => bad(&e.to_string()),
    })?;
    let picture = pictures
        .into_iter()
        .next()
        .ok_or_else(|| bad("no picture"))?;
    drop(decoder);
    let mut planes: [Vec<u16>; 3] = Default::default();
    let mut sizes = [(0, 0); 3];
    for (n, plane) in picture.planes().take(3).enumerate() {
        let mut samples = Vec::with_capacity(plane.width() * plane.height());
        // 8-bit samples as the bytes they are: `rows` would keep a second,
        // wider copy of the plane.
        if let Some(rows) = plane.rows_of_bytes() {
            rows.for_each(|row| samples.extend(row.iter().map(|&b| u16::from(b))));
        } else {
            plane.rows().for_each(|row| samples.extend_from_slice(row));
        }
        sizes[n] = (plane.width() as u32, plane.height() as u32);
        planes[n] = samples;
    }
    let color = picture.color();
    Ok(Yuv {
        width: picture.width() as u32,
        height: picture.height() as u32,
        depth: picture.bit_depth(),
        chroma: match picture.layout() {
            ChromaLayout::Monochrome => None,
            ChromaLayout::Yuv420 => Some((1, 1)),
            ChromaLayout::Yuv422 => Some((1, 0)),
            ChromaLayout::Yuv444 => Some((0, 0)),
        },
        planes,
        sizes,
        matrix: color.matrix,
        full_range: color.full_range,
    })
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
    let pixels = decode(&frame, &Limits::default()).map_err(|e| e.to_string())?;
    drop(frame);
    let small = match crate::copies::wanted_video(pixels.width, pixels.height).first() {
        Some(w) => crate::copies::resized(pixels, w.width, w.height).map_err(|e| e.to_string())?,
        None => return Err("no thumbnail for its size".into()),
    };
    png_of(&small)
}

/// `p` as a PNG, quickly compressed: it only crosses a pipe.
fn png_of(p: &Pixels) -> Result<Vec<u8>, String> {
    variants::encode_png(p.width, p.height, p.gray, &p.data, png_tracer::Effort::Fast)
        .map_err(|e| e.to_string())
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

    fn frame_of(clip: &[u8]) -> KeyFrame {
        key_frame(clip, 0, clip.len() as u64).expect("a key frame")
    }

    /// `f` with only the first `n` bytes of its data.
    fn cut(f: &KeyFrame, n: usize) -> KeyFrame {
        KeyFrame {
            data: f.data[..n].to_vec(),
            ..f.clone()
        }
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
            let f = frame_of(clip);
            assert_eq!(f.codec, Codec::Av1);
            check_picture(&decode(&f, &Limits::default()).unwrap());
        }
    }

    #[test]
    fn a_turned_videos_frame_is_turned_as_shown() {
        let f = frame_of(include_bytes!("../tests/clips/av1-turned.mp4"));
        let p = decode(&f, &Limits::default()).unwrap();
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
    fn frames_decode_from_every_container() {
        for (clip, codec) in [
            (&include_bytes!("../tests/clips/h264.mp4")[..], Codec::H264),
            (&include_bytes!("../tests/clips/h264.mkv")[..], Codec::H264),
            (&include_bytes!("../tests/clips/hevc.mp4")[..], Codec::Hevc),
            (&include_bytes!("../tests/clips/hevc.mkv")[..], Codec::Hevc),
            (&include_bytes!("../tests/clips/h264.mov")[..], Codec::H264),
            (
                &include_bytes!("../tests/clips/h264-fragments.mp4")[..],
                Codec::H264,
            ),
            // BT.709 in the full range, which only its header says.
            (
                &include_bytes!("../tests/clips/h264-full-range.mp4")[..],
                Codec::H264,
            ),
            // 4:2:2, 10 bits, as some cameras record.
            (
                &include_bytes!("../tests/clips/h264-422.mp4")[..],
                Codec::H264,
            ),
            (&include_bytes!("../tests/clips/vp8.webm")[..], Codec::Vp8),
            (&include_bytes!("../tests/clips/vp9.webm")[..], Codec::Vp9),
        ] {
            let f = frame_of(clip);
            assert_eq!(f.codec, codec);
            check_picture(&decode(&f, &Limits::default()).unwrap());
        }
    }

    /// The tracers are safe Rust: changed parameter sets and frames are
    /// pictures or errors, never panics, even outside the sandbox.
    #[test]
    fn changed_frames_do_not_panic() {
        for clip in [
            &include_bytes!("../tests/clips/h264.mkv")[..],
            &include_bytes!("../tests/clips/hevc.mp4")[..],
            &include_bytes!("../tests/clips/vp8.webm")[..],
            &include_bytes!("../tests/clips/vp9.webm")[..],
        ] {
            let f = frame_of(clip);
            // VP9's configuration is not used.
            let config = match f.codec {
                Codec::Vp8 | Codec::Vp9 => 0,
                _ => f.config.len(),
            };
            for i in 0..config + f.data.len() {
                let mut g = f.clone();
                match i.checked_sub(config) {
                    None => g.config[i] ^= 0x5A,
                    Some(i) => g.data[i] ^= 0x5A,
                }
                let limits = Limits {
                    max_pixels: 1 << 20,
                    ..Limits::default()
                };
                if let Ok(p) = decode(&g, &limits) {
                    assert!(p.width > 0 && p.height > 0);
                }
            }
        }
    }

    #[test]
    fn other_codecs_are_unsupported_not_failures() {
        let f = KeyFrame {
            codec: Codec::Other("V_THEORA".into()),
            ..frame_of(include_bytes!("../tests/clips/vp9.webm"))
        };
        assert_eq!(decode(&f, &Limits::default()).err(), Some(UNSUPPORTED));
        assert_eq!(decodes(&f.codec), Err(UNSUPPORTED));
    }

    #[test]
    fn h264_and_hevc_frames_over_the_limits_are_refused() {
        for clip in [
            &include_bytes!("../tests/clips/h264.mp4")[..],
            &include_bytes!("../tests/clips/hevc.mp4")[..],
        ] {
            let f = frame_of(clip);
            let limits = Limits {
                max_pixels: 96 * 64 - 1,
                ..Limits::default()
            };
            assert!(matches!(decode(&f, &limits), Err(Error::Limit(_))));
        }
    }

    #[test]
    fn cut_h264_and_hevc_frames_are_errors() {
        for clip in [
            &include_bytes!("../tests/clips/h264.mp4")[..],
            &include_bytes!("../tests/clips/hevc.mkv")[..],
        ] {
            let f = frame_of(clip);
            for n in [0, 1, 4, f.data.len() / 2] {
                assert!(decode(&cut(&f, n), &Limits::default()).is_err(), "{n}");
            }
            let mut empty = f.clone();
            empty.config.clear();
            assert!(decode(&empty, &Limits::default()).is_err());
        }
    }

    #[test]
    fn av1_frames_over_the_limits_are_refused_before_decoding() {
        let f = frame_of(include_bytes!("../tests/clips/av1.mp4"));
        let limits = Limits {
            max_pixels: 96 * 64 - 1,
            ..Limits::default()
        };
        assert!(matches!(decode(&f, &limits), Err(Error::Limit(_))));
    }

    /// Frames cut short or with a byte changed are a picture or an error,
    /// never a panic.
    #[test]
    fn cut_and_damaged_av1_frames_do_not_panic() {
        let f = frame_of(include_bytes!("../tests/clips/av1.webm"));
        for n in 0..f.data.len() {
            let _ = decode(&cut(&f, n), &Limits::default());
            let mut damaged = f.clone();
            damaged.data[n] ^= 0x5A;
            let _ = decode(&damaged, &Limits::default());
        }
        let no_config = KeyFrame {
            config: Vec::new(),
            ..f.clone()
        };
        // The frame carries its own sequence header, or it does not decode.
        let _ = decode(&no_config, &Limits::default());
    }
}
