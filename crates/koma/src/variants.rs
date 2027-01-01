//! Reading pages' pixels, for their copies (crate::copies), their cover
//! colour (crate::colour) and the converter (crate::convert); and how many
//! pages the worker decodes at once.
//!
//! - Sizes are as displayed: a JPEG's EXIF orientation is applied first, so
//!   copies need none.
//! - A page whose pixels are all neutral gray, within [`GRAY_TOLERANCE`], is
//!   decoded as 8-bit gray. A tinted page (sepia, yellowed paper) keeps its
//!   colour.
//! - Transparency is flattened onto white, like paper.
//!
//! Pages are hostile input: the size is checked against [`Limits`] before
//! the pixels are decoded, and the decoder's allocations are capped too.
//! JPEG, PNG, GIF (first frame), WebP, JPEG XL, HEIC and BMP pages are
//! decoded through the *-tracer libraries (safe Rust), AVIF through rav1d
//! ([`decode_avif`]).
//!
//! (The module is named for the page variants it made before schema 27:
//! JPEG, WebP and AVIF copies at three widths, replaced by crate::copies.)

use std::fmt;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicUsize, Ordering};

use image::metadata::Orientation;
use image::{DynamicImage, GrayAlphaImage, GrayImage, ImageFormat, RgbImage, RgbaImage};
use webp_tracer::ColorType;

use crate::blobs::BlobStore;
use crate::catalog::PageLocation;

