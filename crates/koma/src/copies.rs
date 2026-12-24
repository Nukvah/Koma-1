//! Page copies, originals first (docs/prototype/page-copies-plan.md): the
//! reader shows a page's own file, and a copy is made only where that file
//! is too heavy to show or cannot be shown at all.
//!
//! - A **cover** ([`Kind::Cover`]) for a book's cover page, and a
//!   **thumbnail** ([`Kind::Thumb`]) for every page: each brought down until
//!   it just fills its box ([`COVER_BOX`], [`THUMB_BOX`]), as cards crop
//!   covers to 2:3 (`object-fit: cover`), so a landscape photo is as sharp
//!   in its card as a portrait page.
//! - A **screen copy** ([`Kind::Screen`]) for a page bigger than its
//!   library's [`Screen`] threshold, or in a format browsers cannot show
//!   ([`shown_by_browsers`]): brought down to the setting's edge.
//! - Covers and thumbnails are AVIF through libaom ([`Kind::avif`]: 10-bit,
//!   tuned for image quality, at the owner's settings), each with a JPEG
//!   next to it for browsers without AVIF ([`formats`]); screen copies are
//!   JPEG only. JPEGs go through jpegli, chroma at full resolution (4:4:4),
//!   at their kind's quality ([`Kind::quality`]); gray pages stay gray in
//!   both. Each is made from the original, once: never from another copy.
//! - A screen copy no smaller than the original is dropped, the original
//!   serves, unless browsers cannot show the original. Covers and
//!   thumbnails are kept whatever their bytes: a grid of them would
//!   otherwise decode whole pages (a 2880 x 2161 WebP is six times the
//!   pixels of a cover), where a few KB more on disk cost nothing.
//!
//! Pages are decoded by [`variants::decode`], with its [`Limits`].

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Mutex, mpsc};

use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

use crate::blobs::BlobStore;
use crate::catalog::{self, Catalog, CopyTask};
use crate::log;
use crate::scan::ScanError;
use crate::variants::{self, Error, JobEnd, Limits, Pixels};

/// Raised when what copies are made, or how, changes: older ones are made
/// again.
/// 2: covers and thumbnails in AVIF, with a JPEG at quality 90 for
/// browsers without it. 3: covers and thumbnails kept even when not
/// smaller than the page. A page keeps serving the copies of the version
/// it was made with until the worker makes it again.
pub const VERSION: i64 = 3;

/// The box a cover fills: a card at most about 300 CSS pixels wide, 2:3,
/// on a 2x screen.
pub const COVER_BOX: (u32, u32) = (600, 900);

/// The box a thumbnail fills: the reader's scrubber and page grids.
pub const THUMB_BOX: (u32, u32) = (240, 360);

/// jpegli quality of covers' JPEG: distance 1.0. Only browsers without
/// AVIF take it ([`COVER_AVIF`]).
pub const COVER_QUALITY: f32 = 90.0;

/// jpegli quality of thumbnails' JPEG: distance 1.0, as covers'.
pub const THUMB_QUALITY: f32 = 90.0;

/// Covers in AVIF: quality 91, speed 6, 10-bit, tuned for image quality.
/// The owner saw no difference up to 92, which is a fifth bigger; speed 6
/// takes about 0.3 s on one core, where speed 1 took 10 to 20.
pub const COVER_AVIF: koma_avif::Options = koma_avif::Options {
    quality: 91,
    speed: 6,
    depth: 10,
    tune_iq: true,
};

/// Thumbnails in AVIF: quality 85, speed 6, 10-bit, tuned for image
/// quality. Every page has one, so the owner chose speed 6 (under 0.1 s on
/// one core, against 1 to 5 s at speed 1 for files about 5% smaller), and
/// raised the quality from 80 to make up for it.
pub const THUMB_AVIF: koma_avif::Options = koma_avif::Options {
    quality: 85,
    speed: 6,
    depth: 10,
    tune_iq: true,
};

/// jpegli quality of screen copies: distance 0.46 (jpegli's distance is
/// `0.1 + (100 - quality) * 0.09`). The owner chose it over 92 (0.82), whose
/// faults could be seen on photos.
pub const SCREEN_QUALITY: f32 = 96.0;

/// A page whose long edge is at least this many times its short one is a
/// strip (a webtoon) or a panorama: the screen copy is sized by its short
/// edge, so a strip is not brought down to a sliver.
pub const STRIP_RATIO: u32 = 3;

/// What a copy is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Cover,
    Thumb,
    Screen,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Cover, Kind::Thumb, Kind::Screen];

    /// Its name in the catalogue and in blob file names.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Cover => "cover",
            Kind::Thumb => "thumb",
            Kind::Screen => "screen",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Kind::ALL.into_iter().find(|k| k.name() == s)
    }

    /// jpegli quality (1 to 100).
    pub fn quality(self) -> f32 {
        match self {
            Kind::Cover => COVER_QUALITY,
            Kind::Thumb => THUMB_QUALITY,
            Kind::Screen => SCREEN_QUALITY,
        }
    }

    /// Its AVIF's settings, for the kinds made in AVIF too.
    pub fn avif(self) -> Option<koma_avif::Options> {
        match self {
            Kind::Cover => Some(COVER_AVIF),
            Kind::Thumb => Some(THUMB_AVIF),
            Kind::Screen => None,
        }
    }
}

/// The files a copy of `kind` made with `version` has, by extension, the
/// one shown first first: from version 2, covers and thumbnails in AVIF
/// and JPEG; before, and screen copies, JPEG only.
pub fn formats(kind: Kind, version: i64) -> &'static [&'static str] {
    if version >= 2 && kind.avif().is_some() {
        &["avif", "jpg"]
    } else {
        &["jpg"]
    }
}

