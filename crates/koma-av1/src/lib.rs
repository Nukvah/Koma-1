//! One AV1 frame decoded, for a video's thumbnail (docs/video-thumbnails.md):
//! rav1d on one thread, behind one safe function, [`decode`].
//!
//! rav1d is a Rust port of dav1d and keeps dav1d's C-style API: pointers,
//! reference counts and `extern "C"` functions, where a panic cannot unwind
//! and aborts the process. That is why Koma-1 calls it only in the
//! sandbox's child (`koma::sandbox`), and why it runs on one thread here:
//! the child may not start any.
//!
//! With koma-avif and koma-webp, the only crates of the workspace that use
//! `unsafe`: the calls into rav1d. Every picture and buffer it hands out is
//! released by a guard, whatever happens; the planes are copied out before.

use std::fmt;
use std::mem::MaybeUninit;
use std::ptr::{self, NonNull};

use rav1d::include::dav1d::data::Dav1dData;
use rav1d::include::dav1d::dav1d::{Dav1dContext, Dav1dSettings};
use rav1d::include::dav1d::headers::{
    DAV1D_PIXEL_LAYOUT_I400, DAV1D_PIXEL_LAYOUT_I420, DAV1D_PIXEL_LAYOUT_I422,
    DAV1D_PIXEL_LAYOUT_I444,
};
use rav1d::include::dav1d::picture::Dav1dPicture;
use rav1d::src::lib::{
    dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings, dav1d_get_picture,
    dav1d_open, dav1d_picture_unref, dav1d_send_data,
};