/// Largest difference between a pixel's channels for it to count as gray:
/// scans and JPEG chroma leave a little noise on black-and-white pages.
pub const GRAY_TOLERANCE: u8 = 8;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Most pixels of a page that is decoded (width times height).
    pub max_pixels: u64,
    /// Most bytes the decoder may allocate.
    pub max_alloc: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // A double-page spread at 600 dpi is about 50 million; a long
            // webtoon strip 800 x 60,000.
            max_pixels: 64_000_000,
            max_alloc: 512 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A format whose pixels Koma-1 does not decode: no copies.
    Unsupported(&'static str),
    /// Bigger than [`Limits`] allows.
    Limit(&'static str),
    /// The page could not be decoded.
    Decode(String),
    /// A copy could not be encoded.
    Encode(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unsupported(what) => write!(f, "no copies for {what} pages"),
            Error::Limit(why) => write!(f, "page over limit: {why}"),
            Error::Decode(e) => write!(f, "cannot decode page: {e}"),
            Error::Encode(e) => write!(f, "cannot encode copy: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// The height of a copy `width` pixels wide of a page `page_width` by
/// `page_height` (rounded, at least 1).
pub fn height_for(page_width: u32, page_height: u32, width: u32) -> u32 {
    let h = (u64::from(page_height) * u64::from(width) * 2 + u64::from(page_width))
        / (u64::from(page_width) * 2);
    u32::try_from(h.max(1)).unwrap_or(u32::MAX)
}

/// Decoded pixels, oriented as displayed and without alpha.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// 1 byte per pixel when gray, 3 (RGB) otherwise.
    pub gray: bool,
    pub data: Vec<u8>,
}

/// Decodes a page's bytes, applying its EXIF orientation, flattening
/// transparency onto white and turning neutral-gray pages into 8-bit gray.
pub fn decode(bytes: &[u8], limits: &Limits) -> Result<Pixels, Error> {
    match image::guess_format(bytes) {
        Ok(ImageFormat::Jpeg) => decode_jpeg(bytes, limits).map(flatten),
        Ok(ImageFormat::Png) => {
            let (mut image, orientation) = decode_png(bytes, limits)?;
            image.apply_orientation(orientation);
            Ok(flatten(image))
        }
        Ok(ImageFormat::Gif) => decode_gif(bytes, limits).map(flatten),
        Ok(ImageFormat::Bmp) => decode_bmp(bytes, limits).map(flatten),
        Ok(ImageFormat::WebP) => decode_webp(bytes, limits).map(flatten),
        Ok(ImageFormat::Avif) => decode_avif(bytes, limits),
        // Formats `image` does not know.
        Ok(_) | Err(_) if is_jxl(bytes) => decode_jxl(bytes, limits),
        Ok(_) | Err(_) if is_heic(bytes) => decode_heic(bytes, limits),
        Ok(_) | Err(_) => Err(Error::Unsupported("this kind of")),
    }
}

/// Refuses a page of `width` by `height` over [`Limits::max_pixels`], or
/// whose pixels take more than [`Limits::max_alloc`] at `per_pixel` bytes.
fn check_size(width: u32, height: u32, per_pixel: u64, limits: &Limits) -> Result<(), Error> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err(Error::Decode("empty image".into()));
    }
    if pixels > limits.max_pixels {
        return Err(Error::Limit("too many pixels"));
    }
    if pixels.saturating_mul(per_pixel) > limits.max_alloc {
        return Err(Error::Limit("decoder memory"));
    }
    Ok(())
}

/// 8-bit pixels of 1 (gray), 2 (gray and alpha), 3 (RGB) or 4 (RGBA)
/// `channels`, as `image`'s.
fn image8(width: u32, height: u32, channels: usize, data: Vec<u8>) -> Result<DynamicImage, Error> {
    match channels {
        1 => GrayImage::from_raw(width, height, data).map(DynamicImage::ImageLuma8),
        2 => GrayAlphaImage::from_raw(width, height, data).map(DynamicImage::ImageLumaA8),
        3 => RgbImage::from_raw(width, height, data).map(DynamicImage::ImageRgb8),
        _ => RgbaImage::from_raw(width, height, data).map(DynamicImage::ImageRgba8),
    }
    .ok_or_else(|| Error::Decode("the pixels do not fit the page's size".into()))
}

/// A JPEG page's picture, through jpeg-tracer, its EXIF orientation applied.
/// A damaged or cut file gives what there is, as browsers show it. CMYK is
/// turned into RGB with a simple formula, not its colour profile.
fn decode_jpeg(bytes: &[u8], limits: &Limits) -> Result<DynamicImage, Error> {
    let error = |e: jpeg_tracer::Error| Error::Decode(e.to_string());
    std::panic::catch_unwind(|| {
        let decoder = jpeg_tracer::Decoder::new(bytes).max_pixels(limits.max_pixels);
        let info = decoder.info().map_err(|e| match e {
            jpeg_tracer::Error::TooLarge { .. } => Error::Limit("too many pixels"),
            e => error(e),
        })?;
        let channels = info.format.bytes_per_pixel();
        check_size(info.width, info.height, channels as u64, limits)?;
        let page = decoder.decode().map_err(error)?;
        let turn = page.exif.as_deref().and_then(Orientation::from_exif_chunk);
        let (w, h) = (page.width, page.height);
        let mut image = if channels == 4 {
            image8(w, h, 3, page.to_rgb8())?
        } else {
            image8(w, h, channels, page.data)?
        };
        if let Some(turn) = turn {
            image.apply_orientation(turn);
        }
        Ok(image)
    })
    .unwrap_or_else(|_| Err(Error::Decode("the JPEG decoder failed".into())))
}

/// A PNG page's picture, through png-tracer, in the depth it is stored in
/// (8 bits for less), and the orientation its EXIF asks for, not applied. Of
/// an animation, the still picture.
pub(crate) fn decode_png(
    bytes: &[u8],
    limits: &Limits,
) -> Result<(DynamicImage, Orientation), Error> {
    use image::ImageBuffer;
    use png_tracer::{ColorType as C, DecodeError};
    let error = |e: DecodeError| match e {
        DecodeError::TooLarge => Error::Limit("decoder memory"),
        e => Error::Decode(e.to_string()),
    };
    std::panic::catch_unwind(|| {
        let decoder = png_tracer::Decoder::new(bytes)
            .max_bytes(usize::try_from(limits.max_alloc).unwrap_or(usize::MAX));
        let info = decoder.read_info().map_err(error)?;
        // As it is handed on: a palette's colours, two bytes above 8 bits.
        let channels = match (info.color_type, info.has_transparency()) {
            (C::Gray, false) => 1,
            (C::GrayAlpha, _) => 2,
            (C::Rgb | C::Indexed, false) => 3,
            _ => 4,
        };
        let deep = info.bit_depth == 16;
        let per_pixel = channels as u64 * if deep { 2 } else { 1 };
        check_size(info.width, info.height, per_pixel, limits)?;
        let turn_of = |info: &png_tracer::Info| {
            let exif = info.metadata.exif.as_deref();
            exif.and_then(Orientation::from_exif_chunk)
                .unwrap_or(Orientation::NoTransforms)
        };
        let (w, h) = (info.width, info.height);
        let indexed = info.color_type == C::Indexed;
        let stored = !indexed && info.color_type.channels() == channels;
        // Whole bytes are handed on as they are, but for a palette's.
        if info.bit_depth < 8 || !(deep || stored || indexed && channels == 3) {
            let page = decoder.decode_rgba8().map_err(error)?;
            let data = match channels {
                1 => page.data.as_chunks::<4>().0.iter().map(|p| p[0]).collect(),
                3 => rgb_of(&page.data),
                _ => page.data,
            };
            return Ok((image8(w, h, channels, data)?, turn_of(&page.info)));
        }
        let page = decoder.decode().map_err(error)?;
        let turn = turn_of(&page.info);
        let image = if deep {
            let data: Vec<u16> = if stored {
                let samples = page.data.as_chunks::<2>().0;
                samples.iter().map(|b| u16::from_be_bytes(*b)).collect()
            } else {
                page.to_rgba16()
            };
            match channels {
                1 => ImageBuffer::from_raw(w, h, data).map(DynamicImage::ImageLuma16),
                2 => ImageBuffer::from_raw(w, h, data).map(DynamicImage::ImageLumaA16),
                3 => ImageBuffer::from_raw(w, h, data).map(DynamicImage::ImageRgb16),
                _ => ImageBuffer::from_raw(w, h, data).map(DynamicImage::ImageRgba16),
            }
            .ok_or_else(|| Error::Decode("the pixels do not fit the page's size".into()))?
        } else if indexed {
            let mut colours = [[0; 3]; 256];
            colours
                .iter_mut()
                .zip(&page.info.palette)
                .for_each(|(c, p)| *c = *p);
            let mut data = vec![0; page.data.len() * 3];
            let pixels = data.as_chunks_mut::<3>().0.iter_mut().zip(&page.data);
            pixels.for_each(|(p, &n)| *p = colours[usize::from(n)]);
            image8(w, h, 3, data)?
        } else {
            image8(w, h, channels, page.data)?
        };
        Ok((image, turn))
    })
    .unwrap_or_else(|_| Err(Error::Decode("the PNG decoder failed".into())))
}

/// RGBA pixels without their alpha.
fn rgb_of(rgba: &[u8]) -> Vec<u8> {
    let pixels = rgba.as_chunks::<4>().0;
    pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
}

/// Pixels as a PNG, gray or RGB, compressed quickly (`Effort::Fast`) or to
/// be kept (`Effort::Balanced`).
pub(crate) fn encode_png(
    width: u32,
    height: u32,
    gray: bool,
    data: &[u8],
    effort: png_tracer::Effort,
) -> Result<Vec<u8>, Error> {
    use png_tracer::{ColorType, Encoder, Info};
    let color = if gray {
        ColorType::Gray
    } else {
        ColorType::Rgb
    };
    Encoder::new(Info::new(width, height, color, 8))
        .effort(effort)
        .encode(data)
        .map_err(|e| Error::Encode(e.to_string()))
}

/// Bytes gif-tracer takes for a pixel: the canvas and the picture it
/// returns, four bytes each.
const GIF_DECODER_BYTES: u64 = 8;

/// A GIF page's picture, an animation's first frame, through gif-tracer.
fn decode_gif(bytes: &[u8], limits: &Limits) -> Result<DynamicImage, Error> {
    let error = |e: gif_tracer::DecodeError| Error::Decode(e.to_string());
    std::panic::catch_unwind(|| {
        let info = gif_tracer::read_info(bytes).map_err(error)?;
        check_size(info.width, info.height, GIF_DECODER_BYTES, limits)?;
        let page = gif_tracer::decode(bytes).map_err(error)?;
        let channels = page.color_type.bytes_per_pixel();
        image8(page.width, page.height, channels, page.pixels)
    })
    .unwrap_or_else(|_| Err(Error::Decode("the GIF decoder failed".into())))
}

/// Most bytes image-tracer takes for a pixel of a BMP: RGBA.
const BMP_DECODER_BYTES: u64 = 4;

/// A BMP page's picture, through image-tracer. Transparency that covers the
/// whole page is a mistake of the program that wrote it, and is left out, as
/// browsers do.
pub(crate) fn decode_bmp(bytes: &[u8], limits: &Limits) -> Result<DynamicImage, Error> {
    use image_tracer::{DecodeError, Samples};
    let error = |e: DecodeError| match e {
        DecodeError::TooLarge => Error::Limit("decoder memory"),
        e => Error::Decode(e.to_string()),
    };
    std::panic::catch_unwind(|| {
        let decoder = image_tracer::bmp::Decoder::new(bytes)
            .max_bytes(usize::try_from(limits.max_alloc).unwrap_or(usize::MAX));
        let info = decoder.read_info().map_err(error)?;
        check_size(info.width, info.height, BMP_DECODER_BYTES, limits)?;
        let page = decoder.decode().map_err(error)?;
        let (w, h, channels) = (page.width, page.height, page.channels.count());
        match page.samples {
            Samples::U8(data) => image8(w, h, channels, data),
            _ => Err(Error::Unsupported("this kind of BMP")),
        }
    })
    .unwrap_or_else(|_| Err(Error::Decode("the BMP decoder failed".into())))
}

/// What webp-tracer takes to decode a page, per pixel: its working pixels
/// and those it returns, four bytes each.
const WEBP_DECODER_BYTES: u64 = 8;

/// A WebP page's picture, through webp-tracer, its EXIF orientation applied;
/// an animation's first frame. Its size is read from the header first, so
/// that a page over [`Limits`] is refused before anything is decoded; a
/// panic is the page's error, as for [`decode_avif`].
pub(crate) fn decode_webp(bytes: &[u8], limits: &Limits) -> Result<DynamicImage, Error> {
    let error = |e: webp_tracer::DecodeError| Error::Decode(e.to_string());
    std::panic::catch_unwind(|| {
        let info = webp_tracer::read_info(bytes).map_err(error)?;
        let pixels = u64::from(info.width) * u64::from(info.height);
        if pixels > limits.max_pixels {
            return Err(Error::Limit("too many pixels"));
        }
        if pixels * WEBP_DECODER_BYTES > limits.max_alloc {
            return Err(Error::Limit("decoder memory"));
        }
        let (alpha, data) = if info.is_animated {
            let animation = webp_tracer::Animation::open(bytes).map_err(error)?;
            let first = animation.frames().next();
            let first = first.ok_or_else(|| Error::Decode("no frames".into()))?;
            (true, first.map_err(error)?.pixels)
        } else {
            let page = webp_tracer::decode(bytes).map_err(error)?;
            (page.color_type == ColorType::Rgba8, page.pixels)
        };
        let (w, h) = (info.width, info.height);
        let mut image = if alpha {
            RgbaImage::from_raw(w, h, data).map(DynamicImage::ImageRgba8)
        } else {
            RgbImage::from_raw(w, h, data).map(DynamicImage::ImageRgb8)
        }
        .ok_or_else(|| Error::Decode("WebP pixels do not fit its size".into()))?;
        // Metadata cut off after the picture leaves the page as stored.
        let exif = webp_tracer::read_metadata(bytes).ok().and_then(|m| m.exif);
        if let Some(turn) = exif.and_then(|e| Orientation::from_exif_chunk(&e)) {
            image.apply_orientation(turn);
        }
        Ok(image)
    })
    .unwrap_or_else(|_| Err(Error::Decode("the WebP decoder failed".into())))
}

/// An AVIF page's pixels, through rav1d. Its size is read from the AV1
/// sequence header first, so that a page over [`Limits`] is refused before
/// anything is decoded. The image's rotation and mirroring boxes (`irot`,
/// `imir`) are not applied: page scans and converted books do not use them.
fn decode_avif(bytes: &[u8], limits: &Limits) -> Result<Pixels, Error> {
    // A panic in the parser or the decoder (avif-parse asserts in debug
    // builds) is the page's error: covers are decoded outside `make_page`'s
    // guard too.
    let decoded = std::panic::catch_unwind(|| -> Result<avif_decode::Image, Error> {
        let avif =
            avif_parse::read_avif(&mut &bytes[..]).map_err(|e| Error::Decode(e.to_string()))?;
        let meta = avif
            .primary_item_metadata()
            .map_err(|e| Error::Decode(e.to_string()))?;
        let pixels = u64::from(meta.max_frame_width.get()) * u64::from(meta.max_frame_height.get());
        if pixels > limits.max_pixels {
            return Err(Error::Limit("too many pixels"));
        }
        // The decoder's planes (two bytes a sample above 8 bits), then RGBA
        // in the same depth: about seven samples a pixel at most.
        let sample = if meta.bit_depth > 8 { 2 } else { 1 };
        if pixels * 7 * sample > limits.max_alloc {
            return Err(Error::Limit("decoder memory"));
        }
        drop(avif);
        avif_decode::Decoder::from_avif(bytes)
            .and_then(avif_decode::Decoder::to_image)
            .map_err(|e| Error::Decode(e.to_string()))
    })
    .unwrap_or_else(|_| Err(Error::Decode("the AVIF decoder failed".into())))?;
    Ok(flatten(avif_image(decoded)?))
}

/// A JPEG XL file: a bare codestream or the ISO BMFF container.
pub fn is_jxl(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0x0a]) || bytes.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n")
}