/// A library's screen copy setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Screen {
    /// Long edge 2560, for pages over 3000.
    #[default]
    Edge2560,
    /// Long edge 3200, for pages over 3700: for reading on a 4K screen.
    Edge3200,
}

impl Screen {
    pub const ALL: [Screen; 2] = [Screen::Edge2560, Screen::Edge3200];

    /// The copy's edge (long, or short for a strip).
    pub fn edge(self) -> u32 {
        match self {
            Screen::Edge2560 => 2560,
            Screen::Edge3200 => 3200,
        }
    }

    /// A page whose edge is over this gets a copy.
    pub fn threshold(self) -> u32 {
        match self {
            Screen::Edge2560 => 3000,
            Screen::Edge3200 => 3700,
        }
    }

    /// The setting whose [`Screen::edge`] is `edge`, as stored.
    pub fn from_edge(edge: u32) -> Option<Self> {
        Screen::ALL.into_iter().find(|s| s.edge() == edge)
    }
}

/// Formats every browser Koma-1 serves shows as they are. Others (JPEG XL,
/// HEIC, BMP) are read through their copies.
pub fn shown_by_browsers(format: &str) -> bool {
    matches!(format, "jpg" | "png" | "webp" | "gif" | "avif")
}

/// A copy to make: its kind and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub kind: Kind,
    pub width: u32,
    pub height: u32,
}

/// The copies a page of `width` x `height` in `format` gets: its cover if
/// `cover`, its thumbnail, and its screen copy at `screen`, if any.
pub fn wanted(width: u32, height: u32, format: &str, screen: Screen, cover: bool) -> Vec<Wanted> {
    let mut out = Vec::new();
    if width == 0 || height == 0 {
        return out;
    }
    let shown = shown_by_browsers(format);
    let mut add = |kind, (w, h): (u32, u32)| {
        // JPEG stops at 65,500: no copy, the original serves (or, if
        // browsers cannot show it, the page has none: its error says so).
        if w <= koma_jpegli::MAX_DIMENSION && h <= koma_jpegli::MAX_DIMENSION {
            out.push(Wanted {
                kind,
                width: w,
                height: h,
            });
        }
    };
    if cover && let Some(size) = filling(width, height, COVER_BOX, shown) {
        add(Kind::Cover, size);
    }
    if let Some(size) = filling(width, height, THUMB_BOX, shown) {
        add(Kind::Thumb, size);
    }
    let (long, short) = (width.max(height), width.min(height));
    let edge = if long >= short.saturating_mul(STRIP_RATIO) {
        short
    } else {
        long
    };
    if edge > screen.threshold() {
        add(Kind::Screen, scaled(width, height, screen.edge(), edge));
    } else if !shown {
        // A page browsers cannot show: its copy at its own size, or
        // brought down to the setting's edge if it is between that and the
        // threshold.
        add(
            Kind::Screen,
            scaled(width, height, screen.edge().min(edge), edge),
        );
    }
    out
}

/// The size of `width` x `height` brought down until it just fills `bx`
/// (both sides at least the box's), or `None` if it already does not
/// (then the original serves), unless it must be made anyway (`!shown`),
/// at its own size.
fn filling(width: u32, height: u32, (bw, bh): (u32, u32), shown: bool) -> Option<(u32, u32)> {
    // Scale: max(bw / width, bh / height), compared without floats.
    let by_width = u64::from(bw) * u64::from(height) >= u64::from(bh) * u64::from(width);
    let (target, of) = if by_width { (bw, width) } else { (bh, height) };
    if target < of {
        Some(scaled(width, height, target, of))
    } else if !shown {
        Some((width, height))
    } else {
        None
    }
}

/// The copies a video's frame of `width` x `height` gets: its thumbnail
/// alone, filling [`THUMB_BOX`], or at its own size if smaller (no
/// original can serve in its place).
pub fn wanted_video(width: u32, height: u32) -> Vec<Wanted> {
    match filling(width, height, THUMB_BOX, false) {
        Some((w, h))
            if w > 0
                && h > 0
                && w <= koma_jpegli::MAX_DIMENSION
                && h <= koma_jpegli::MAX_DIMENSION =>
        {
            vec![Wanted {
                kind: Kind::Thumb,
                width: w,
                height: h,
            }]
        }
        _ => Vec::new(),
    }
}

/// `width` x `height` scaled by `to / of`, each side rounded, at least 1.
fn scaled(width: u32, height: u32, to: u32, of: u32) -> (u32, u32) {
    let side = |s: u32| {
        let v = (u64::from(s) * u64::from(to) * 2 + u64::from(of)) / (u64::from(of) * 2);
        u32::try_from(v.max(1)).unwrap_or(u32::MAX)
    };
    (side(width), side(height))
}

/// A copy shown in a page's place, as the catalogue gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyRef {
    /// One of this chain, made with `version` (a page keeps those of the
    /// version it was made with until it is made again).
    New {
        kind: Kind,
        width: u32,
        version: i64,
    },
    /// One of the chain before schema 27 (`old_copies`): shown until the
    /// page has its new copies, then removed.
    Old {
        width: u32,
        version: i64,
        format: String,
    },
}

impl CopyRef {
    /// Its URLs, for the page `hash`.
    pub fn src(&self, hash: &blake3::Hash) -> Src {
        match self {
            CopyRef::New {
                kind,
                width,
                version,
            } => Src::of(hash, *kind, *width, *version),
            CopyRef::Old {
                width,
                version,
                format,
            } => Src::only(format!(
                "/p/{}.{}",
                hash.to_hex(),
                crate::blobs::variant_suffix(*width, *version, format)
            )),
        }
    }
}

