//! Pictures made by Koma-1: AVIF through av1-tracer, for covers, thumbnails
//! ([`crate::copies`]) and the converter's Default preset
//! ([`crate::convert`]). Pure Rust, on one thread, so the bytes depend only on
//! the pixels.
//!
//! Each use's quality was matched to the encoder it replaced (libaom), on
//! drawn pages, screentone and photos: docs/development.md has the numbers.
//! av1-tracer's scale is its own, so its values do not compare with libaom's.

use av1_tracer::avif::{EncodeOptions, Image};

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
/// to 99, or 100 to lose nothing.
pub fn avif(
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    gray: bool,
    quality: u8,
) -> Result<Vec<u8>, Error> {
    if width > AVIF_MAX_DIMENSION || height > AVIF_MAX_DIMENSION {
        return Err(Error::Limit("too large for AVIF"));
    }
    let image = Image::srgb(width, height, if gray { 1 } else { 3 }, pixels);
    let mut options = EncodeOptions::default();
    options.quality = quality;
    options.speed = AVIF_SPEED;
    options.bit_depth = Some(AVIF_DEPTH);
    options.threads = 1;
    av1_tracer::avif::encode(&image, &options).map_err(|e| Error::Encode(e.to_string()))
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
        let out = avif(rgb.clone(), w, h, false, 90).unwrap();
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
        let out = avif(px, w, h, true, 78).unwrap();
        let back = decode(&out, &Limits::default()).unwrap();
        assert_eq!((back.width, back.height, back.gray), (w, h, true));
        // The left edge is black, the right nearly white.
        assert!(back.data[0] < 8 && back.data[w as usize - 1] > 225);
    }

    #[test]
    fn the_same_pixels_give_the_same_avif() {
        let px: Vec<u8> = (0..64 * 64 * 3).map(|i| (i * 7 % 251) as u8).collect();
        let a = avif(px.clone(), 64, 64, false, 75).unwrap();
        assert_eq!(a, avif(px, 64, 64, false, 75).unwrap());
    }

    #[test]
    fn what_avif_cannot_hold_is_refused() {
        assert!(matches!(
            avif(vec![0; 65_536], 65_536, 1, true, 75),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            avif(Vec::new(), 0, 1, true, 75),
            Err(Error::Encode(_))
        ));
        assert!(matches!(
            avif(vec![0; 4], 2, 2, false, 75),
            Err(Error::Encode(_))
        ));
    }
}