/// Bytes jxl-tracer takes for a sample (a pixel's value in one channel)
/// while it decodes.
const JXL_BYTES_PER_SAMPLE: u64 = 9;

/// A JPEG XL page's pixels, through jxl-tracer: its size read from the
/// header first, all the decoder's memory counted against
/// [`Limits::max_alloc`], a panic the page's error. Its first frame,
/// oriented, in the colour space its header asks for.
fn decode_jxl(bytes: &[u8], limits: &Limits) -> Result<Pixels, Error> {
    use jxl_tracer::{Error as E, ExtraChannelKind};
    let error = |e| match e {
        E::TooLarge => Error::Limit("decoder memory"),
        E::Unsupported(_) => Error::Unsupported("this kind of JPEG XL"),
        e => Error::Decode(e.to_string()),
    };
    let decoded = std::panic::catch_unwind(|| -> Result<DynamicImage, Error> {
        let mut options = jxl_tracer::Options::default();
        options.max_memory = usize::try_from(limits.max_alloc).unwrap_or(usize::MAX);
        // Frames inside may be larger than the size in the header.
        options.max_samples =
            usize::try_from(limits.max_alloc / JXL_BYTES_PER_SAMPLE).unwrap_or(usize::MAX);
        // The worker decodes a page per CPU already.
        options.threads = 1;
        let mut decoder = jxl_tracer::Decoder::with_options(bytes, options).map_err(error)?;
        let info = decoder.info();
        let size = |n| u32::try_from(n).map_err(|_| Error::Limit("too many pixels"));
        let (w, h) = (size(info.width)?, size(info.height)?);
        let samples = 3 + info.extra_channels.len() as u64;
        check_size(w, h, samples * JXL_BYTES_PER_SAMPLE, limits)?;
        let mut extra = info.extra_channels.iter();
        if extra.any(|c| matches!(c.kind, ExtraChannelKind::Black)) {
            return Err(Error::Unsupported("a CMYK JPEG XL"));
        }
        let alpha = info.has_alpha();
        let frame = decoder.next_frame().map_err(error)?;
        let frame = frame.ok_or_else(|| Error::Decode("no frames".into()))?;
        let (w, h) = (size(frame.width)?, size(frame.height)?);
        let gray = frame.color.len() == 1;
        let rgba = frame.to_rgba8();
        drop(frame);
        let pixels = rgba.as_chunks::<4>().0;
        match (gray, alpha) {
            (true, false) => image8(w, h, 1, pixels.iter().map(|p| p[0]).collect()),
            (true, true) => image8(w, h, 2, pixels.iter().flat_map(|p| [p[0], p[3]]).collect()),
            (false, false) => image8(w, h, 3, rgb_of(&rgba)),
            (false, true) => image8(w, h, 4, rgba),
        }
    })
    .unwrap_or_else(|_| Err(Error::Decode("the JPEG XL decoder failed".into())))?;
    Ok(flatten(decoded))
}