/// Where a picture is: its AVIF, for a `<source type="image/avif">`, if
/// it has one, and the URL every browser shows (a JPEG copy, or the page).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Src {
    pub avif: Option<String>,
    pub url: String,
}

impl Src {
    /// A picture with one file.
    pub fn only(url: String) -> Self {
        Src { avif: None, url }
    }

    /// A page's copy made with `version`.
    pub fn of(hash: &blake3::Hash, kind: Kind, width: u32, version: i64) -> Self {
        let formats = formats(kind, version);
        Src {
            avif: formats
                .contains(&"avif")
                .then(|| url(hash, kind, width, version, "avif")),
            url: url(hash, kind, width, version, "jpg"),
        }
    }
}

/// The URL of a page's copy:
/// `/p/<hash>.<kind>.<width>.c<version>.<format>`. The name says its size
/// and version, so it is cached for good.
pub fn url(hash: &blake3::Hash, kind: Kind, width: u32, version: i64, format: &str) -> String {
    format!(
        "/p/{}.{}",
        hash.to_hex(),
        crate::blobs::copy_suffix(kind, width, version, format)
    )
}

/// The picture shown for a cover: its copy ([`crate::catalog::Cover::copy`]),
/// else the page itself.
pub fn cover_src(c: &crate::catalog::Cover) -> Src {
    match &c.copy {
        Some(copy) => copy.src(&c.hash),
        None => Src::only(format!("/p/{}.{}", c.hash.to_hex(), c.format)),
    }
}

/// The picture shown for a page in a grid: its thumbnail, if it has one,
/// else the page itself (no bigger than a thumbnail, or not made yet).
pub fn thumb_src(
    catalog: &crate::catalog::Catalog,
    page: &crate::catalog::Page,
) -> Result<Src, crate::catalog::Error> {
    let version = catalog.copies_version(&page.hash)?.unwrap_or(VERSION);
    Ok(catalog
        .copies_of(&page.hash)?
        .into_iter()
        .find(|c| c.0 == Kind::Thumb)
        .map_or_else(
            || Src::only(crate::html::page_url(page)),
            |(kind, width, _)| Src::of(&page.hash, kind, width, version),
        ))
}

/// One made copy.
#[derive(Clone)]
pub struct Copy {
    pub kind: Kind,
    pub width: u32,
    pub height: u32,
    /// A JPEG.
    pub bytes: Vec<u8>,
    /// The AVIF, for the kinds made in AVIF too ([`Kind::avif`]).
    pub avif: Option<Vec<u8>>,
}

impl Copy {
    /// Its files: `(format, bytes)`, as [`formats`] names them.
    pub fn files(&self) -> Vec<(&'static str, &[u8])> {
        let mut out = Vec::with_capacity(2);
        if let Some(a) = &self.avif {
            out.push(("avif", a.as_slice()));
        }
        out.push(("jpg", self.bytes.as_slice()));
        out
    }

    /// The bytes of all its files.
    pub fn length(&self) -> u64 {
        self.files().iter().map(|f| f.1.len() as u64).sum()
    }
}

impl fmt::Debug for Copy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {}x{} ({} bytes, AVIF {:?})",
            self.kind.name(),
            self.width,
            self.height,
            self.bytes.len(),
            self.avif.as_ref().map(Vec::len)
        )
    }
}

/// The copies of a page, from its bytes in `format`: those of [`wanted`],
/// but for a screen copy no smaller than the page (when browsers can show
/// it).
pub fn make(
    bytes: &[u8],
    format: &str,
    limits: &Limits,
    screen: Screen,
    cover: bool,
) -> Result<Vec<Copy>, Error> {
    let pixels = variants::decode(bytes, limits)?;
    let wanted = wanted(pixels.width, pixels.height, format, screen, cover);
    // A page browsers cannot show keeps its screen copy whatever its size.
    let original_len = if shown_by_browsers(format) {
        bytes.len()
    } else {
        usize::MAX
    };
    from_pixels(pixels, &wanted, original_len)
}

/// `pixels` at each size of `wanted`, but for a screen copy no smaller
/// than `original_len` bytes.
fn from_pixels(pixels: Pixels, wanted: &[Wanted], original_len: usize) -> Result<Vec<Copy>, Error> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let pixel_type = if pixels.gray {
        PixelType::U8
    } else {
        PixelType::U8x3
    };
    let (page_width, page_height, gray) = (pixels.width, pixels.height, pixels.gray);
    let src = Image::from_vec_u8(page_width, page_height, pixels.data, pixel_type)
        .map_err(|e| Error::Encode(e.to_string()))?;
    let mut resizer = Resizer::new();
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    let mut out = Vec::with_capacity(wanted.len());
    for w in wanted {
        let data = if (w.width, w.height) == (page_width, page_height) {
            src.buffer().to_vec()
        } else {
            let mut dst = Image::new(w.width, w.height, pixel_type);
            resizer
                .resize(&src, &mut dst, &options)
                .map_err(|e| Error::Encode(e.to_string()))?;
            dst.into_vec()
        };
        let bytes =
            koma_jpegli::encode(&data, w.width, w.height, gray, w.kind.quality()).map_err(|e| {
                match e {
                    koma_jpegli::Error::Dimensions => Error::Limit("too large for JPEG"),
                    e => Error::Encode(e.to_string()),
                }
            })?;
        let avif = match w.kind.avif() {
            Some(options) => Some(
                koma_avif::encode_with(&data, w.width, w.height, gray, &options).map_err(|e| {
                    match e {
                        koma_avif::Error::Dimensions => Error::Limit("too large for AVIF"),
                        e => Error::Encode(e.to_string()),
                    }
                })?,
            ),
            None => None,
        };
        // A screen copy is there to save bytes: none, if it doesn't. Covers
        // and thumbnails save the browser decoding whole pages, so they
        // stay.
        if w.kind == Kind::Screen && bytes.len() >= original_len {
            continue;
        }
        out.push(Copy {
            kind: w.kind,
            width: w.width,
            height: w.height,
            bytes,
            avif,
        });
    }
    Ok(out)
}