/// Why a frame was not decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// More pixels than allowed (`max_pixels`), refused before decoding.
    TooBig,
    /// rav1d refused the data, with its error number.
    Decoder(u32),
    /// It decoded no picture, or one it cannot describe.
    NoPicture(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooBig => write!(f, "too many pixels"),
            Error::Decoder(n) => write!(f, "rav1d error {n}"),
            Error::NoPicture(why) => write!(f, "no picture: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// A decoded picture: its planes as they came out, one sample a `u16`
/// whatever the depth, each plane `width` samples a row, no padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Yuv {
    pub width: u32,
    pub height: u32,
    /// Bits a sample: 8, 10 or 12.
    pub depth: u8,
    /// How much the chroma planes are subsampled, horizontally and
    /// vertically (1: halved); `None` for a picture without chroma.
    pub chroma: Option<(u8, u8)>,
    /// Y, then U and V (empty without chroma).
    pub planes: [Vec<u16>; 3],
    /// The plane widths and heights, in the same order.
    pub sizes: [(u32, u32); 3],
    /// The sequence header's matrix coefficients (ITU-T H.273 code; 2:
    /// unspecified) and whether samples use the full range.
    pub matrix: u8,
    pub full_range: bool,
}

/// Decodes the one frame in `obus` (low-overhead AV1 OBUs: a sequence
/// header, then a key frame), refusing a frame of more than `max_pixels`.
pub fn decode(obus: &[u8], max_pixels: u64) -> Result<Yuv, Error> {
    let limit = u32::try_from(max_pixels).unwrap_or(u32::MAX).max(1);
    let decoder = Decoder::open(limit)?;
    let picture = decoder.decode(obus)?;
    picture.copy_out()
}

/// A rav1d context, closed when dropped.
struct Decoder {
    ctx: Option<Dav1dContext>,
}

impl Decoder {
    fn open(frame_size_limit: u32) -> Result<Self, Error> {
        let mut ctx = None;
        #[allow(unsafe_code)]
        // SAFETY: `dav1d_default_settings` writes every field of the
        // settings before they are read; `dav1d_open` reads them and
        // writes the context, which is only used through `Decoder`.
        let res = unsafe {
            let mut settings = MaybeUninit::<Dav1dSettings>::uninit();
            dav1d_default_settings(NonNull::from(&mut settings).cast());
            let settings = settings.assume_init_mut();
            // One thread: no worker thread is started. One frame in
            // flight: the picture is out as soon as it is decoded.
            settings.n_threads = 1;
            settings.max_frame_delay = 1;
            // Grain is part of the picture as players show it.
            settings.apply_grain = 1;
            settings.frame_size_limit = frame_size_limit;
            dav1d_open(Some(NonNull::from(&mut ctx)), Some(NonNull::from(settings)))
        };
        let decoder = Decoder { ctx };
        if res.0 != 0 || decoder.ctx.is_none() {
            return Err(Error::Decoder(res.0.unsigned_abs()));
        }
        Ok(decoder)
    }

    /// Sends `obus` and takes the last picture they decode to.
    fn decode(&self, obus: &[u8]) -> Result<Picture, Error> {
        let ctx = self.ctx.ok_or(Error::NoPicture("decoder closed"))?;
        if obus.is_empty() {
            return Err(Error::NoPicture("no data"));
        }
        let mut data = Data::copy_of(obus)?;
        let mut last: Option<Picture> = None;
        loop {
            #[allow(unsafe_code)]
            // SAFETY: `ctx` is open; `data` holds a buffer made by
            // `dav1d_data_create`, which `dav1d_send_data` takes (or leaves).
            let sent = unsafe { dav1d_send_data(Some(ctx), Some(NonNull::from(&mut *data.0))) };
            if sent.0 == 0 {
                break;
            }
            // Still holding a picture: take it out, then send the rest.
            match Picture::get(ctx) {
                Some(p) => last = Some(p),
                None => return Err(Error::Decoder(sent.0.unsigned_abs())),
            }
        }
        drop(data);
        while let Some(p) = Picture::get(ctx) {
            last = Some(p);
        }
        last.ok_or(Error::NoPicture("nothing decoded"))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: `ctx` came from `dav1d_open` (or is `None`, which
        // `dav1d_close` takes); no picture of it outlives the decoder.
        unsafe {
            dav1d_close(Some(NonNull::from(&mut self.ctx)));
        }
    }
}

/// Data sent to the decoder, released when dropped.
struct Data(Box<Dav1dData>);

impl Data {
    fn copy_of(bytes: &[u8]) -> Result<Self, Error> {
        let mut data = Data(Box::default());
        #[allow(unsafe_code)]
        // SAFETY: `dav1d_data_create` returns a buffer of `bytes.len()`
        // bytes (or null), which `bytes` is copied into.
        unsafe {
            let buf = dav1d_data_create(Some(NonNull::from(&mut *data.0)), bytes.len());
            let Some(buf) = NonNull::new(buf) else {
                return Err(Error::NoPicture("out of memory"));
            };
            ptr::copy_nonoverlapping(bytes.as_ptr(), buf.as_ptr(), bytes.len());
        }
        Ok(data)
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: what the decoder did not take is released, once.
        unsafe {
            dav1d_data_unref(Some(NonNull::from(&mut *self.0)));
        }
    }
}

/// A decoded picture, released when dropped.
struct Picture(Box<Dav1dPicture>);

impl Picture {
    /// The next picture of `ctx`, if it has one.
    fn get(ctx: Dav1dContext) -> Option<Picture> {
        let mut p = Picture(Box::default());
        #[allow(unsafe_code)]
        // SAFETY: `ctx` is open; on success the picture holds a reference
        // that `Drop` releases; on failure it is left empty (and
        // unreferencing an empty picture does nothing).
        let res = unsafe { dav1d_get_picture(Some(ctx), Some(NonNull::from(&mut *p.0))) };
        (res.0 == 0).then_some(p)
    }

    /// Its planes, copied into a [`Yuv`].
    fn copy_out(&self) -> Result<Yuv, Error> {
        let p = &*self.0;
        let (w, h) = (p.p.w, p.p.h);
        if w <= 0 || h <= 0 {
            return Err(Error::NoPicture("empty"));
        }
        let (width, height) = (w as u32, h as u32);
        let depth = match p.p.bpc {
            8 => 8u8,
            10 => 10,
            12 => 12,
            _ => return Err(Error::NoPicture("bit depth")),
        };
        let chroma = match p.p.layout {
            DAV1D_PIXEL_LAYOUT_I400 => None,
            DAV1D_PIXEL_LAYOUT_I420 => Some((1u8, 1u8)),
            DAV1D_PIXEL_LAYOUT_I422 => Some((1, 0)),
            DAV1D_PIXEL_LAYOUT_I444 => Some((0, 0)),
            _ => return Err(Error::NoPicture("pixel layout")),
        };
        let wide = depth > 8;
        let mut planes: [Vec<u16>; 3] = Default::default();
        let mut sizes = [(0u32, 0u32); 3];
        for (n, plane) in planes.iter_mut().enumerate() {
            let (sx, sy) = match (n, chroma) {
                (0, _) => (0, 0),
                (_, Some(ss)) => ss,
                (_, None) => break,
            };
            let pw = (width + u32::from(sx)) >> sx;
            let ph = (height + u32::from(sy)) >> sy;
            let stride = p.stride[usize::from(n != 0)];
            let sample = if wide { 2 } else { 1 };
            let row = pw as usize * sample;
            let Some(data) = p.data[n] else {
                return Err(Error::NoPicture("missing plane"));
            };
            if stride <= 0 || (stride as usize) < row {
                return Err(Error::NoPicture("stride"));
            }
            let stride = stride as usize;
            let mut out = Vec::with_capacity(pw as usize * ph as usize);
            for y in 0..ph as usize {
                #[allow(unsafe_code)]
                // SAFETY: rav1d allocates `stride` bytes for each of the
                // plane's `ph` rows; a row holds `pw` samples of `sample`
                // bytes, which `row` is (checked against `stride` above).
                let bytes = unsafe {
                    std::slice::from_raw_parts(data.as_ptr().cast::<u8>().add(y * stride), row)
                };
                if wide {
                    out.extend(
                        bytes
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| u16::from_ne_bytes(*b)),
                    );
                } else {
                    out.extend(bytes.iter().map(|&b| u16::from(b)));
                }
            }
            *plane = out;
            sizes[n] = (pw, ph);
        }
        #[allow(unsafe_code)]
        // SAFETY: the sequence header lives as long as the picture holds it.
        let header = p.seq_hdr.map(|s| unsafe { s.as_ref() });
        let (matrix, full_range) =
            header.map_or((2, false), |s| (s.mtrx as u8, s.color_range != 0));
        Ok(Yuv {
            width,
            height,
            depth,
            chroma,
            planes,
            sizes,
            matrix,
            full_range,
        })
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: the reference `dav1d_get_picture` gave (or none) is
        // released once.
        unsafe {
            dav1d_picture_unref(Some(NonNull::from(&mut *self.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_and_noise_are_errors() {
        assert!(decode(&[], 1 << 20).is_err());
        assert!(decode(&[0x12, 0x00, 0x0a, 0x05, 1, 2, 3, 4, 5], 1 << 20).is_err());
    }
}