/// A HEIC file (photos of phones and cameras): HEIF whose brands, the main
/// one or those it is compatible with, name HEVC pictures.
pub fn is_heic(bytes: &[u8]) -> bool {
    let Some(size) = bytes.first_chunk::<4>().map(|b| u32::from_be_bytes(*b)) else {
        return false;
    };
    let end = bytes.len().min(size as usize).min(256);
    let Some((b"ftyp", brands)) = bytes.get(4..end).and_then(|b| b.split_first_chunk()) else {
        return false;
    };
    // The second is the main one's version: not a brand, and never like one.
    let brands = brands.as_chunks::<4>().0;
    brands
        .iter()
        .any(|b| matches!(b, b"heic" | b"heix" | b"heim" | b"heis"))
}

/// Bytes heic-tracer takes for a pixel while it decodes: the planes, then
/// RGB, and both again to turn it.
const HEIC_BYTES_PER_PIXEL: u64 = 10;

/// A HEIC page's pixels, through heic-tracer (pure Rust): its size read
/// from the header first, a panic the page's error. The file's own rotation,
/// mirroring and cropping are applied by the decoder, so the orientation in
/// its EXIF, which says the same again, is not. HDR gain maps are ignored.
fn decode_heic(bytes: &[u8], limits: &Limits) -> Result<Pixels, Error> {
    use heic_tracer::Error as E;
    use image::{RgbImage, RgbaImage};
    let error = |e| match e {
        E::TooLarge => Error::Limit("too many pixels"),
        E::Unsupported(_) => Error::Unsupported("this kind of HEIC"),
        e => Error::Decode(e.to_string()),
    };
    let decoded = std::panic::catch_unwind(|| -> Result<DynamicImage, Error> {
        let info = heic_tracer::read_info(bytes).map_err(error)?;
        let pixels = u64::from(info.width) * u64::from(info.height);
        if pixels > limits.max_pixels {
            return Err(Error::Limit("too many pixels"));
        }
        if pixels * HEIC_BYTES_PER_PIXEL > limits.max_alloc {
            return Err(Error::Limit("decoder memory"));
        }
        let mut options = heic_tracer::Options::default();
        // A picture inside may be larger than the size in the header.
        let most = limits
            .max_pixels
            .min(limits.max_alloc / HEIC_BYTES_PER_PIXEL);
        options.max_pixels = usize::try_from(most).unwrap_or(usize::MAX);
        options.eight_bit = true;
        // The worker decodes a page per CPU already.
        options.threads = 1;
        let image = heic_tracer::decode_with(bytes, &options).map_err(error)?;
        let wrong = || Error::Decode("HEIC pixels do not fit its size".into());
        let (w, h) = (image.width, image.height);
        let heic_tracer::Pixels::U8(mut data) = image.pixels else {
            return Err(wrong());
        };
        if image.channels == 3 {
            return Ok(DynamicImage::ImageRgb8(
                RgbImage::from_raw(w, h, data).ok_or_else(wrong)?,
            ));
        }
        if image.premultiplied_alpha {
            // Already multiplied: what is left to add is the white.
            for p in data.as_chunks_mut::<4>().0 {
                let white = 255 - p[3];
                *p = [p[0], p[1], p[2], 255].map(|v| v.saturating_add(white));
            }
        }
        Ok(DynamicImage::ImageRgba8(
            RgbaImage::from_raw(w, h, data).ok_or_else(wrong)?,
        ))
    })
    .unwrap_or_else(|_| Err(Error::Decode("the HEIC decoder failed".into())))?;
    Ok(flatten(decoded))
}

/// avif-decode's pixels as `image`'s, for [`flatten`].
fn avif_image(image: avif_decode::Image) -> Result<DynamicImage, Error> {
    use avif_decode::Image as A;
    use image::{ImageBuffer, Luma, Rgb, Rgba};
    fn buffer<P: image::Pixel, T, const N: usize>(
        (buf, w, h): (Vec<T>, usize, usize),
        channels: impl Fn(&T) -> [P::Subpixel; N],
    ) -> Result<ImageBuffer<P, Vec<P::Subpixel>>, Error> {
        let raw = buf.iter().flat_map(channels).collect();
        ImageBuffer::from_raw(w as u32, h as u32, raw)
            .ok_or_else(|| Error::Decode("AVIF pixels do not fit its size".into()))
    }
    Ok(match image {
        A::Rgb8(i) => {
            DynamicImage::ImageRgb8(buffer::<Rgb<u8>, _, 3>(i.into_contiguous_buf(), |p| {
                [p.r, p.g, p.b]
            })?)
        }
        A::Rgba8(i) => {
            DynamicImage::ImageRgba8(buffer::<Rgba<u8>, _, 4>(i.into_contiguous_buf(), |p| {
                [p.r, p.g, p.b, p.a]
            })?)
        }
        A::Gray8(i) => {
            DynamicImage::ImageLuma8(buffer::<Luma<u8>, _, 1>(i.into_contiguous_buf(), |p| {
                [p.value()]
            })?)
        }
        A::Rgb16(i) => {
            DynamicImage::ImageRgb16(buffer::<Rgb<u16>, _, 3>(i.into_contiguous_buf(), |p| {
                [p.r, p.g, p.b]
            })?)
        }
        A::Rgba16(i) => {
            DynamicImage::ImageRgba16(buffer::<Rgba<u16>, _, 4>(i.into_contiguous_buf(), |p| {
                [p.r, p.g, p.b, p.a]
            })?)
        }
        A::Gray16(i) => {
            DynamicImage::ImageLuma16(buffer::<Luma<u16>, _, 1>(i.into_contiguous_buf(), |p| {
                [p.value()]
            })?)
        }
    })
}