/// `pixels` brought down (or up) to `width` x `height`, as copies are.
pub fn resized(pixels: Pixels, width: u32, height: u32) -> Result<Pixels, Error> {
    if (width, height) == (pixels.width, pixels.height) {
        return Ok(pixels);
    }
    let pixel_type = if pixels.gray {
        PixelType::U8
    } else {
        PixelType::U8x3
    };
    let gray = pixels.gray;
    let src = Image::from_vec_u8(pixels.width, pixels.height, pixels.data, pixel_type)
        .map_err(|e| Error::Encode(e.to_string()))?;
    let mut dst = Image::new(width, height, pixel_type);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new()
        .resize(&src, &mut dst, &options)
        .map_err(|e| Error::Encode(e.to_string()))?;
    Ok(Pixels {
        width,
        height,
        gray,
        data: dst.into_vec(),
    })
}

/// What a thread made of a page.
enum Made {
    /// Its file could not be read (changed or gone since it was indexed).
    Unreadable(String),
    /// Its copies, written to the blob store: `(kind, width, height,
    /// length)` each, or why it has none.
    Done(Result<Vec<(Kind, u32, u32, u64)>, Error>),
    /// A copy could not be written.
    Failed(ScanError),
}

/// Reads one page, makes its copies and writes their blobs: everything but
/// the catalogue, so that it can run on any thread. A panic in a decoder or
/// an encoder is the page's error, not the worker's end.
fn make_page(library: &Path, blobs: &BlobStore, limits: &Limits, task: &CopyTask) -> Made {
    if task.video {
        return make_video(library, blobs, limits, task);
    }
    // A page known to need none (no bigger than a thumbnail, shown by
    // browsers) is not read at all.
    if let Some((w, h)) = task.size
        && wanted(w, h, &task.place.format, task.screen, task.cover).is_empty()
    {
        return Made::Done(Ok(Vec::new()));
    }
    let bytes = match variants::read_page(library, blobs, &task.hash, &task.place) {
        Ok(b) => b,
        Err(e) => return Made::Unreadable(e.to_string()),
    };
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        make(&bytes, &task.place.format, limits, task.screen, task.cover)
    }))
    .unwrap_or_else(|_| Err(Error::Encode("the encoder failed".into())));
    drop(bytes);
    match made {
        Ok(copies) => write_copies(blobs, &task.hash, &copies),
        Err(e) => Made::Done(Err(e)),
    }
}

/// A video's thumbnail ([`wanted_video`]), from its first key frame
/// ([`crate::video::key_frame`]): only the container's header and that
/// frame are read, never the whole video, and the frame is decoded in the
/// sandbox ([`crate::video_frame::in_sandbox`]). A video whose frame cannot
/// be found or whose codec is not decoded keeps its placeholder
/// ([`Error::Unsupported`]).
///
/// Unlike a page, the bytes read are not checked against the video's hash
/// (that would read it all): a video in the blob store never changes, and
/// one still in a photo folder is indexed again when its file does.
fn make_video(library: &Path, blobs: &BlobStore, limits: &Limits, task: &CopyTask) -> Made {
    let place = &task.place;
    let (path, base) = match (place.offset, &place.original) {
        (Some(offset), Some((book, ext))) => (blobs.path(book, ext), offset),
        (Some(offset), None) => {
            let rel = Path::new(&place.book_path);
            if !rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Made::Unreadable("unsafe path in catalogue".into());
            }
            (library.join(rel), offset)
        }
        (None, _) => (blobs.path(&task.hash, &place.format), 0),
    };
    let file = match fs::File::open(&path) {
        Ok(f) => f,
        Err(e) => return Made::Unreadable(e.to_string()),
    };
    // Found here (safe Rust, bounded): a codec not decoded starts no child.
    let Some(frame) = crate::video::key_frame(&file, base, place.length) else {
        return Made::Done(Err(Error::Unsupported("this kind of video")));
    };
    drop(file);
    if let Err(e) = crate::video_frame::decodes(&frame.codec) {
        return Made::Done(Err(e));
    }
    let made = crate::video_frame::in_sandbox(&path, base, place.length, limits).and_then(|p| {
        let wanted = wanted_video(p.width, p.height);
        from_pixels(p, &wanted, usize::MAX)
    });
    match made {
        Ok(copies) => write_copies(blobs, &task.hash, &copies),
        Err(e) => Made::Done(Err(e)),
    }
}

/// Writes the blobs of `copies` of `hash`: what to record of them.
fn write_copies(blobs: &BlobStore, hash: &blake3::Hash, copies: &[Copy]) -> Made {
    let mut rows = Vec::with_capacity(copies.len());
    for c in copies {
        for (format, bytes) in c.files() {
            if let Err(e) = write_blob(blobs, hash, c, format, bytes) {
                let path = blobs.copy_path(hash, c.kind, c.width, format);
                return Made::Failed(ScanError::Io(path, e));
            }
        }
        rows.push((c.kind, c.width, c.height, c.length()));
    }
    Made::Done(Ok(rows))
}

