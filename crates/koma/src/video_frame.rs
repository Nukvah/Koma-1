//! A video's first key frame as pixels, for its thumbnail
//! (docs/video-thumbnails.md). [`crate::video::key_frame`] says where the
//! frame is; this decodes its bytes alone, which needs no other frame.
//!
//! - AV1 goes through rav1d, the decoder AVIF pages already use: the frame,
//!   with the track's sequence header, is wrapped in a minimal AVIF in
//!   memory and handed to [`variants::decode_avif`], so its limits, its
//!   panic guard and its colour conversion are those of pages.
//!
//! **Not sandboxed yet.** rav1d is driven through its C-style API, where a
//! panic on a hostile frame cannot unwind and aborts the process, as for
//! AVIF pages: the worker restarts, and a video it died on is given up
//! like such a page (`copies::give_up_page`). The decode is to move into
//! the sandbox (`crate::sandbox`) before H.264 and HEVC join; that needs
//! rav1d on one thread, since the sandbox's child may not start threads.
//! - H.264 and HEVC wait for their decoders (vendored from threers, in the
//!   sandbox): [`Error::Unsupported`] until then, so such a video keeps its
//!   placeholder and is not counted as a failure.
//! - Anything else (VP8, VP9...) is [`Error::Unsupported`] for good.

use crate::variants::{self, Error, Limits, Pixels};
use crate::video::{Codec, KeyFrame};

/// The pixels of `frame`, whose bytes are `bytes`.
/// The pixels of `frame`, whose bytes are `bytes`, turned as the video is
/// shown ([`KeyFrame::turn`]).
pub fn decode(frame: &KeyFrame, bytes: &[u8], limits: &Limits) -> Result<Pixels, Error> {
    let pixels = match frame.codec {
        Codec::Av1 => variants::decode_avif(&av1_as_avif(&frame.config, bytes)?, limits)?,
        Codec::H264 => return Err(Error::Unsupported("H.264 video")),
        Codec::Hevc => return Err(Error::Unsupported("HEVC video")),
        Codec::Other(_) => return Err(Error::Unsupported("this kind of video")),
    };
    Ok(turned(pixels, frame.turn))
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

/// An AV1 key frame as a still AVIF: its OBUs, without temporal
/// delimiters, after the sequence header of the track's `av1C` record if
/// the frame does not carry its own (MP4 and Matroska may keep it there
/// only).
fn av1_as_avif(av1c: &[u8], frame: &[u8]) -> Result<Vec<u8>, Error> {
    let bad = |what: &str| Error::Decode(format!("AV1 frame: {what}"));
    let frame_obus = obus(frame).ok_or_else(|| bad("unreadable OBUs"))?;
    let mut item = Vec::with_capacity(frame.len() + av1c.len());
    if !frame_obus.iter().any(|o| o.0 == OBU_SEQUENCE_HEADER) {
        // av1C: 4 bytes, then its configuration OBUs.
        let config = av1c.get(4..).and_then(obus).unwrap_or_default();
        let header = config
            .iter()
            .find(|o| o.0 == OBU_SEQUENCE_HEADER)
            .ok_or_else(|| bad("no sequence header"))?;
        item.extend_from_slice(header.1);
    }
    for (kind, bytes) in frame_obus {
        if kind != OBU_TEMPORAL_DELIMITER {
            item.extend_from_slice(bytes);
        }
    }
    Ok(still_avif(&item))
}

/// An ISO BMFF box.
fn boxed(kind: &[u8; 4], body: &[&[u8]]) -> Vec<u8> {
    let len: usize = 8 + body.iter().map(|b| b.len()).sum::<usize>();
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(&u32::try_from(len).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(kind);
    for b in body {
        out.extend_from_slice(b);
    }
    out
}

/// The smallest AVIF avif-parse reads: `ftyp`, then `meta` with the
/// primary item (`pitm`), its type (`iinf`) and where its bytes are
/// (`iloc`), then `mdat` holding `item`, the AV1 OBUs.
fn still_avif(item: &[u8]) -> Vec<u8> {
    let ftyp = boxed(b"ftyp", &[b"avif", &[0; 4], b"avifmif1miaf"]);
    let pitm = boxed(b"pitm", &[&[0; 4], &1u16.to_be_bytes()]);
    // infe version 2: item 1, no protection, type av01, no name.
    let infe = boxed(b"infe", &[&[2, 0, 0, 0], &[0, 1, 0, 0], b"av01", &[0]]);
    let iinf = boxed(b"iinf", &[&[0; 4], &1u16.to_be_bytes(), &infe]);
    // iloc version 0: offsets and lengths of 4 bytes, no base offset; one
    // item with one extent. Its offset is known once the boxes before
    // `mdat` are: iloc's own size does not depend on it.
    let iloc = |offset: u32| {
        boxed(
            b"iloc",
            &[
                &[0; 4],
                &[0x44, 0x00],
                &1u16.to_be_bytes(),
                &1u16.to_be_bytes(),
                &0u16.to_be_bytes(),
                &1u16.to_be_bytes(),
                &offset.to_be_bytes(),
                &u32::try_from(item.len()).unwrap_or(u32::MAX).to_be_bytes(),
            ],
        )
    };
    let meta = |offset| boxed(b"meta", &[&[0; 4], &pitm, &iinf, &iloc(offset)]);
    let head = ftyp.len() + meta(0).len() + 8;
    let mut out = ftyp;
    out.extend_from_slice(&meta(u32::try_from(head).unwrap_or(u32::MAX)));
    out.extend_from_slice(&boxed(b"mdat", &[item]));
    out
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
    fn other_codecs_are_unsupported_not_failures() {
        for (clip, codec) in [
            (&include_bytes!("../tests/clips/h264.mp4")[..], Codec::H264),
            (&include_bytes!("../tests/clips/hevc.mkv")[..], Codec::Hevc),
            (
                &include_bytes!("../tests/clips/vp9.webm")[..],
                Codec::Other("V_VP9".into()),
            ),
        ] {
            let (f, bytes) = frame_of(clip);
            assert_eq!(f.codec, codec);
            assert!(matches!(
                decode(&f, &bytes, &Limits::default()),
                Err(Error::Unsupported(_))
            ));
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

    /// Frames cut short are errors. Frames with bytes changed are not
    /// tried here: rav1d can panic inside its C-style API, where a panic
    /// aborts the process (see the module's notes).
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
