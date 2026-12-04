//! AVIF encoding through libavif and libaom, behind one safe function, for
//! the converter's Default preset ("✨Optimize Pages").
//!
//! libaom is the encoder the preset (quality 70, speed 6) was chosen on:
//! rav1e, which Koma-1 used before, does not trade quality for time the
//! same way at its speeds. libavif wraps the AV1 stream in its container.
//!
//! With koma-webp, the only crates of the workspace that use `unsafe`: the
//! calls into libavif in [`encode`]. The checks before them are what make
//! them sound; every object libavif makes is freed by a guard, whatever
//! happens.

use std::ffi::CStr;
use std::fmt;
use std::ptr;

use libavif_sys as sys;

/// The largest width or height encoded: AV1's frame size is 16 bits.
pub const MAX_DIMENSION: u32 = 65_535;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Width or height is 0 or over [`MAX_DIMENSION`].
    Dimensions,
    /// The buffer is not `width * height` bytes (3 times that in colour).
    BufferSize,
    /// The quality is over 100 or the speed over 10.
    Settings,
    /// libavif or libaom could not encode the picture, and why.
    Encode(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Dimensions => f.write_str("picture too large or empty for AVIF"),
            Error::BufferSize => f.write_str("pixel buffer does not match the picture size"),
            Error::Settings => f.write_str("AVIF quality or speed out of range"),
            Error::Encode(why) => write!(f, "libavif failed to encode the picture: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// Encodes 8-bit pixels, rows top to bottom with no padding, as an AVIF
/// still picture: `gray`, one byte a pixel, as YUV 4:0:0 (luma only, so
/// the page stays exactly gray); else packed RGB, three bytes a pixel, as
/// YUV 4:4:4. Full range, BT.601 matrix. `quality` is libavif's (0 to 100,
/// as `avifenc -q`), `speed` libaom's (0 slowest to 10, as `avifenc -s`).
/// One thread and one tile, so the bytes depend only on the input.
pub fn encode(
    pixels: &[u8],
    width: u32,
    height: u32,
    gray: bool,
    quality: u8,
    speed: u8,
) -> Result<Vec<u8>, Error> {
    let layout = if gray { Layout::Gray } else { Layout::Rgb };
    encode_as(pixels, width, height, layout, 8, quality, speed)
}

/// Encodes packed 8-bit RGBA pixels (`width * height * 4` bytes) as an
/// AVIF with transparency, stored at `depth` bits (8, 10 or 12), YUV 4:4:4:
/// pages as other encoders and shops make them, for tests of Koma-1's
/// decoding. Otherwise as [`encode`].
pub fn encode_rgba(
    pixels: &[u8],
    width: u32,
    height: u32,
    depth: u32,
    quality: u8,
    speed: u8,
) -> Result<Vec<u8>, Error> {
    if ![8, 10, 12].contains(&depth) {
        return Err(Error::Settings);
    }
    encode_as(pixels, width, height, Layout::Rgba, depth, quality, speed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Gray,
    Rgb,
    Rgba,
}

fn encode_as(
    pixels: &[u8],
    width: u32,
    height: u32,
    layout: Layout,
    depth: u32,
    quality: u8,
    speed: u8,
) -> Result<Vec<u8>, Error> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(Error::Dimensions);
    }
    if quality > 100 || speed > 10 {
        return Err(Error::Settings);
    }
    let gray = layout == Layout::Gray;
    let channels = match layout {
        Layout::Gray => 1,
        Layout::Rgb => 3,
        Layout::Rgba => 4,
    };
    // At most 65535 * 4: fits a u32.
    let stride = width * channels;
    let rows = height as usize;
    if pixels.len() != stride as usize * rows {
        return Err(Error::BufferSize);
    }
    let format = if gray {
        sys::AVIF_PIXEL_FORMAT_YUV400
    } else {
        sys::AVIF_PIXEL_FORMAT_YUV444
    };

    // SAFETY: every pointer libavif returns is checked for null before use
    // and freed once, by its guard. The image's planes are allocated by
    // libavif for `width` x `height` (gray: at 8 bits); the gray copy writes `width`
    // bytes into each of its `height` rows of `yuvRowBytes[0]` bytes (at
    // least `width`), reading `width` bytes of each row of `pixels`, whose
    // length was checked above. The RGB image only lends `pixels` to
    // libavif, which reads `rowBytes * height` bytes from it (the same
    // checked length), converts them to the image's depth (allocating its
    // planes, alpha included for RGBA) and never writes through it.
    #[allow(unsafe_code)]
    unsafe {
        let image = Image(sys::avifImageCreate(width, height, depth, format));
        if image.0.is_null() {
            return Err(Error::Encode("out of memory".into()));
        }
        (*image.0).yuvRange = sys::AVIF_RANGE_FULL;
        (*image.0).matrixCoefficients = sys::AVIF_MATRIX_COEFFICIENTS_BT601 as _;
        if gray {
            check(sys::avifImageAllocatePlanes(
                image.0,
                sys::AVIF_PLANES_YUV as _,
            ))?;
            let plane = (*image.0).yuvPlanes[0];
            let row_bytes = (*image.0).yuvRowBytes[0] as usize;
            if plane.is_null() || row_bytes < width as usize {
                return Err(Error::Encode("no luma plane".into()));
            }
            for y in 0..rows {
                ptr::copy_nonoverlapping(
                    pixels.as_ptr().add(y * width as usize),
                    plane.add(y * row_bytes),
                    width as usize,
                );
            }
        } else {
            let mut rgb = sys::avifRGBImage::default();
            sys::avifRGBImageSetDefaults(&mut rgb, image.0);
            rgb.depth = 8;
            rgb.format = if layout == Layout::Rgba {
                sys::AVIF_RGB_FORMAT_RGBA
            } else {
                sys::AVIF_RGB_FORMAT_RGB
            };
            rgb.maxThreads = 1;
            rgb.pixels = pixels.as_ptr().cast_mut();
            rgb.rowBytes = stride;
            check(sys::avifImageRGBToYUV(image.0, &rgb))?;
        }

        let encoder = Encoder(sys::avifEncoderCreate());
        if encoder.0.is_null() {
            return Err(Error::Encode("out of memory".into()));
        }
        (*encoder.0).codecChoice = sys::AVIF_CODEC_CHOICE_AOM;
        (*encoder.0).maxThreads = 1;
        (*encoder.0).speed = i32::from(speed);
        (*encoder.0).quality = i32::from(quality);
        (*encoder.0).autoTiling = 0;
        (*encoder.0).tileRowsLog2 = 0;
        (*encoder.0).tileColsLog2 = 0;

        let mut out = Output(sys::avifRWData::default());
        check(sys::avifEncoderWrite(encoder.0, image.0, &mut out.0))?;
        if out.0.data.is_null() || out.0.size == 0 {
            return Err(Error::Encode("no output".into()));
        }
        Ok(std::slice::from_raw_parts(out.0.data, out.0.size).to_vec())
    }
}

/// An `avifResult` as a Result.
#[allow(unsafe_code)]
fn check(result: sys::avifResult) -> Result<(), Error> {
    if result == sys::AVIF_RESULT_OK {
        return Ok(());
    }
    // SAFETY: libavif returns a static, NUL-terminated string for every
    // result, known or not.
    let why = unsafe {
        let s = sys::avifResultToString(result);
        if s.is_null() {
            format!("error {result}")
        } else {
            CStr::from_ptr(s).to_string_lossy().into_owned()
        }
    };
    Err(Error::Encode(why))
}

struct Image(*mut sys::avifImage);

impl Drop for Image {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: made by avifImageCreate, destroyed once, here.
            unsafe { sys::avifImageDestroy(self.0) }
        }
    }
}