/// Removes alpha (onto white) and picks gray or RGB.
fn flatten(image: DynamicImage) -> Pixels {
    let (width, height) = (image.width(), image.height());
    let gray_source = !image.color().has_color();
    let data = if gray_source {
        if image.color().has_alpha() {
            let la = image.into_luma_alpha8();
            la.pixels().map(|p| over_white(p.0[0], p.0[1])).collect()
        } else {
            image.into_luma8().into_raw()
        }
    } else if image.color().has_alpha() {
        let rgba = image.into_rgba8();
        let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
        for p in rgba.pixels() {
            let [r, g, b, a] = p.0;
            rgb.extend_from_slice(&[over_white(r, a), over_white(g, a), over_white(b, a)]);
        }
        rgb
    } else {
        image.into_rgb8().into_raw()
    };
    if gray_source {
        return Pixels {
            width,
            height,
            gray: true,
            data,
        };
    }
    if is_neutral(&data) {
        let gray = data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| luma(p[0], p[1], p[2]))
            .collect();
        Pixels {
            width,
            height,
            gray: true,
            data: gray,
        }
    } else {
        Pixels {
            width,
            height,
            gray: false,
            data,
        }
    }
}

fn over_white(v: u8, alpha: u8) -> u8 {
    let (v, a) = (u32::from(v), u32::from(alpha));
    ((v * a + 255 * (255 - a) + 127) / 255) as u8
}

/// Every pixel's channels within [`GRAY_TOLERANCE`] of each other.
fn is_neutral(rgb: &[u8]) -> bool {
    rgb.as_chunks::<3>().0.iter().all(|p| {
        let max = p[0].max(p[1]).max(p[2]);
        let min = p[0].min(p[1]).min(p[2]);
        max - min <= GRAY_TOLERANCE
    })
}

/// BT.601 luma, as JPEG's Y.
fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8
}

/// How a copies job ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobEnd {
    Done,
    /// Stopped between pages: the job goes back in the queue.
    Stopped,
}

/// How many pages the worker makes at once: 0 (the default) for one per CPU
/// the process may use ([`std::thread::available_parallelism`], which
/// follows a container's CPU quota). Set once at start, from
/// `--concurrency`.
static WORKERS: AtomicUsize = AtomicUsize::new(0);

/// Sets how many pages are made at once; 0: one per CPU.
pub fn set_workers(n: usize) {
    WORKERS.store(n, Ordering::Relaxed);
}

/// How many pages are made at once.
pub fn workers() -> usize {
    match WORKERS.load(Ordering::Relaxed) {
        0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
        n => n,
    }
}

/// What making a page in flight may cost in memory: twice its decoded
/// pixels (the decoded page, and the resized copy and encoder buffers next
/// to it), or for a HEIC or JPEG XL what its decoder takes, which is more. A page of
/// unknown size counts as the largest allowed.
pub(crate) fn page_cost(pixels: Option<u64>, format: &str, limits: &Limits) -> u64 {
    let per_pixel = match format {
        "heic" => HEIC_BYTES_PER_PIXEL,
        "jxl" => 3 * JXL_BYTES_PER_SAMPLE,
        _ => 3 * 2,
    };
    pixels
        .unwrap_or(limits.max_pixels)
        .saturating_mul(per_pixel)
}

/// The memory pages in flight may take together: half of what the process
/// may use (its cgroup's limit, else the machine's memory), so the
/// catalogue, the page cache and `koma serve` keep the rest. One page always
/// runs, whatever it costs.
pub(crate) fn memory_budget() -> u64 {
    crate::system::memory().unwrap_or(1 << 30).max(1 << 20) / 2
}