fn write_blob(
    blobs: &BlobStore,
    hash: &blake3::Hash,
    c: &Copy,
    format: &str,
    bytes: &[u8],
) -> io::Result<()> {
    let (temp, mut file) = blobs.temp()?;
    file.write_all(bytes)?;
    file.sync_data()?;
    drop(file);
    blobs
        .commit(
            &temp,
            hash,
            &crate::blobs::copy_suffix(c.kind, c.width, VERSION, format),
        )
        .map(drop)
}

/// Removes the files of a page's copies that its new ones, `keep`, do not
/// replace: a screen copy of another size, one no longer wanted, or any
/// made with another [`VERSION`] (named for it). Before the new ones are
/// recorded, so that nothing served is lost: a file is gone only once its
/// row is about to be.
fn remove_replaced(
    blobs: &BlobStore,
    catalog: &Catalog,
    hash: &blake3::Hash,
    keep: &[(Kind, u32, u32, u64)],
) -> Result<(), ScanError> {
    let version = catalog.copies_version(hash)?.unwrap_or(VERSION);
    for (kind, width, _) in catalog.copies_of(hash)? {
        if version == VERSION && keep.iter().any(|k| (k.0, k.1) == (kind, width)) {
            continue;
        }
        for format in formats(kind, version) {
            let path = blobs.copy_path_of(hash, kind, width, version, format);
            match crate::system::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(ScanError::Io(path, e)),
            }
        }
    }
    Ok(())
}

/// Whether a page made for `made` needs nothing new for `task`: only its
/// library's screen setting changed, and, at its size, its screen copy
/// would be the same (or none either way).
fn only_screen_changed(task: &CopyTask) -> bool {
    let (Some((made_screen, made_cover)), Some((w, h))) = (task.made, task.size) else {
        return false;
    };
    if task.cover && !made_cover {
        return false;
    }
    let screen = |s| {
        wanted(w, h, &task.place.format, s, false)
            .into_iter()
            .find(|c| c.kind == Kind::Screen)
    };
    screen(made_screen) == screen(task.screen)
}

