//! One H.264 or HEVC key frame decoded, for a video's thumbnail
//! (docs/video-thumbnails.md): [`decode_h264`] and [`decode_hevc`].
//!
//! The decoders are threers' (threers-codec 0.1.2, MIT, LICENSE-threers):
//! pure Rust, written for the specifications, bit-exact against ffmpeg on
//! the clips tried. They are vendored rather than depended on (a young
//! crate with one author, inside a larger project), with only what they
//! need from the rest of threers; this file and the module files are
//! Koma-1's. They run without threads (threers' thread pool is its
//! `parallel` feature, left out), as the sandbox's child needs: Koma-1
//! calls them only there. A picture larger than any level allows (over
//! 35.6 million pixels) is refused before its planes are made.

pub mod bitstream;
// Vendored whole: their thread pool's methods go unused without one.
#[allow(dead_code)]
pub mod decode;
pub mod h264;
pub mod hevc;

pub use decode::picture::{ChromaFormat, DecodedFrame};

// threers' helpers for its thread pool, as it has them without one: work
// runs on the calling thread, in order.

/// Whether a caller may wait on a thread pool: never, there is none.
pub(crate) fn pool_can_serve_caller() -> bool {
    false
}

/// Runs `f` at once, on this thread.
pub(crate) fn spawn(f: impl FnOnce() + Send + 'static) {
    f()
}

/// Runs `f` on each of `items` in turn.
pub(crate) fn for_each_owned<T: Send>(items: Vec<T>, f: impl Fn(T) + Sync + Send) {
    items.into_iter().for_each(f)
}

/// Whether [`for_each_owned`] uses more than one thread: no.
pub(crate) fn threaded() -> bool {
    false
}

/// Why a frame was not decoded: the decoder's message.
pub type Error = String;

/// The NAL units of `sample` (each after a big-endian length of `size`
/// bytes, as MP4 and Matroska store them).
fn nal_units(sample: &[u8], size: usize) -> Result<Vec<&[u8]>, Error> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < sample.len() {
        let head = sample
            .get(at..at + size)
            .ok_or_else(|| "a NAL unit's length is cut".to_owned())?;
        let n = head.iter().fold(0usize, |n, &b| (n << 8) | usize::from(b));
        at += size;
        let nal = sample
            .get(at..at + n)
            .ok_or_else(|| "a NAL unit runs past the frame".to_owned())?;
        out.push(nal);
        at += n;
    }
    Ok(out)
}

/// The first picture of `frames`, or why there is none.
fn first(mut pictures: Vec<DecodedFrame>) -> Result<DecodedFrame, Error> {
    if pictures.is_empty() {
        return Err("no picture decoded".into());
    }
    Ok(pictures.swap_remove(0))
}

/// Reads a big-endian number of `n` bytes at `at`.
fn be(b: &[u8], at: usize, n: usize) -> Result<usize, Error> {
    let s = b
        .get(at..at + n)
        .ok_or_else(|| "the configuration record is cut".to_owned())?;
    Ok(s.iter().fold(0usize, |v, &x| (v << 8) | usize::from(x)))
}

/// The key frame `sample` of an H.264 track whose `avcC` record is
/// `avcc` (its parameter sets, and the size of NAL unit lengths).
pub fn decode_h264(avcc: &[u8], sample: &[u8]) -> Result<DecodedFrame, Error> {
    let mut d = decode::h264::H264Decoder::new();
    // avcC: version, profile, compatibility, level, then the length size,
    // the SPSs and the PPSs, each after a 16-bit length.
    let size = (be(avcc, 4, 1)? & 3) + 1;
    let mut at = 5;
    for mask in [0x1F, 0xFF] {
        let count = be(avcc, at, 1)? & mask;
        at += 1;
        for _ in 0..count {
            let n = be(avcc, at, 2)?;
            let nal = avcc
                .get(at + 2..at + 2 + n)
                .ok_or_else(|| "the configuration record is cut".to_owned())?;
            d.decode_nal(nal)?;
            at += 2 + n;
        }
    }
    for nal in nal_units(sample, size)? {
        d.decode_nal(nal)?;
    }
    d.finish_picture();
    first(d.take_pictures().into_iter().map(|p| p.frame).collect())
}

/// The key frame `sample` of an HEVC track whose `hvcC` record is `hvcc`
/// (its parameter sets in arrays, and the size of NAL unit lengths).
pub fn decode_hevc(hvcc: &[u8], sample: &[u8]) -> Result<DecodedFrame, Error> {
    let mut d = decode::hevc::HevcDecoder::new();
    // hvcC: 21 bytes, then the length size, then arrays of NAL units.
    let size = (be(hvcc, 21, 1)? & 3) + 1;
    let arrays = be(hvcc, 22, 1)?;
    let mut at = 23;
    for _ in 0..arrays {
        let count = be(hvcc, at + 1, 2)?;
        at += 3;
        for _ in 0..count {
            let n = be(hvcc, at, 2)?;
            let nal = hvcc
                .get(at + 2..at + 2 + n)
                .ok_or_else(|| "the configuration record is cut".to_owned())?;
            d.decode_nal(nal)?;
            at += 2 + n;
        }
    }
    for nal in nal_units(sample, size)? {
        d.decode_nal(nal)?;
    }
    d.flush_output();
    first(d.take_pictures().into_iter().map(|p| p.frame).collect())
}