struct Encoder(*mut sys::avifEncoder);

impl Drop for Encoder {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: made by avifEncoderCreate, destroyed once, here.
            unsafe { sys::avifEncoderDestroy(self.0) }
        }
    }
}

struct Output(sys::avifRWData);

impl Drop for Output {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: filled by avifEncoderWrite (or still empty, which
        // avifRWDataFree accepts), freed once, here.
        unsafe { sys::avifRWDataFree(&mut self.0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(bytes: &[u8]) -> avif_decode::Image {
        avif_decode::Decoder::from_avif(bytes)
            .unwrap()
            .to_image()
            .unwrap()
    }

    #[test]
    fn colour_reads_back_close_to_the_pixels() {
        let (w, h) = (96u32, 64u32);
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgb.extend_from_slice(&[(x * 2) as u8, (y * 3) as u8, 120]);
            }
        }
        let out = encode(&rgb, w, h, false, 90, 8).unwrap();
        assert_eq!(&out[4..12], b"ftypavif");
        let avif_decode::Image::Rgb8(img) = decode(&out) else {
            panic!("not 8-bit RGB");
        };
        assert_eq!((img.width() as u32, img.height() as u32), (w, h));
        let diff: u64 = img
            .buf()
            .iter()
            .zip(rgb.as_chunks::<3>().0)
            .map(|(p, c)| {
                u64::from(p.r.abs_diff(c[0]))
                    + u64::from(p.g.abs_diff(c[1]))
                    + u64::from(p.b.abs_diff(c[2]))
            })
            .sum();
        assert!(diff / u64::from(w * h * 3) < 4, "mean difference {diff}");
    }

    #[test]
    fn gray_stays_gray() {
        let (w, h) = (80u32, 120u32);
        let px: Vec<u8> = (0..w * h).map(|i| (i % w * 3) as u8).collect();
        let out = encode(&px, w, h, true, 70, 6).unwrap();
        match decode(&out) {
            avif_decode::Image::Gray8(img) => {
                assert_eq!((img.width() as u32, img.height() as u32), (w, h));
            }
            _ => panic!("not gray"),
        }
    }

    #[test]
    fn the_same_pixels_give_the_same_bytes() {
        let px: Vec<u8> = (0..64 * 64 * 3).map(|i| (i * 7 % 251) as u8).collect();
        let a = encode(&px, 64, 64, false, 70, 6).unwrap();
        let b = encode(&px, 64, 64, false, 70, 6).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn ten_bits_with_alpha() {
        let px: Vec<u8> = [200u8, 60, 30, 128].repeat(40 * 30);
        let out = encode_rgba(&px, 40, 30, 10, 90, 8).unwrap();
        match decode(&out) {
            avif_decode::Image::Rgba16(img) => {
                assert_eq!((img.width(), img.height()), (40, 30));
                let p = img.buf()[0];
                assert!((i32::from(p.a >> 8) - 128).abs() < 4, "{p:?}");
            }
            _ => panic!("not 16-bit RGBA"),
        }
        assert_eq!(encode_rgba(&px, 40, 30, 9, 90, 8), Err(Error::Settings));
    }

    /// Times and sizes for docs/prototype/page-copies-plan.md: made-up
    /// pages at the Default preset (quality 70, speed 6). Run optimised:
    /// `cargo test --release -p koma-avif -- --ignored --nocapture measure`.
    #[test]
    #[ignore]
    fn measure() {
        // Grain over a gradient: harder than most real pages.
        let grain = |x: u32, y: u32, seed: u32| {
            let mut h = x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b) ^ seed;
            h ^= h >> 15;
            h = h.wrapping_mul(0x2c1b_3c6d);
            h ^= h >> 12;
            ((x + y) / 32 % 192) as u8 + (h % 40) as u8
        };
        let (w, h) = (8688u32, 5792u32);
        let mut photo = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                photo.extend_from_slice(&[grain(x, y, 1), grain(x, y, 2) / 2 + 60, grain(x, y, 3)]);
            }
        }
        let scan: Vec<u8> = (0..1600u32 * 2400)
            .map(|i| grain(i % 1600, i / 1600, 4))
            .collect();
        for (name, px, w, h, gray) in [
            ("photo 8688 x 5792", &photo, w, h, false),
            ("scan 1600 x 2400, gray", &scan, 1600, 2400, true),
        ] {
            let t = std::time::Instant::now();
            let out = encode(px, w, h, gray, 70, 6).unwrap();
            println!(
                "{name}: {} KB in {:.1} s",
                out.len() / 1024,
                t.elapsed().as_secs_f64()
            );
        }
    }

    #[test]
    fn bad_input_is_refused() {
        assert_eq!(encode(&[], 0, 1, true, 70, 6), Err(Error::Dimensions));
        assert_eq!(encode(&[0; 4], 2, 2, false, 70, 6), Err(Error::BufferSize));
        assert_eq!(encode(&[0; 4], 2, 2, true, 101, 6), Err(Error::Settings));
        assert_eq!(encode(&[0; 4], 2, 2, true, 70, 11), Err(Error::Settings));
    }
}