/// A page's bytes, from its book's file or the blob store, checked
/// against its hash.
pub(crate) fn read_page(
    library: &Path,
    blobs: &BlobStore,
    hash: &blake3::Hash,
    place: &PageLocation,
) -> io::Result<Vec<u8>> {
    let mut bytes = match place.offset {
        Some(offset) => {
            // Inside its book's file: in the blob store, or, for a book not
            // stored there yet, in the library.
            let file = match &place.original {
                Some((book, ext)) => File::open(blobs.path(book, ext))?,
                None => {
                    let rel = Path::new(&place.book_path);
                    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                        return Err(io::Error::other("unsafe path in catalogue"));
                    }
                    File::open(library.join(rel))?
                }
            };
            let len = usize::try_from(place.length).map_err(io::Error::other)?;
            let mut buf = vec![0; len];
            crate::system::read_exact_at(&file, &mut buf, offset)?;
            buf
        }
        None => fs::read(blobs.path(hash, &place.format))?,
    };
    // The file may have been rewritten since it was indexed.
    if blake3::hash(&bytes) != *hash {
        bytes.clear();
        return Err(io::Error::other("page changed since it was indexed"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use webp_tracer::Effort;

    /// A JPEG `w` x `h` of `pixel(x, y)` RGB, with an EXIF orientation if given.
    fn jpeg(
        w: u16,
        h: u16,
        orientation: Option<u16>,
        pixel: impl Fn(u32, u32) -> [u8; 3],
    ) -> Vec<u8> {
        jpeg_q(95, w, h, orientation, pixel)
    }

    fn jpeg_q(
        quality: u8,
        w: u16,
        h: u16,
        orientation: Option<u16>,
        pixel: impl Fn(u32, u32) -> [u8; 3],
    ) -> Vec<u8> {
        let mut rgb = Vec::new();
        for y in 0..u32::from(h) {
            for x in 0..u32::from(w) {
                rgb.extend_from_slice(&pixel(x, y));
            }
        }
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
        if let Some(o) = orientation {
            // Big-endian TIFF, one IFD entry: orientation (0x0112), SHORT.
            let mut t = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
            t.extend_from_slice(&o.to_be_bytes());
            t.extend_from_slice(&[0; 6]);
            e.add_exif_metadata(&t).unwrap();
        }
        e.encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        out
    }

    /// The average red, green and blue of a picture, as Koma decodes it.
    fn mean_rgb(bytes: &[u8]) -> [f64; 3] {
        let p = decode(bytes, &Limits::default()).unwrap();
        let mut sum = [0f64; 3];
        for px in p.data.as_chunks::<3>().0 {
            for c in 0..3 {
                sum[c] += f64::from(px[c]);
            }
        }
        let n = (p.data.len() / 3) as f64;
        sum.map(|s| s / n)
    }

    /// An AVIF `w` x `h` of `pixel(x, y)` RGBA, at `depth` bits, as other
    /// encoders and shops make them.
    fn avif(w: usize, h: usize, depth: u8, pixel: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        let mut px = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(&pixel(x, y));
            }
        }
        let image = av1_tracer::avif::Image::srgb(w as u32, h as u32, 4, px);
        let mut options = av1_tracer::avif::EncodeOptions::default();
        options.quality = 90;
        options.speed = 10;
        options.bit_depth = Some(depth);
        av1_tracer::avif::encode(&image, &options).unwrap()
    }

    fn components_of_jpeg(j: &[u8]) -> u8 {
        // The first SOF marker: FF C0 / C1 / C2, then length (2), precision
        // (1), height (2), width (2), components (1).
        let at = j
            .windows(2)
            .position(|m| m[0] == 0xff && matches!(m[1], 0xc0..=0xc2))
            .unwrap();
        j[at + 9]
    }

    /// A page's copies, as the worker makes them for a book's cover.
    fn copies(bytes: &[u8], format: &str) -> Vec<crate::copies::Copy> {
        crate::copies::make(
            bytes,
            format,
            &Limits::default(),
            crate::copies::Screen::Edge2560,
            true,
        )
        .unwrap()
    }

    #[test]
    fn heights_keep_the_shape() {
        assert_eq!(height_for(1600, 2400, 720), 1080);
        assert_eq!(height_for(3, 2, 2), 1); // 1.33 rounds down
        assert_eq!(height_for(3, 5, 2), 3); // 3.33
        assert_eq!(height_for(100_000, 1, 720), 1); // never 0
    }

    #[test]
    fn a_colour_page_decodes_in_colour() {
        let page = jpeg(1200, 1800, None, |x, y| {
            [(x % 256) as u8, (y % 256) as u8, 40]
        });
        let p = decode(&page, &Limits::default()).unwrap();
        assert_eq!((p.width, p.height, p.gray), (1200, 1800, false));
        let cs = copies(&page, "jpg");
        assert!(!cs.is_empty());
        for c in &cs {
            assert_eq!(components_of_jpeg(&c.bytes), 3, "{c:?}");
            let m = mean_rgb(&c.bytes);
            assert!((m[2] - 40.0).abs() < 4.0, "{c:?}: {m:?}");
        }
    }

    #[test]
    fn a_neutral_page_is_gray_and_a_tinted_one_is_not() {
        // Black ink on white with a little scanner noise between channels.
        let ink = jpeg(1600, 2400, None, |x, y| {
            let v = if (x / 40 + y / 40) % 2 == 0 { 20 } else { 235 };
            [v, v + 3, v.saturating_sub(2)]
        });
        assert!(decode(&ink, &Limits::default()).unwrap().gray);
        assert_eq!(components_of_jpeg(&copies(&ink, "jpg")[0].bytes), 1);

        let sepia = jpeg(1600, 2400, None, |x, _| {
            let v = (x % 200) as u8 + 40;
            [v, v.saturating_sub(20), v.saturating_sub(45)]
        });
        assert!(!decode(&sepia, &Limits::default()).unwrap().gray);
        assert_eq!(components_of_jpeg(&copies(&sepia, "jpg")[0].bytes), 3);
    }

    #[test]
    fn exif_orientation_is_applied() {
        // Stored landscape, shown portrait: 6 turns it a quarter clockwise.
        let page = jpeg(
            1500,
            1000,
            Some(6),
            |x, _| if x < 750 { [0; 3] } else { [255; 3] },
        );
        let p = decode(&page, &Limits::default()).unwrap();
        assert_eq!((p.width, p.height), (1000, 1500));
        // The stored left half (black) is now the top.
        assert!(p.data[(100 * 1000 + 500) as usize] < 50);
        assert!(p.data[(1400 * 1000 + 500) as usize] > 200);
    }

    /// `w` x `h` RGB pixels, black on the left half and red on the right.
    fn halves(w: u32, h: u32) -> Vec<u8> {
        let half = |x| if x < w / 2 { [0, 0, 0] } else { [200, 0, 0] };
        (0..h).flat_map(|_| (0..w).flat_map(half)).collect()
    }

    fn webp(w: u32, h: u32) -> Vec<u8> {
        webp_tracer::encode(&halves(w, h), w, h, ColorType::Rgb8, Effort::Fast).unwrap()
    }

    #[test]
    fn a_webp_page_decodes_and_its_orientation_is_applied() {
        let page = webp(60, 40);
        let p = decode(&page, &Limits::default()).unwrap();
        assert_eq!((p.width, p.height, p.gray), (60, 40, false));
        assert_eq!(p.data, halves(60, 40));

        // Big-endian TIFF, one entry: orientation 6, a quarter clockwise.
        let exif = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let turned = webp_tracer::Metadata {
            exif: Some(exif.to_vec()),
            ..Default::default()
        };
        let turned = webp_tracer::write_metadata(&page, &turned).unwrap();
        let p = decode(&turned, &Limits::default()).unwrap();
        assert_eq!((p.width, p.height), (40, 60));
        // The stored left half (black) is now the top.
        assert_eq!(p.data[..3], [0, 0, 0]);
        assert_eq!(p.data[p.data.len() - 3..], [200, 0, 0]);
    }

    #[test]
    fn an_animated_webp_page_is_its_first_frame() {
        use webp_tracer::{AnimationEncoder, Compression};
        let mut e = AnimationEncoder::new(8, 6, 0).unwrap();
        for frame in [[0, 160, 0, 255], [0, 0, 160, 255]] {
            e.add_frame(
                &frame.repeat(8 * 6),
                100,
                Compression::Lossless,
                Effort::Fast,
            )
            .unwrap();
        }
        let p = decode(&e.finish().unwrap(), &Limits::default()).unwrap();
        assert_eq!((p.width, p.height), (8, 6));
        assert_eq!(p.data, [0, 160, 0].repeat(8 * 6));
    }

    #[test]
    fn a_webp_page_over_the_limits_or_damaged_is_refused() {
        let page = webp(60, 40);
        let limits = |max_pixels, max_alloc| Limits {
            max_pixels,
            max_alloc,
        };
        let refused = |page: &[u8], l: Limits| decode(page, &l).map(|_| ()).unwrap_err();
        assert!(decode(&page, &limits(2400, 2400 * 8)).is_ok());
        assert_eq!(
            refused(&page, limits(2399, u64::MAX)),
            Error::Limit("too many pixels")
        );
        assert_eq!(
            refused(&page, limits(2400, 2400 * 8 - 1)),
            Error::Limit("decoder memory")
        );
        let cut = refused(&page[..page.len() - 8], Limits::default());
        assert!(matches!(cut, Error::Decode(_)), "{cut:?}");
    }

    #[test]
    fn gray_pngs_and_transparency() {
        let png = koma_fixtures::png::page(900, 1300, 3);
        let p = decode(&png, &Limits::default()).unwrap();
        assert!(p.gray);
        assert_eq!(p.data.len(), 900 * 1300);

        // Fully transparent becomes white.
        assert_eq!(over_white(0, 0), 255);
        assert_eq!(over_white(0, 255), 0);
        assert_eq!(over_white(100, 128), 177);
    }

    /// A BMP `w` pixels wide of `pixels` (BGRA, the bottom row first), which
    /// says that its fourth byte is transparency.
    fn bmp(w: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
        let h = pixels.len() as u32 / w;
        let mut out = b"BM".to_vec();
        let header = [0, 0, 122, 108, w, h, 1 | 32 << 16, 3, 0, 2835, 2835, 0, 0];
        let masks = [0xff_0000, 0xff00, 0xff, 0xff00_0000];
        for n in header.into_iter().chain(masks) {
            out.extend_from_slice(&u32::to_le_bytes(n));
        }
        out.resize(122, 0);
        out.extend_from_slice(pixels.as_flattened());
        out
    }

    #[test]
    fn bmp_pages_are_decoded_and_blank_transparency_is_left_out() {
        let limits = Limits::default();
        let p = decode(&bmp(1, &[[0, 0, 200, 255], [200, 0, 0, 0]]), &limits).unwrap();
        assert_eq!((p.width, p.height, p.gray), (1, 2, false));
        assert_eq!(p.data, [255, 255, 255, 200, 0, 0]);
        // Transparency 0 on the whole page: the picture, not a white page.
        let page = bmp(1, &[[0, 0, 200, 0], [200, 0, 0, 0]]);
        assert_eq!(decode(&page, &limits).unwrap().data, [0, 0, 200, 200, 0, 0]);

        assert!(matches!(
            decode(&page[..page.len() - 1], &limits),
            Err(Error::Decode(_))
        ));
        let one_pixel = Limits {
            max_pixels: 1,
            ..limits
        };
        assert_eq!(
            decode(&page, &one_pixel).err(),
            Some(Error::Limit("too many pixels"))
        );
        let tiny_alloc = Limits {
            max_alloc: 7,
            ..limits
        };
        assert_eq!(
            decode(&page, &tiny_alloc).err(),
            Some(Error::Limit("decoder memory"))
        );
    }

    #[test]
    fn limits_and_garbage() {
        let page = jpeg(1000, 1000, None, |_, _| [9; 3]);
        let tight = Limits {
            max_pixels: 999_999,
            ..Limits::default()
        };
        assert_eq!(
            decode(&page, &tight).err(),
            Some(Error::Limit("too many pixels"))
        );
        let tiny_alloc = Limits {
            max_alloc: 1024,
            ..Limits::default()
        };
        assert!(matches!(decode(&page, &tiny_alloc), Err(Error::Limit(_))));

        assert!(matches!(
            decode(b"not an image", &Limits::default()),
            Err(Error::Unsupported(_))
        ));
        // A cut JPEG decodes with its missing rows filled, as browsers show it;
        // a cut PNG does not.
        let png = koma_fixtures::png::page(900, 1300, 3);
        assert!(matches!(
            decode(&png[..png.len() / 3], &Limits::default()),
            Err(Error::Decode(_))
        ));
        let mut avif = b"\0\0\0\x1cftypavif".to_vec();
        avif.resize(64, 0);
        assert!(matches!(
            decode(&avif, &Limits::default()),
            Err(Error::Decode(_))
        ));
        assert!(matches!(
            decode(&[0xff, 0x0a, 0, 0], &Limits::default()),
            Err(Error::Decode(_))
        ));
    }

    /// A lossless JPEG XL page (a bare codestream), RGB or gray.
    fn jxl(w: usize, h: usize, gray: bool, pixel: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
        let data: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let p = pixel(i % w, i / w);
                if gray { vec![p[0]] } else { p.to_vec() }
            })
            .collect();
        let space = if gray {
            ColorSpace::Luma
        } else {
            ColorSpace::RGB
        };
        let mut out = Vec::new();
        zune_jpegxl::JxlSimpleEncoder::new(
            &data,
            EncoderOptions::new(w, h, space, BitDepth::Eight),
        )
        .encode(&mut out)
        .unwrap();
        out
    }

    #[test]
    fn jxl_pages_are_decoded_and_get_a_screen_copy() {
        let page = jxl(1000, 1500, false, |x, y| {
            [(x % 256) as u8, (y % 256) as u8, 40]
        });
        assert!(is_jxl(&page), "a made-up JPEG XL page");
        // Lossless: the very pixels.
        let p = decode(&page, &Limits::default()).unwrap();
        assert_eq!((p.width, p.height, p.gray), (1000, 1500, false));
        assert_eq!(&p.data[..6], &[0, 0, 40, 1, 0, 40]);
        // Browsers cannot show it: a screen copy at its own size.
        let cs = copies(&page, "jxl");
        let screen = cs
            .iter()
            .find(|c| c.kind == crate::copies::Kind::Screen)
            .expect("a screen copy");
        assert_eq!((screen.width, screen.height), (1000, 1500));
        for c in &cs {
            let m = mean_rgb(&c.bytes);
            assert!((m[2] - 40.0).abs() < 4.0, "{c:?}: {m:?}");
        }
        // Gray stays gray.
        let gray = jxl(200, 300, true, |x, _| [(x % 256) as u8; 3]);
        let p = decode(&gray, &Limits::default()).unwrap();
        assert!(p.gray);
        assert_eq!(p.data.len(), 200 * 300);
    }

    /// 64 bytes that ask for 1024 x 1024 pixels five times over: four frames
    /// kept for later ones, and one drawn on them.
    #[test]
    fn a_jxl_of_many_frames_stays_within_its_memory() {
        let page = [
            0xff, 0x0a, 0xfe, 0x1f, 0x00, 0x00, 0xf0, 0xff, 0x00, 0x00, 0x00, 0x22, 0x01, 0x0c,
            0x46, 0x02, 0x14, 0x00, 0x2b, 0x00, 0x7c, 0xbe, 0x01, 0x0c, 0x56, 0x02, 0x14, 0x00,
            0x2b, 0x00, 0x7c, 0xbe, 0x01, 0x0c, 0x66, 0x02, 0x14, 0x00, 0x2b, 0x00, 0x7c, 0xbe,
            0x01, 0x0c, 0x76, 0x02, 0x14, 0x00, 0x2b, 0x00, 0x7c, 0xbe, 0x01, 0x08, 0x46, 0x24,
            0x00, 0x14, 0x00, 0x2b, 0x00, 0x7c, 0xbe, 0x01,
        ];
        let pixels = 1024 * 1024;
        let limits = |max_alloc| Limits {
            max_alloc,
            ..Limits::default()
        };
        assert_eq!(decode(&page, &limits(512 << 20)).unwrap().width, 1024);
        // Enough for a picture of its size, not for all it keeps.
        let one = limits(pixels * 3 * JXL_BYTES_PER_SAMPLE);
        assert_eq!(
            decode(&page, &one).err(),
            Some(Error::Limit("decoder memory"))
        );
    }

    #[test]
    fn jxl_limits_come_before_decoding() {
        let page = jxl(1000, 1000, false, |x, y| [x as u8, y as u8, 9]);
        let tight = Limits {
            max_pixels: 999_999,
            ..Limits::default()
        };
        assert_eq!(
            decode(&page, &tight).err(),
            Some(Error::Limit("too many pixels"))
        );
        // Over its memory: refused as well, not a blow-up.
        let tiny_alloc = Limits {
            max_alloc: 64 * 1024,
            ..Limits::default()
        };
        assert!(matches!(decode(&page, &tiny_alloc), Err(Error::Limit(_))));
        // Cut short: an error, not a panic.
        assert!(matches!(
            decode(&page[..page.len() / 2], &Limits::default()),
            Err(Error::Decode(_))
        ));
    }

    #[test]
    fn heic_pages_are_decoded_upright_and_get_a_screen_copy() {
        // Made-up pictures (heic-tracer's test files).
        let plain = include_bytes!("../tests/heic/plain.heic");
        let turned = include_bytes!("../tests/heic/rotate1.heic");
        assert!(is_heic(plain) && !is_jxl(plain));
        let p = decode(plain, &Limits::default()).unwrap();
        assert!(!p.gray);
        assert_eq!(p.data.len(), (p.width * p.height * 3) as usize);
        // The same picture, turned a quarter to the left by its file: once.
        let t = decode(turned, &Limits::default()).unwrap();
        assert_eq!((t.width, t.height), (p.height, p.width));
        let at = |p: &Pixels, x: u32, y: u32| {
            let i = ((y * p.width + x) * 3) as usize;
            [p.data[i], p.data[i + 1], p.data[i + 2]]
        };
        for (x, y) in [(3, 5), (40, 20), (p.width - 1, 0)] {
            assert_eq!(at(&t, y, p.width - 1 - x), at(&p, x, y), "{x}, {y}");
        }
        // Browsers cannot show it: a screen copy at its own size.
        let cs = copies(plain, "heic");
        let screen = cs
            .iter()
            .find(|c| c.kind == crate::copies::Kind::Screen)
            .expect("a screen copy");
        assert_eq!((screen.width, screen.height), (p.width, p.height));
        let (want, got) = (mean_rgb(plain), mean_rgb(&screen.bytes));
        for i in 0..3 {
            assert!((want[i] - got[i]).abs() < 4.0, "{got:?} != {want:?}");
        }
    }

    #[test]
    fn heic_pages_in_ten_bits_and_with_alpha() {
        let ten = include_bytes!("../tests/heic/grid_10bit_rotated.heic");
        assert_eq!(heic_tracer::read_info(ten).unwrap().bit_depth, 10);
        let p = decode(ten, &Limits::default()).unwrap();
        assert_eq!(p.data.len(), (p.width * p.height * 3) as usize);
        // Transparency on white, like paper.
        let clear = include_bytes!("../tests/heic/alpha.heic");
        let raw = heic_tracer::decode(clear).unwrap();
        let heic_tracer::Pixels::U8(rgba) = &raw.pixels else {
            panic!("8 bits")
        };
        assert_eq!((raw.channels, raw.premultiplied_alpha), (4, false));
        let p = decode(clear, &Limits::default()).unwrap();
        for (got, px) in p
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(rgba.as_chunks::<4>().0)
        {
            assert_eq!(*got, [px[0], px[1], px[2]].map(|v| over_white(v, px[3])));
        }
    }

    #[test]
    fn heic_limits_come_before_decoding() {
        let page = include_bytes!("../tests/heic/plain.heic");
        let info = heic_tracer::read_info(page).unwrap();
        let pixels = u64::from(info.width) * u64::from(info.height);
        let limits = |max_pixels, max_alloc| Limits {
            max_pixels,
            max_alloc,
        };
        assert_eq!(
            decode(page, &limits(pixels - 1, 1 << 29)).err(),
            Some(Error::Limit("too many pixels"))
        );
        assert_eq!(
            decode(page, &limits(pixels, pixels * 5)).err(),
            Some(Error::Limit("decoder memory"))
        );
        // Cut short: an error, not a panic.
        assert!(matches!(
            decode(&page[..page.len() / 2], &Limits::default()),
            Err(Error::Decode(_))
        ));
        // AVIF and other files with the same boxes are not taken for HEIC.
        assert!(!is_heic(&avif(8, 8, 8, |_, _| [9, 9, 9, 255])));
        assert!(!is_heic(b"\0\0\0\x14ftypisom\0\0\0\0mp42"));
    }

    #[test]
    fn avif_pages_are_decoded() {
        let page = avif(1000, 1500, 8, |x, y| {
            [(x % 256) as u8, (y % 256) as u8, 40, 255]
        });
        assert_eq!(
            image::guess_format(&page).unwrap(),
            ImageFormat::Avif,
            "a made-up AVIF page"
        );
        // The same picture as the page, in each copy.
        let page_mean = mean_rgb(&page);
        assert!((page_mean[2] - 40.0).abs() < 4.0, "{page_mean:?}");
        let cs = copies(&page, "avif");
        assert!(!cs.is_empty());
        for c in &cs {
            let m = mean_rgb(&c.bytes);
            for i in 0..3 {
                assert!(
                    (m[i] - page_mean[i]).abs() < 4.0,
                    "{c:?}: {m:?} != {page_mean:?}"
                );
            }
        }
    }

    #[test]
    fn avif_pages_in_ten_bits_gray_and_with_alpha() {
        // Ten bits a sample: decoded to sixteen, brought back to eight.
        let ten = avif(200, 300, 10, |_, _| [200, 60, 30, 255]);
        let p = decode(&ten, &Limits::default()).unwrap();
        assert!(!p.gray);
        let m = mean_rgb(&ten);
        for (got, want) in m.into_iter().zip([200.0, 60.0, 30.0]) {
            assert!((got - want).abs() < 4.0, "{m:?}");
        }
        // A gray page is gray.
        let gray = avif(200, 300, 8, |x, _| {
            let v = (x % 256) as u8;
            [v, v, v, 255]
        });
        let p = decode(&gray, &Limits::default()).unwrap();
        assert!(p.gray);
        assert_eq!(p.data.len(), 200 * 300);
        // Transparency on white, like paper.
        let clear = avif(200, 300, 8, |_, _| [0, 0, 0, 0]);
        let p = decode(&clear, &Limits::default()).unwrap();
        assert!(p.data.iter().all(|&v| v > 245), "not white");
    }

    #[test]
    fn avif_limits_come_before_decoding() {
        let page = avif(1000, 1000, 8, |_, _| [9, 9, 9, 255]);
        let tight = Limits {
            max_pixels: 999_999,
            ..Limits::default()
        };
        assert_eq!(
            decode(&page, &tight).err(),
            Some(Error::Limit("too many pixels"))
        );
        let tiny_alloc = Limits {
            max_alloc: 1024 * 1024,
            ..Limits::default()
        };
        assert_eq!(
            decode(&page, &tiny_alloc).err(),
            Some(Error::Limit("decoder memory"))
        );
        // Cut short: an error, not a panic.
        assert!(matches!(
            decode(&page[..page.len() / 2], &Limits::default()),
            Err(Error::Decode(_))
        ));
    }
}