/// Makes the copies of every page of the book at `rel` that needs them
/// ([`CopyTask`]). Pages are made [`variants::workers`] at a time, as long
/// as their decoded sizes fit [`variants::memory_budget`]; each page is
/// still made on one thread, so its copies are the same bytes however many
/// run. The catalogue is written here alone: each page's copies are
/// recorded as soon as it is done, so a worker killed mid-book redoes only
/// the pages it was on. `one_at_a_time` makes them in order, one by one: a
/// job the worker died on is run that way, so that the page that kills it
/// is the first one left (see [`give_up_page`]). A stop is honoured between
/// pages: those started are finished first.
///
/// Once the book's last pages are started, the threads left idle take the
/// next books' pages ([`Catalog::claim_next_copies_job`]): a book's slowest
/// page (its cover, made in AVIF on one thread) no longer holds up the
/// rest. Those jobs are finished here as their last page is stored, and
/// put back in the queue if the run stops or fails first. Returns the
/// job's end and how many pages were done, those books' included.
pub fn run_job(
    library: &Path,
    blobs: &BlobStore,
    catalog: &mut Catalog,
    rel: &str,
    should_stop: &dyn Fn() -> bool,
    one_at_a_time: bool,
) -> Result<(JobEnd, usize), ScanError> {
    let limits = Limits::default();
    // The books worked on: this job's (no id: the caller finishes it), then
    // those taken on, with how many of their pages are not stored yet.
    let mut books: Vec<(Option<i64>, String, usize)> = Vec::new();
    let mut pages = std::collections::VecDeque::new();
    // Every page content taken, so that one in two books is made once.
    let mut taken = std::collections::HashSet::new();
    let mut done = take_book(catalog, None, rel, &mut books, &mut pages, &mut taken)?;
    let threads = if one_at_a_time {
        1
    } else {
        variants::workers().max(1)
    };
    let budget = variants::memory_budget();
    let (task_tx, task_rx) = mpsc::channel::<Started>();
    let task_rx = Mutex::new(task_rx);
    let (made_tx, made_rx) = mpsc::channel::<(Started, Made)>();
    let ran = std::thread::scope(|scope| -> Result<(usize, bool), ScanError> {
        for _ in 0..threads {
            let (task_rx, made_tx, limits) = (&task_rx, made_tx.clone(), &limits);
            scope.spawn(move || {
                loop {
                    let next = task_rx.lock().map(|rx| rx.recv());
                    let Ok(Ok(task)) = next else { return };
                    let made = make_page(library, blobs, limits, &task.task);
                    if made_tx.send((task, made)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(made_tx);
        let (mut in_flight, mut in_flight_cost) = (0usize, 0u64);
        let mut stopped = false;
        let mut failed: Option<ScanError> = None;
        loop {
            // Start pages while there is a thread and memory for them; the
            // next book's once this one's are all started.
            while failed.is_none() && !stopped && in_flight < threads {
                if pages.is_empty() && !one_at_a_time {
                    match catalog.claim_next_copies_job() {
                        Ok(Some((id, next))) => {
                            match take_book(
                                catalog,
                                Some(id),
                                &next,
                                &mut books,
                                &mut pages,
                                &mut taken,
                            ) {
                                Ok(n) => done += n,
                                Err(e) => failed = Some(e),
                            }
                            continue;
                        }
                        Ok(None) => {}
                        Err(e) => failed = Some(e.into()),
                    }
                }
                let Some((_, task)) = pages.front() else {
                    break;
                };
                let cost = match catalog.page_pixels(&task.hash) {
                    Ok(p) => variants::page_cost(p, &task.place.format, &limits),
                    Err(e) => {
                        failed = Some(e.into());
                        break;
                    }
                };
                if in_flight > 0 && in_flight_cost + cost > budget {
                    break;
                }
                if should_stop() {
                    stopped = true;
                    break;
                }
                let Some((book, task)) = pages.pop_front() else {
                    break;
                };
                if task_tx.send(Started { task, cost, book }).is_err() {
                    break;
                }
                in_flight += 1;
                in_flight_cost += cost;
            }
            if in_flight == 0 {
                break;
            }
            let Ok((started, made)) = made_rx.recv() else {
                break;
            };
            in_flight -= 1;
            in_flight_cost -= started.cost;
            if failed.is_some() {
                continue;
            }
            let (book, task) = (started.book, started.task);
            match store_page(blobs, catalog, &task, made) {
                Ok(stored) => {
                    done += usize::from(stored);
                    // The worker got past it: earlier deaths were not this
                    // book's last page's doing.
                    let (id, path, left) = &mut books[book];
                    if stored
                        && let Err(e) = catalog.job_progressed(catalog::JobKind::Variants, path)
                    {
                        failed = Some(e.into());
                        continue;
                    }
                    *left -= 1;
                    if *left == 0
                        && let Some(id) = id.take()
                        && let Err(e) = catalog.finish_job(id)
                    {
                        failed = Some(e.into());
                    }
                }
                Err(e) => failed = Some(e),
            }
        }
        drop(task_tx);
        match failed {
            Some(e) => Err(e),
            None => Ok((done, stopped)),
        }
    });
    // Books taken on and not done go back in the queue, as they were.
    for (id, _, _) in &books {
        if let Some(id) = id {
            catalog.release_job(*id)?;
        }
    }
    let (done, stopped) = ran?;
    Ok((
        if stopped {
            JobEnd::Stopped
        } else {
            JobEnd::Done
        },
        done,
    ))
}

/// A page sent to a thread: which of [`run_job`]'s books it is of, and
/// what it was counted to cost in memory.
struct Started {
    task: CopyTask,
    cost: u64,
    book: usize,
}

/// Adds the book at `rel` to [`run_job`]'s: its pages needing copies go
/// in `pages`, those with only a screen setting changed are recorded at
/// once; a page content already in `taken` (in an earlier book of the
/// run) is left to that book. A job taken on (`id`) with nothing left to
/// make is finished. Returns how many pages were recorded.
fn take_book(
    catalog: &mut Catalog,
    id: Option<i64>,
    rel: &str,
    books: &mut Vec<(Option<i64>, String, usize)>,
    pages: &mut std::collections::VecDeque<(usize, CopyTask)>,
    taken: &mut std::collections::HashSet<blake3::Hash>,
) -> Result<usize, ScanError> {
    let book = books.len();
    let (mut done, mut left) = (0, 0);
    for task in catalog.pages_needing_copies(rel, VERSION)? {
        if !taken.insert(task.hash) {
            continue;
        }
        if only_screen_changed(&task) {
            catalog.set_copies_screen(&task.hash, task.screen)?;
            done += 1;
        } else {
            pages.push_back((book, task));
            left += 1;
        }
    }
    match id {
        Some(id) if left == 0 => catalog.finish_job(id)?,
        _ => books.push((id, rel.to_owned(), left)),
    }
    Ok(done)
}

/// Records a page's copies (or why it has none) once made. Returns whether
/// it was recorded; a page that could not be read (its book changed or
/// vanished since it was indexed) is not, and is read again at the next
/// scan.
fn store_page(
    blobs: &BlobStore,
    catalog: &mut Catalog,
    task: &CopyTask,
    made: Made,
) -> Result<bool, ScanError> {
    let wanted = (task.screen, task.cover);
    match made {
        Made::Unreadable(e) => {
            log::info(
                "copies: cannot read a page",
                &[("path", &task.place.book_path), ("error", &e)],
            );
            Ok(false)
        }
        Made::Failed(e) => Err(e),
        Made::Done(Ok(rows)) => {
            remove_replaced(blobs, catalog, &task.hash, &rows)?;
            catalog.store_copies(&task.hash, VERSION, wanted, &rows, None)?;
            Ok(true)
        }
        Made::Done(Err(e)) => {
            if matches!(e, Error::Unsupported(_)) {
                // Not a failure, but said once: the page is served as it is.
                log::info(
                    "copies: page served as it is",
                    &[("path", &task.place.book_path), ("why", &e.to_string())],
                );
            } else {
                log::error(
                    "copies: page left as it is",
                    &[("path", &task.place.book_path), ("error", &e.to_string())],
                );
            }
            catalog.store_copies(&task.hash, VERSION, wanted, &[], Some(&e.to_string()))?;
            Ok(true)
        }
    }
}

/// Old copies removed at a time ([`remove_old`]): one transaction and a
/// few thousand file removals, so a stop is never long in coming.
pub const OLD_BATCH: usize = 2000;

/// Removes the copies of the chain before schema 27 whose page has its new
/// ones ([`Catalog::old_copies_done`]), [`OLD_BATCH`] at a time until none
/// is left or `should_stop` says so (checked between batches). Each batch
/// is forgotten first, so that it is no longer served, then its files are
/// removed; a file left by a kill in between goes with the next sweep
/// ([`crate::blobs::free_unused`]). Returns the files removed and their
/// bytes.
pub fn remove_old(
    blobs: &BlobStore,
    catalog: &mut Catalog,
    should_stop: &dyn Fn() -> bool,
) -> Result<(usize, u64), catalog::Error> {
    let (mut files, mut bytes) = (0, 0);
    while !should_stop() {
        let batch = catalog.old_copies_done(VERSION, OLD_BATCH)?;
        if batch.is_empty() {
            break;
        }
        catalog.forget_old_copies(&batch)?;
        for c in &batch {
            let path = blobs.variant_path(&c.hash, c.width, c.version, &c.format);
            let len = fs::metadata(&path).map_or(0, |m| m.len());
            match crate::system::remove_file(&path) {
                Ok(()) => {
                    files += 1;
                    bytes += len;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => log::error(
                    "copies: could not remove an old copy",
                    &[
                        ("path", &path.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                ),
            }
        }
    }
    if files > 0 {
        log::info(
            "copies: old copies removed",
            &[("files", &files.to_string()), ("bytes", &bytes.to_string())],
        );
    }
    Ok((files, bytes))
}

/// Makes pages whose copies failed wanted again: on a schedule (after 1,
/// 2, 4 and 8 days), and every one when the admin asked (Jobs, “Try failed
/// pages again”, since the worker last looked). Returns how many.
pub fn retry_failed(data: &Path, catalog: &Catalog) -> Result<usize, catalog::Error> {
    const DONE: &str = "variants-retried";
    let asked: Option<i64> = crate::accounts::Accounts::open_read_only(&data.join("accounts.db"))
        .ok()
        .flatten()
        .and_then(|a| {
            a.setting(crate::convert::settings::RETRY_COPIES)
                .ok()
                .flatten()
        })
        .and_then(|v| v.parse().ok());
    let seen: Option<i64> = catalog.meta_value(DONE)?.and_then(|v| v.parse().ok());
    let all = asked.is_some_and(|a| seen.is_none_or(|s| a > s));
    let n = catalog.retry_failed_pages(crate::accounts::now(), all)?;
    if let (true, Some(a)) = (all, asked) {
        catalog.set_meta_value(DONE, &a.to_string())?;
    }
    if n > 0 {
        log::info(
            "copies: trying failed pages again",
            &[("pages", &n.to_string())],
        );
    }
    Ok(n)
}

/// After the worker died on a book's copies job each time: the page it was
/// on (the first one still needing copies) is given up, so the rest of the
/// book can go on.
pub fn give_up_page(catalog: &mut Catalog, rel: &str) -> Result<(), catalog::Error> {
    let e = "gave up: the worker stopped while making its copies each time";
    if let Some(path) = catalog.give_up_copies(rel, VERSION, e)? {
        log::error(
            "copies: page left as it is",
            &[("path", &path), ("error", e)],
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(w: &[Wanted]) -> Vec<(Kind, u32, u32)> {
        w.iter().map(|w| (w.kind, w.width, w.height)).collect()
    }

    #[test]
    fn a_scan_page_gets_a_cover_and_a_thumbnail_only() {
        assert_eq!(
            kinds(&wanted(1600, 2400, "jpg", Screen::Edge2560, true)),
            [(Kind::Cover, 600, 900), (Kind::Thumb, 240, 360)]
        );
        assert_eq!(
            kinds(&wanted(1600, 2400, "jpg", Screen::Edge2560, false)),
            [(Kind::Thumb, 240, 360)]
        );
    }

    #[test]
    fn covers_fill_their_box_whatever_the_shape() {
        // A landscape photo: its height fills the card's.
        assert_eq!(
            kinds(&wanted(8688, 5792, "jpg", Screen::Edge2560, true))[0],
            (Kind::Cover, 1350, 900)
        );
        // Small enough already: the original serves as its cover.
        assert_eq!(
            kinds(&wanted(500, 700, "png", Screen::Edge2560, true)),
            [(Kind::Thumb, 257, 360)]
        );
    }

    #[test]
    fn a_big_photo_gets_a_screen_copy_at_the_libraries_edge() {
        let w = wanted(8688, 5792, "avif", Screen::Edge2560, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 2560, 1707));
        let w = wanted(5792, 8688, "jpg", Screen::Edge3200, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 2133, 3200));
    }

    #[test]
    fn the_threshold_is_the_settings() {
        let screen = |w, h, s| {
            wanted(w, h, "jpg", s, false)
                .iter()
                .any(|w| w.kind == Kind::Screen)
        };
        assert!(!screen(2000, 3000, Screen::Edge2560));
        assert!(screen(2000, 3001, Screen::Edge2560));
        assert!(!screen(2400, 3600, Screen::Edge3200));
        assert!(screen(2600, 3900, Screen::Edge3200));
    }

    #[test]
    fn a_strip_is_measured_by_its_width() {
        // A webtoon strip: no screen copy, however long.
        assert!(
            !wanted(800, 60_000, "jpg", Screen::Edge2560, false)
                .iter()
                .any(|w| w.kind == Kind::Screen)
        );
        // A very wide one: brought to 2560 wide.
        let w = wanted(4000, 40_000, "jpg", Screen::Edge2560, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 2560, 25_600));
    }

    #[test]
    fn what_browsers_cannot_show_gets_copies_at_any_size() {
        assert_eq!(
            kinds(&wanted(200, 300, "jxl", Screen::Edge2560, true)),
            [
                (Kind::Cover, 200, 300),
                (Kind::Thumb, 200, 300),
                (Kind::Screen, 200, 300)
            ]
        );
        // Between the edge and the threshold: brought to the edge.
        let w = wanted(1900, 2850, "bmp", Screen::Edge2560, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 1707, 2560));
    }

    #[test]
    fn nothing_jpeg_cannot_hold() {
        let w = wanted(20_000, 70_000, "jpg", Screen::Edge2560, false);
        assert!(w.iter().all(|w| w.height <= koma_jpegli::MAX_DIMENSION));
    }

    #[test]
    fn screen_settings_round_trip() {
        for s in Screen::ALL {
            assert_eq!(Screen::from_edge(s.edge()), Some(s));
            assert!(s.threshold() > s.edge());
        }
        assert_eq!(Screen::from_edge(1440), None);
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.name()), Some(k));
        }
    }

    fn photo(w: u32, h: u32) -> Vec<u8> {
        koma_fixtures::png::rgb(w, h, |x, y| {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 27;
            [(x * 255 / w) as u8, (y * 255 / h) as u8, (n * 8) as u8]
        })
    }

    #[test]
    fn makes_full_colour_jpegs_of_the_wanted_sizes() {
        let png = photo(1300, 3200);
        let copies = make(&png, "png", &Limits::default(), Screen::Edge2560, true).unwrap();
        let got: Vec<_> = copies.iter().map(|c| (c.kind, c.width, c.height)).collect();
        assert_eq!(
            got,
            [
                (Kind::Cover, 600, 1477),
                (Kind::Thumb, 240, 591),
                (Kind::Screen, 1040, 2560)
            ]
        );
        for c in &copies {
            let j = &c.bytes;
            assert!(j.starts_with(&[0xff, 0xd8]));
            // SOF2, 3 components, each sampled 1x1: 4:4:4.
            let sof = j.windows(2).position(|w| w == [0xff, 0xc2]).unwrap();
            assert_eq!(j[sof + 9], 3);
            for c in 0..3 {
                assert_eq!(j[sof + 11 + c * 3], 0x11, "component {c} sampling");
            }
        }
    }

    #[test]
    fn gray_pages_stay_gray() {
        let png = koma_fixtures::png::page(1600, 2400, 3);
        let copies = make(&png, "png", &Limits::default(), Screen::Edge2560, true).unwrap();
        assert!(!copies.is_empty());
        for c in &copies {
            let sof = c.bytes.windows(2).position(|w| w == [0xff, 0xc2]).unwrap();
            assert_eq!(c.bytes[sof + 9], 1, "{c:?}");
        }
    }

    #[test]
    fn a_screen_copy_no_smaller_than_the_page_is_dropped_not_the_others() {
        // A flat page: its PNG is tiny, every copy of it bigger. Its cover
        // and thumbnail stay; its screen copy goes.
        let png = koma_fixtures::png::gray(3200, 4800, |_, _| 255);
        let tiny = crate::variants::decode(&png, &Limits::default()).unwrap();
        let w = wanted(tiny.width, tiny.height, "png", Screen::Edge2560, true);
        assert_eq!(w.len(), 3);
        let copies = from_pixels(tiny, &w, 100).unwrap();
        let kinds: Vec<Kind> = copies.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [Kind::Cover, Kind::Thumb]);
    }

    /// Sizes and times of each copy of made-up pages, for the plan's
    /// table: `cargo test --release -p koma copies::tests::measure --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure() {
        use std::time::Instant;
        let grain = |x: u32, y: u32| {
            let n = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(2_246_822_519);
            (n >> 26) as i32 - 32
        };
        let clamp = |v: i32| v.clamp(0, 255) as u8;
        let photo = |w: u32, h: u32| {
            let px: Vec<u8> = (0..h)
                .flat_map(|y| {
                    (0..w).flat_map(move |x| {
                        let g = grain(x, y) / 2;
                        let cx = (x as i32 - w as i32 / 2) as f32 / w as f32;
                        let cy = (y as i32 - h as i32 / 2) as f32 / h as f32;
                        let skin = ((cx * cx + cy * cy).sqrt() < 0.25) as i32;
                        [
                            clamp(90 + (x * 120 / w) as i32 + skin * 80 + g),
                            clamp(70 + (y * 100 / h) as i32 + skin * 60 + g),
                            clamp(110 - skin * 40 + (((x / 7 + y / 5) % 40) as i32) + g),
                        ]
                    })
                })
                .collect();
            let mut out = Vec::new();
            jpeg_encoder::Encoder::new(&mut out, 92)
                .encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)
                .unwrap();
            out
        };
        let pages: [(&str, &str, Vec<u8>); 3] = [
            ("50 MP photo (JPEG q92)", "jpg", photo(8688, 5792)),
            ("scan page 1600x2400 (JPEG q92)", "jpg", photo(1600, 2400)),
            (
                "line art 1600x2400 (PNG)",
                "png",
                koma_fixtures::png::gray(1600, 2400, |x, y| {
                    if (x % 97 < 3) || (y % 131 < 2) || (x + y) % 211 < 2 {
                        20
                    } else {
                        clamp(250 + grain(x, y) / 16)
                    }
                }),
            ),
        ];
        for (name, format, bytes) in &pages {
            for screen in Screen::ALL {
                let t = Instant::now();
                let copies = make(bytes, format, &Limits::default(), screen, true).unwrap();
                let ms = t.elapsed().as_millis();
                let list: Vec<String> = copies
                    .iter()
                    .map(|c| {
                        format!(
                            "{} {}x{} {} KB",
                            c.kind.name(),
                            c.width,
                            c.height,
                            c.bytes.len() / 1024
                        )
                    })
                    .collect();
                println!(
                    "{name}, {} KB, screen {}: {} ms: {}",
                    bytes.len() / 1024,
                    screen.edge(),
                    ms,
                    list.join(", ")
                );
            }
        }
    }
}
