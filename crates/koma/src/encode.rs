//! Pictures made by Koma-1: AVIF through av1-tracer, for covers, thumbnails
//! ([`crate::copies`]) and the converter's Default preset
//! ([`crate::convert`]); JPEG through jpeg-tracer, for page copies. Pure
//! Rust, and the bytes depend only on the pixels, however many threads run.
//!
//! Each use's quality was matched to the encoder it replaced (libaom, jpegli), on
//! drawn pages, screentone and photos: docs/development.md has the numbers.
//! The tracers' scales are their own, so their values do not compare with the
//! old ones.

use av1_tracer::avif::{EncodeOptions, Image};

use jpeg_tracer::{PixelFormat, Subsampling};

use crate::variants::Error;

/// AVIF's largest width or height here: AV1's frame size is 16 bits.
pub const AVIF_MAX_DIMENSION: u32 = 65_535;

/// av1-tracer's speed (0, the smallest files, to 10) for every AVIF: a
/// thumbnail takes 0.02 to 0.05 s on one core, a cover 0.2 to 0.5 s. Slower
/// ones save little: speed 2 about 5%, for two to four times the time.
pub const AVIF_SPEED: u8 = 6;

/// Bits a sample of every AVIF, from 8-bit pixels: more than 8 keep smooth
/// gradients from banding, and colour pages come out smaller.
const AVIF_DEPTH: u8 = 10;

/// 8-bit pixels, rows top to bottom with no padding, as an AVIF: `gray`, one
/// byte a pixel, as YUV 4:0:0 (luma alone, so the page stays exactly gray);
/// else RGB, three bytes a pixel, as YUV 4:4:4. `quality` is av1-tracer's, 0
/// to 99, or 100 to lose nothing. More `threads` only take less time.
pub fn avif(
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    gray: bool,
    quality: u8,
    threads: usize,
) -> Result<Vec<u8>, Error> {
    if width > AVIF_MAX_DIMENSION || height > AVIF_MAX_DIMENSION {
        return Err(Error::Limit("too large for AVIF"));
    }
    let image = Image::srgb(width, height, if gray { 1 } else { 3 }, pixels);
    let mut options = EncodeOptions::default();
    options.quality = quality;
    options.speed = AVIF_SPEED;
    options.bit_depth = Some(AVIF_DEPTH);
    options.threads = threads;
    av1_tracer::avif::encode(&image, &options).map_err(|e| Error::Encode(e.to_string()))
}

/// The largest width or height of a JPEG that every decoder reads: libjpeg's
/// (the format itself stops at 65,535).
pub const JPEG_MAX_DIMENSION: u32 = 65_500;

/// 8-bit pixels, rows top to bottom with no padding, as a progressive JPEG:
/// `gray`, one byte a pixel, in one component; else RGB, three bytes a pixel,
/// chroma at full resolution (4:4:4). `quality` is jpeg-tracer's, 1 to 100.
pub fn jpeg(
    pixels: &[u8],
    width: u32,
    height: u32,
    gray: bool,
    quality: u8,
) -> Result<Vec<u8>, Error> {
    if width > JPEG_MAX_DIMENSION || height > JPEG_MAX_DIMENSION {
        return Err(Error::Limit("too large for JPEG"));
    }
    let format = if gray {
        PixelFormat::Gray8
    } else {
        PixelFormat::Rgb8
    };
    jpeg_tracer::Encoder::new(width, height, format)
        .quality(quality)
        .subsampling(Subsampling::Yuv444)
        .encode(pixels)
        .map_err(|e| Error::Encode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::variants::{Limits, decode};

    #[test]
    fn avif_reads_back_close_to_the_pixels() {
        let (w, h) = (96u32, 64u32);
        let rgb: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % w * 2) as u8, (i / w * 3) as u8, 120])
            .collect();
        let out = avif(rgb.clone(), w, h, false, 90, 1).unwrap();
        assert_eq!(&out[4..12], b"ftypavif");
        let back = decode(&out, &Limits::default()).unwrap();
        assert_eq!((back.width, back.height, back.gray), (w, h, false));
        let diff: u64 = back
            .data
            .iter()
            .zip(&rgb)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        assert!(diff / (rgb.len() as u64) < 4, "{diff}");
    }

    #[test]
    fn gray_stays_gray_in_avif() {
        let (w, h) = (80u32, 120u32);
        let px: Vec<u8> = (0..w * h).map(|i| (i % w * 3) as u8).collect();
        let out = avif(px, w, h, true, 78, 1).unwrap();
        let back = decode(&out, &Limits::default()).unwrap();
        assert_eq!((back.width, back.height, back.gray), (w, h, true));
        // The left edge is black, the right nearly white.
        assert!(back.data[0] < 8 && back.data[w as usize - 1] > 225);
    }

    #[test]
    fn the_same_pixels_give_the_same_avif() {
        let px: Vec<u8> = (0..300 * 300 * 3).map(|i| (i * 7 % 251) as u8).collect();
        let a = avif(px.clone(), 300, 300, false, 75, 1).unwrap();
        // However many threads make it.
        assert_eq!(a, avif(px, 300, 300, false, 75, 4).unwrap());
    }

    /// Where a progressive JPEG's frame header is.
    fn frame(j: &[u8]) -> usize {
        assert!(j.starts_with(&[0xff, 0xd8]) && j.ends_with(&[0xff, 0xd9]));
        j.windows(2).position(|w| w == [0xff, 0xc2]).unwrap()
    }

    #[test]
    fn jpeg_is_progressive_with_chroma_at_full_resolution() {
        let rgb: Vec<u8> = (0..300 * 200)
            .flat_map(|i| [(i % 300) as u8, (i / 300) as u8, 90])
            .collect();
        for quality in [84, 88, 94] {
            let j = jpeg(&rgb, 300, 200, false, quality).unwrap();
            let sof = frame(&j);
            assert_eq!(j[sof + 9], 3, "components");
            for c in 0..3 {
                assert_eq!(j[sof + 11 + c * 3], 0x11, "component {c}: 1x1 sampling");
            }
        }
    }

    #[test]
    fn gray_jpeg_has_one_component() {
        let j = jpeg(&[128; 64 * 48], 64, 48, true, 88).unwrap();
        assert_eq!(j[frame(&j) + 9], 1, "components");
    }

    #[test]
    fn what_jpeg_cannot_hold_is_refused() {
        assert!(matches!(
            jpeg(&[0; 65_501], 1, 65_501, true, 88),
            Err(Error::Limit(_))
        ));
        assert!(matches!(jpeg(&[], 0, 10, true, 88), Err(Error::Encode(_))));
        assert!(matches!(
            jpeg(&[0; 10], 4, 4, true, 88),
            Err(Error::Encode(_))
        ));
    }

    #[test]
    fn what_avif_cannot_hold_is_refused() {
        assert!(matches!(
            avif(vec![0; 65_536], 65_536, 1, true, 75, 1),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            avif(Vec::new(), 0, 1, true, 75, 1),
            Err(Error::Encode(_))
        ));
        assert!(matches!(
            avif(vec![0; 4], 2, 2, false, 75, 1),
            Err(Error::Encode(_))
        ));
    }
}
