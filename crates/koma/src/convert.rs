//! The book converter (M9, wave 3): a book's pages encoded again with a
//! preset, to take less disk, and the book pointed at the new file, its id,
//! place and reading progress kept.
//!
//! - **Presets** ([`Preset`]): Default, AVIF at quality 70, speed 6, a
//!   black-and-white page in grayscale; Lossless, lossless WebP for PNG and
//!   BMP pages, the same pixels.
//! - **Safe.** Each page is encoded and decoded back before it counts: the
//!   same size, and (AVIF) close to what it was, or (lossless) exactly the
//!   same pixels. Pages are kept as blobs as they are done
//!   (`convert_pages`), so a stop or a kill redoes none. The book's new
//!   file is written to a temporary file in the blob store, every member
//!   read back and checked, then stored under its hash and swapped in by
//!   one catalogue transaction.
//! - **Only what gets smaller.** A page whose new bytes are not smaller,
//!   one already AVIF, or one that cannot be decoded, stays as it was; a
//!   book none of whose pages would get smaller is left as it is.
//! - **The original is kept** (`kept_originals`, `kept_pages`): its blob
//!   and its pages' rows, for the keep time the admin picks (7, 14, 30 or
//!   90 days, or until removed; 30 by default). Undo, from Jobs, points the
//!   book back at it, bit for bit, while it is kept and the book still has
//!   the converted file.
//! - **When.** A conversion is a change queued in accounts.db (`convert`):
//!   the books of a series or a selection, or (3b) the books an upload
//!   added to a library set to convert new uploads. The worker takes them
//!   up one book at a time once its job queue is empty, inside the night
//!   window if one is set, unless Run now was pressed.
//!
//! CBZ and ZIP books are converted; EPUBs (their pictures are a book's
//! text), 7z books and books not yet stored as one file are left as they
//! are.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufWriter, Cursor, Write};
use std::path::Path;
use std::sync::{Mutex, mpsc};

use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use webp_tracer::{ColorType, Effort, EncodeError};

use crate::accounts::{Accounts, Op};
use crate::archive::page::{PageLimits, copy_page};
use crate::archive::zip::{self, Limits as ZipLimits, Method};
use crate::archive::zipout::{self, Member};
use crate::archive::{self};
use crate::blobs::BlobStore;
use crate::catalog::{Catalog, Error, JobKind, Page, PageLocation, hash_from_row};
use crate::log;
use crate::scan::ScanError;
use crate::variants::{self, Limits};

/// AVIF quality of the Default preset (libavif's, as `avifenc -q`).
pub const AVIF_QUALITY: u8 = 70;
/// libaom's speed for the Default preset (as `avifenc -s`): the preset was
/// chosen on libaom at these two values. A book is converted once.
pub const AVIF_SPEED: u8 = 6;

/// The Default preset's encode: [`AVIF_QUALITY`] at [`AVIF_SPEED`], 10-bit,
/// tuned for image quality (`tune=iq`), as the owner asked for it and for
/// covers and thumbnails (`crate::copies::COVER_AVIF`).
pub const AVIF_OPTIONS: koma_avif::Options = koma_avif::Options {
    quality: AVIF_QUALITY,
    speed: AVIF_SPEED,
    depth: 10,
    tune_iq: true,
};

/// What libaom and libavif take to encode a colour page, per pixel, at the
/// Default preset (4:4:4, 10-bit, one tile): measured about 38 on a 50 MP
/// photo (1.9 GB at its peak, the page's pixels included), with some room.
/// Gray pages take less; they are counted the same.
const AVIF_BYTES_PER_PIXEL: u64 = 40;

/// What webp-tracer takes to encode a page without loss, per pixel, at its
/// default effort: measured 13 to 17 from 1 MP up. Smaller pages can take
/// more a pixel, but at most about 3 MB over this count, which the half of
/// the memory left out of [`variants::memory_budget`] covers.
const WEBP_BYTES_PER_PIXEL: u64 = 20;

/// A converted page may differ from the original by this much on average
/// (per channel, 0 to 255) before it is taken as broken: AVIF at quality 70
/// stays far below it on scans.
const MAX_MEAN_DIFF: u64 = 12;

/// Largest member of a book's file, other than a page, copied into the
/// converted one (`ComicInfo.xml`, a text file); a bigger one leaves the
/// book as it is.
const MAX_OTHER_BYTES: u64 = 64 * 1024 * 1024;

/// How pages are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// AVIF, quality 70, speed 6; black-and-white pages in grayscale.
    Default,
    /// Lossless WebP, for PNG and BMP pages: the same pixels.
    Lossless,
}

impl Preset {
    pub const ALL: [Preset; 2] = [Preset::Default, Preset::Lossless];

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "default" => Some(Preset::Default),
            "lossless" => Some(Preset::Lossless),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Preset::Default => "default",
            Preset::Lossless => "lossless",
        }
    }

    /// Its name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Preset::Default => "Default",
            Preset::Lossless => "Lossless",
        }
    }

    /// What it does, in a line.
    pub fn about(self) -> &'static str {
        match self {
            Preset::Default => {
                "AVIF at quality 70. Black-and-white pages in grayscale. Usually a half to a third of the size, and looks the same when reading."
            }
            Preset::Lossless => {
                "Lossless WebP for PNG and BMP pages: exactly the same pixels, usually a quarter smaller. Other pages are left as they are."
            }
        }
    }

    /// What the pages become, for a change's title: `AVIF pages`.
    pub fn pages(self) -> &'static str {
        match self {
            Preset::Default => "AVIF pages",
            Preset::Lossless => "lossless WebP pages",
        }
    }
}

// Pages.

/// A page encoded with `preset`, checked: its new bytes and their
/// extension, or `None` when it stays as it is (already AVIF, a format the
/// preset leaves alone, or not smaller).
pub fn convert_page(
    bytes: &[u8],
    format: &str,
    preset: Preset,
    limits: &Limits,
) -> Result<Option<(Vec<u8>, &'static str)>, variants::Error> {
    let out = match preset {
        Preset::Default => default_page(bytes, format, limits)?,
        Preset::Lossless => lossless_page(bytes, format, limits)?,
    };
    Ok(out.filter(|(b, _)| b.len() < bytes.len()))
}

fn default_page(
    bytes: &[u8],
    format: &str,
    limits: &Limits,
) -> Result<Option<(Vec<u8>, &'static str)>, variants::Error> {
    // AVIF already: encoding it again only loses. Animated: a still AVIF
    // would keep only its first frame.
    if format == "avif" || crate::motion::moves(bytes, format) {
        return Ok(None);
    }
    let pixels = match variants::decode(bytes, limits) {
        Ok(p) => p,
        Err(variants::Error::Unsupported(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let out = encode_avif(&pixels)?;
    // Read back: the same size and close to the page.
    let back = variants::decode(&out, limits)?;
    if (back.width, back.height) != (pixels.width, pixels.height) {
        return Err(variants::Error::Encode(
            "the new page reads back at another size".into(),
        ));
    }
    if pixels.gray && !back.gray {
        return Err(variants::Error::Encode(
            "the gray page reads back in colour".into(),
        ));
    }
    let diff = mean_diff(&pixels, &back);
    if diff > MAX_MEAN_DIFF {
        return Err(variants::Error::Encode(format!(
            "the new page reads back too far from the page ({diff})"
        )));
    }
    Ok(Some((out, "avif")))
}

/// A part of a page, `w` by `h` from `x`, `y` (as shown, its turn
/// applied), encoded as `preset` encodes pages: what Convert pages'
/// preview shows at 1:1. `None` when the preset leaves the page as it is.
/// The part is cut to the page.
pub fn preview_part(
    bytes: &[u8],
    format: &str,
    preset: Preset,
    limits: &Limits,
    (x, y, w, h): (u32, u32, u32, u32),
) -> Result<Option<(Vec<u8>, &'static str)>, variants::Error> {
    let leaves = match preset {
        Preset::Default => format == "avif",
        Preset::Lossless => !matches!(format, "png" | "bmp"),
    };
    if leaves || crate::motion::moves(bytes, format) {
        return Ok(None);
    }
    let pixels = match variants::decode(bytes, limits) {
        Ok(p) => p,
        Err(variants::Error::Unsupported(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let x = x.min(pixels.width.saturating_sub(1));
    let y = y.min(pixels.height.saturating_sub(1));
    let w = w.min(pixels.width - x).max(1);
    let h = h.min(pixels.height - y).max(1);
    let size = if pixels.gray { 1 } else { 3 };
    let mut data = Vec::with_capacity((w * h) as usize * size);
    for row in y..y + h {
        let at = (row as usize * pixels.width as usize + x as usize) * size;
        data.extend_from_slice(&pixels.data[at..at + w as usize * size]);
    }
    let part = variants::Pixels {
        width: w,
        height: h,
        gray: pixels.gray,
        data,
    };
    Ok(Some(match preset {
        Preset::Default => (encode_avif(&part)?, "avif"),
        Preset::Lossless => {
            let rgb: Vec<u8> = if part.gray {
                part.data.iter().flat_map(|&v| [v, v, v]).collect()
            } else {
                part.data
            };
            let out = webp_tracer::encode(&rgb, w, h, ColorType::Rgb8, Effort::Default)
                .map_err(|e| variants::Error::Encode(e.to_string()))?;
            (out, "webp")
        }
    }))
}

/// What converting a page of `pixels` with `preset` may cost in memory:
/// decoding and checking it, as page copies count it, and the encoder
/// ([`AVIF_BYTES_PER_PIXEL`], [`WEBP_BYTES_PER_PIXEL`]).
fn page_cost(preset: Preset, pixels: Option<u64>, limits: &Limits) -> u64 {
    let encoder = match preset {
        Preset::Default => AVIF_BYTES_PER_PIXEL,
        Preset::Lossless => WEBP_BYTES_PER_PIXEL,
    };
    // Whatever its format: what the encoder is given leaves room.
    variants::page_cost(pixels, "", limits)
        .saturating_add(pixels.unwrap_or(limits.max_pixels).saturating_mul(encoder))
}

/// The memory optimizing a page of `pixels` with the Default preset may
/// take, decoding included.
pub fn memory_for(pixels: u64) -> u64 {
    page_cost(Preset::Default, Some(pixels), &Limits::default())
}

/// All the memory the process may use (its cgroup's limit, else the
/// machine's). A page that needs more is still optimized, alone: Optimize
/// Pages warns of it first and asks the owner to accept it
/// ([`crate::optimise::Heavy`]).
pub fn memory() -> u64 {
    variants::memory_budget().saturating_mul(2)
}

/// The mean difference per channel of two pictures of one size.
fn mean_diff(a: &variants::Pixels, b: &variants::Pixels) -> u64 {
    let channels = |p: &variants::Pixels, i: usize| -> [u8; 3] {
        if p.gray {
            [p.data[i]; 3]
        } else {
            [p.data[i * 3], p.data[i * 3 + 1], p.data[i * 3 + 2]]
        }
    };
    let n = a.width as usize * a.height as usize;
    if n == 0 {
        return 0;
    }
    let mut sum = 0u64;
    for i in 0..n {
        let (x, y) = (channels(a, i), channels(b, i));
        for c in 0..3 {
            sum += u64::from(x[c].abs_diff(y[c]));
        }
    }
    sum / (n as u64 * 3)
}

/// A page in AVIF through libaom (`koma-avif`). Gray: luma alone (YUV
/// 4:0:0), so the page stays exactly gray; colour: YUV 4:4:4. One thread
/// (one tile), so the bytes do not depend on the machine.
fn encode_avif(p: &variants::Pixels) -> Result<Vec<u8>, variants::Error> {
    koma_avif::encode_with(&p.data, p.width, p.height, p.gray, &AVIF_OPTIONS).map_err(|e| match e {
        koma_avif::Error::Dimensions => variants::Error::Limit("too large for AVIF"),
        e => variants::Error::Encode(e.to_string()),
    })
}

fn lossless_page(
    bytes: &[u8],
    format: &str,
    limits: &Limits,
) -> Result<Option<(Vec<u8>, &'static str)>, variants::Error> {
    use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
    let fmt = match format {
        "png" => ImageFormat::Png,
        "bmp" => ImageFormat::Bmp,
        // Lossy already, or animated (GIF): left as they are.
        _ => return Ok(None),
    };
    // An APNG: a still WebP would keep only its first frame.
    if crate::motion::moves(bytes, format) {
        return Ok(None);
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut image_limits = image::Limits::default();
    image_limits.max_alloc = Some(limits.max_alloc);
    reader.limits(image_limits);
    let err = |e: image::ImageError| variants::Error::Decode(e.to_string());
    let mut decoder = reader.into_decoder().map_err(err)?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > limits.max_pixels {
        return Err(variants::Error::Limit("too many pixels"));
    }
    // A turned page would lose its turn: WebP has no orientation here.
    if !matches!(
        decoder.orientation().map_err(err)?,
        image::metadata::Orientation::NoTransforms
    ) {
        return Ok(None);
    }
    let image = DynamicImage::from_decoder(decoder).map_err(err)?;
    let colour = image.color();
    // 16 bits a channel would come out as 8: not the same pixels.
    if colour.bits_per_pixel() > 8 * u16::from(colour.channel_count()) {
        return Ok(None);
    }
    let alpha = colour.has_alpha();
    let pixels = if alpha {
        image.to_rgba8().into_raw()
    } else {
        image.to_rgb8().into_raw()
    };
    let kind = if alpha {
        ColorType::Rgba8
    } else {
        ColorType::Rgb8
    };
    let out = match webp_tracer::encode(&pixels, w, h, kind, Effort::Default) {
        Ok(o) => o,
        Err(EncodeError::InvalidDimensions { .. }) => return Ok(None),
        Err(e) => return Err(variants::Error::Encode(e.to_string())),
    };
    // Read back: exactly the same pixels.
    let back = variants::decode_webp(&out, limits)?;
    let same = if alpha {
        back.to_rgba8().into_raw() == pixels
    } else {
        back.to_rgb8().into_raw() == pixels
    };
    if !same || (back.width(), back.height()) != (w, h) {
        return Err(variants::Error::Encode(
            "the lossless page reads back with other pixels".into(),
        ));
    }
    Ok(Some((out, "webp")))
}

// Settings, kept in accounts.db (`meta`), set in the UI.

/// accounts.db keys of the converter's settings.
pub mod settings {
    /// Days kept originals are kept; 0: until removed. 30 unless set.
    pub const KEPT_DAYS: &str = "kept-days";
    /// The night window: `<start hour>,<end hour>,<minutes behind UTC>`.
    pub const WINDOW: &str = "convert-window";
    /// When the admin last asked for failed page copies to be tried again.
    pub const RETRY_COPIES: &str = "variants-retry";

    /// The preset a library's new uploads are converted with.
    pub fn uploads(folder: &str) -> String {
        format!("convert/{folder}")
    }
}

/// Days the converter keeps originals; 0: until removed.
pub fn kept_days(a: &Accounts) -> i64 {
    a.setting(settings::KEPT_DAYS)
        .ok()
        .flatten()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30)
}

/// The keep times offered, in days (0: until removed).
pub const KEEP_CHOICES: [i64; 5] = [7, 14, 30, 90, 0];

/// The preset new uploads to a library are converted with, if any.
pub fn upload_preset(a: &Accounts, folder: &str) -> Option<Preset> {
    a.setting(&settings::uploads(folder))
        .ok()
        .flatten()
        .and_then(|p| Preset::parse(&p))
}

/// Hours conversions wait for: from `start` to `end` (local hours of
/// whoever set it, `offset` minutes behind UTC as a browser says it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub start: u8,
    pub end: u8,
    pub offset: i32,
}

impl Window {
    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.split(',').map(str::trim);
        let start: u8 = it.next()?.parse().ok()?;
        let end: u8 = it.next()?.parse().ok()?;
        let offset: i32 = it.next().unwrap_or("0").parse().ok()?;
        (start < 24 && end < 24 && start != end && offset.abs() <= 14 * 60).then_some(Window {
            start,
            end,
            offset,
        })
    }

    pub fn store(&self) -> String {
        format!("{},{},{}", self.start, self.end, self.offset)
    }

    /// Whether `now` (unix seconds) is inside it.
    pub fn is_open(&self, now: i64) -> bool {
        let local = now / 60 - i64::from(self.offset);
        let hour = local.div_euclid(60).rem_euclid(24) as u8;
        if self.start < self.end {
            (self.start..self.end).contains(&hour)
        } else {
            hour >= self.start || hour < self.end
        }
    }

    /// `01:00–06:00`.
    pub fn label(&self) -> String {
        format!("{:02}:00–{:02}:00", self.start, self.end)
    }
}

/// The night window, if one is set.
pub fn window(a: &Accounts) -> Option<Window> {
    a.setting(settings::WINDOW)
        .ok()
        .flatten()
        .and_then(|w| Window::parse(&w))
}

// The catalogue.

/// A book as the converter sees it: its path, its original
/// (`<hash>.<ext>`), its size, and why it cannot be converted, if not.
type BookInfo = (
    String,
    Option<(blake3::Hash, String)>,
    u64,
    Option<&'static str>,
);

/// A book's new file: its hash, CRC-32, size and members.
type NewFile = (blake3::Hash, u32, u64, Vec<Member>);

/// A kept original, as [`Catalog::kept_original`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub op: i64,
    pub original: blake3::Hash,
    pub ext: String,
    pub size: u64,
    /// The book's file the conversion made.
    pub converted: blake3::Hash,
    pub at: i64,
}

/// What a change converted so far: books converted, books left as they
/// were, books still to do, and the converted books' bytes before and
/// after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub converted: i64,
    pub left: i64,
    pub todo: i64,
    pub before: u64,
    pub after: u64,
}

impl Summary {
    /// `12 books converted, 1.2 GB to 480 MB; 2 left as they were`.
    pub fn text(&self) -> String {
        let mut t = if self.converted > 0 {
            format!(
                "{} converted, {} to {}",
                crate::html::plural(self.converted, "book", "books"),
                crate::html::human_size(self.before),
                crate::html::human_size(self.after)
            )
        } else {
            "No book converted".to_owned()
        };
        if self.left > 0 {
            t.push_str(&format!(
                "; {} left as {}",
                crate::html::plural(self.left, "book", "books"),
                if self.left == 1 {
                    "it was"
                } else {
                    "they were"
                }
            ));
        }
        t
    }
}

/// A page done for the conversion under way: its number, its hash then,
/// and its new bytes' blob (`hash`, format, length), if it has new bytes.
type DonePage = (i64, blake3::Hash, Option<(blake3::Hash, String, u64)>);

impl Catalog {
    /// A value the catalogue remembers of itself.
    pub fn meta_value(&self, key: &str) -> Result<Option<String>, Error> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
    }

    pub fn set_meta_value(&self, key: &str, value: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    /// Queues `books` for the change `op`, each once, with their pages
    /// for progress. Returns their pages in all.
    pub fn convert_queue(&mut self, op: i64, preset: Preset, books: &[i64]) -> Result<i64, Error> {
        let tx = self.conn.transaction()?;
        for &b in books {
            tx.execute(
                "INSERT OR IGNORE INTO convert_queue (op, book_id, preset, pages)
                 SELECT ?1, id, ?2,
                        page_count - (SELECT count(*) FROM videos WHERE book_id = books.id)
                 FROM books WHERE id = ?3",
                params![op, preset.as_str(), b],
            )?;
        }
        let pages = tx.query_row(
            "SELECT COALESCE(SUM(pages), 0) FROM convert_queue WHERE op = ?1",
            [op],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(pages)
    }

    /// The changes with books still to convert, oldest first.
    pub fn convert_ops(&self) -> Result<Vec<i64>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT op FROM convert_queue WHERE state IS NULL ORDER BY op",
        )?;
        stmt.query_map([], |r| r.get(0))?.collect()
    }

    /// The next book a change converts, and with what.
    pub fn convert_next(&self, op: i64) -> Result<Option<(i64, Preset)>, Error> {
        self.conn
            .query_row(
                "SELECT book_id, preset FROM convert_queue WHERE op = ?1 AND state IS NULL
                 ORDER BY book_id LIMIT 1",
                [op],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map(|o| o.map(|(b, p)| (b, Preset::parse(&p).unwrap_or(Preset::Default))))
    }

    /// A change's pages done (of books done or left) and in all.
    pub fn convert_progress(&self, op: i64) -> Result<(i64, i64), Error> {
        self.conn.query_row(
            "SELECT COALESCE(SUM(CASE WHEN state IS NOT NULL THEN pages END), 0),
                    COALESCE(SUM(pages), 0)
             FROM convert_queue WHERE op = ?1",
            [op],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    /// Records how a book of a change went: `done` (with its bytes before
    /// and after) or `left: <why>`.
    pub fn convert_mark(
        &self,
        op: i64,
        book: i64,
        state: &str,
        sizes: Option<(u64, u64)>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE convert_queue SET state = ?3, before = ?4, after = ?5
             WHERE op = ?1 AND book_id = ?2",
            params![
                op,
                book,
                state,
                sizes.map(|s| s.0 as i64),
                sizes.map(|s| s.1 as i64)
            ],
        )?;
        Ok(())
    }

    /// Drops the books a change has still to do (it was cancelled), and
    /// what was done of them. Returns how many.
    pub fn convert_drop(&mut self, op: i64) -> Result<usize, Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM convert_pages WHERE book_id IN
               (SELECT book_id FROM convert_queue WHERE op = ?1 AND state IS NULL)
             AND book_id NOT IN (SELECT book_id FROM convert_queue WHERE op <> ?1 AND state IS NULL)",
            [op],
        )?;
        let n = tx.execute(
            "DELETE FROM convert_queue WHERE op = ?1 AND state IS NULL",
            [op],
        )?;
        tx.commit()?;
        Ok(n)
    }

    pub fn convert_summary(&self, op: i64) -> Result<Summary, Error> {
        self.conn.query_row(
            "SELECT COALESCE(SUM(state = 'done'), 0), COALESCE(SUM(state LIKE 'left%'), 0),
                    COALESCE(SUM(state IS NULL), 0), COALESCE(SUM(before), 0), COALESCE(SUM(after), 0)
             FROM convert_queue WHERE op = ?1",
            [op],
            |r| {
                Ok(Summary {
                    converted: r.get(0)?,
                    left: r.get(1)?,
                    todo: r.get(2)?,
                    before: r.get::<_, i64>(3)? as u64,
                    after: r.get::<_, i64>(4)? as u64,
                })
            },
        )
    }

    /// Why the books of a change were left as they were, with how many.
    pub fn convert_left(&self, op: i64) -> Result<Vec<(String, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT substr(state, 7), count(*) FROM convert_queue
             WHERE op = ?1 AND state LIKE 'left: %' GROUP BY state ORDER BY count(*) DESC",
        )?;
        stmt.query_map([op], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    fn convert_done_pages(&self, book: i64) -> Result<Vec<DonePage>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT number, source, hash, format, length FROM convert_pages
             WHERE book_id = ?1 ORDER BY number",
        )?;
        stmt.query_map([book], |r| {
            let new = match r.get::<_, Option<[u8; 32]>>(2)? {
                Some(h) => Some((
                    blake3::Hash::from_bytes(h),
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)? as u64,
                )),
                None => None,
            };
            Ok((r.get(0)?, hash_from_row(r, 1)?, new))
        })?
        .collect()
    }

    fn convert_page_done(
        &self,
        book: i64,
        number: i64,
        source: &blake3::Hash,
        new: Option<(&blake3::Hash, &str, u64)>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO convert_pages (book_id, number, source, hash, format, length)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                book,
                number,
                source.as_bytes(),
                new.map(|n| n.0.as_bytes().to_vec()),
                new.map(|n| n.1),
                new.map(|n| n.2 as i64)
            ],
        )?;
        Ok(())
    }

    fn convert_forget_pages(&self, book: i64) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM convert_pages WHERE book_id = ?1", [book])?;
        Ok(())
    }

    /// A book the worker converted: its file is now `original` (`<hash>.<ext>`,
    /// CRC-32, `size` bytes) with `pages`; the file and pages it had are
    /// kept for Undo. Its id, place, details and progress stay.
    pub fn converted(
        &mut self,
        book: i64,
        (op, preset): (i64, Preset),
        original: (&blake3::Hash, &str, u32),
        size: u64,
        pages: &[Page],
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO kept_originals
               (book_id, op, preset, original, original_ext, original_crc, size, mtime, converted, at)
             SELECT id, ?2, ?3, original, original_ext, original_crc, size, mtime, ?4, ?5
             FROM books WHERE id = ?1 AND original IS NOT NULL",
            params![
                book,
                op,
                preset.as_str(),
                original.0.as_bytes(),
                crate::accounts::now()
            ],
        )?;
        tx.execute("DELETE FROM kept_pages WHERE book_id = ?1", [book])?;
        tx.execute(
            "INSERT INTO kept_pages (book_id, number, hash, format, length, offset, file, width, height)
             SELECT book_id, number, hash, format, length, offset, file, width, height
             FROM pages WHERE book_id = ?1",
            [book],
        )?;
        tx.execute(
            "UPDATE books SET original = ?2, original_ext = ?3, original_crc = ?4, size = ?5,
               mtime = 0 WHERE id = ?1",
            params![
                book,
                original.0.as_bytes(),
                original.1,
                original.2,
                size as i64
            ],
        )?;
        tx.execute("DELETE FROM pages WHERE book_id = ?1", [book])?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO pages (book_id, number, hash, format, length, offset, file, width, height)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8)",
            )?;
            for p in pages {
                insert.execute(params![
                    book,
                    p.number,
                    p.hash.as_bytes(),
                    p.format,
                    p.length as i64,
                    p.offset.map(|o| o as i64),
                    p.size.map(|s| s.width),
                    p.size.map(|s| s.height),
                ])?;
            }
        }
        tx.execute("DELETE FROM convert_pages WHERE book_id = ?1", [book])?;
        tx.execute(
            "INSERT OR REPLACE INTO converted (book_id, preset, before, after, at)
             SELECT book_id, preset, size, ?2, at FROM kept_originals WHERE book_id = ?1",
            params![book, size as i64],
        )?;
        tx.commit()
    }

    /// A book's kept original, if it has one.
    pub fn kept_original(&self, book: i64) -> Result<Option<Kept>, Error> {
        self.conn
            .query_row(
                "SELECT op, original, original_ext, size, converted, at FROM kept_originals
                 WHERE book_id = ?1",
                [book],
                |r| {
                    Ok(Kept {
                        op: r.get(0)?,
                        original: hash_from_row(r, 1)?,
                        ext: r.get(2)?,
                        size: r.get::<_, i64>(3)? as u64,
                        converted: hash_from_row(r, 4)?,
                        at: r.get(5)?,
                    })
                },
            )
            .optional()
    }

    /// Points a converted book back at its kept original, as it was before,
    /// and forgets the kept copy. False if it has none, or no longer has
    /// the file the conversion made.
    pub fn unconvert(&mut self, book: i64) -> Result<bool, Error> {
        let Some(kept) = self.kept_original(book)? else {
            return Ok(false);
        };
        if self.original(book)?.map(|o| o.0) != Some(kept.converted) {
            return Ok(false);
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE books SET (original, original_ext, original_crc, size, mtime) =
               (SELECT original, original_ext, original_crc, size, mtime FROM kept_originals
                WHERE book_id = ?1)
             WHERE id = ?1",
            [book],
        )?;
        tx.execute("DELETE FROM pages WHERE book_id = ?1", [book])?;
        tx.execute(
            "INSERT INTO pages (book_id, number, hash, format, length, offset, file, width, height)
             SELECT book_id, number, hash, format, length, offset, file, width, height
             FROM kept_pages WHERE book_id = ?1",
            [book],
        )?;
        tx.execute("DELETE FROM kept_pages WHERE book_id = ?1", [book])?;
        tx.execute("DELETE FROM kept_originals WHERE book_id = ?1", [book])?;
        tx.execute("DELETE FROM converted WHERE book_id = ?1", [book])?;
        tx.commit()?;
        Ok(true)
    }

    /// Whether an optimization's originals are gone (freed early, or past
    /// their keep time) while books it converted still are: it can't be
    /// undone. One undone already, or that converted nothing, is not.
    pub fn originals_freed(&self, op: i64) -> Result<bool, Error> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM journal j JOIN converted cv ON cv.book_id = j.book
                            WHERE j.op = ?1 AND j.action = 'convert')
                AND NOT EXISTS (SELECT 1 FROM kept_originals WHERE op = ?1)",
            [op],
            |r| r.get(0),
        )
    }

    /// Forgets originals kept since before `before` (unix seconds); their
    /// bytes go with [`crate::blobs::free_unused`]. Returns how many.
    pub fn expire_kept(&mut self, before: i64) -> Result<usize, Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM kept_pages WHERE book_id IN
               (SELECT book_id FROM kept_originals WHERE at < ?1)",
            [before],
        )?;
        let n = tx.execute("DELETE FROM kept_originals WHERE at < ?1", [before])?;
        tx.commit()?;
        Ok(n)
    }

    /// Forgets the originals one conversion kept (`op`), or all of them;
    /// their bytes go with [`crate::blobs::free_unused`]. Returns how many.
    pub fn free_kept(&mut self, op: Option<i64>) -> Result<usize, Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM kept_pages WHERE book_id IN
               (SELECT book_id FROM kept_originals WHERE ?1 IS NULL OR op = ?1)",
            [op],
        )?;
        let n = tx.execute(
            "DELETE FROM kept_originals WHERE ?1 IS NULL OR op = ?1",
            [op],
        )?;
        tx.commit()?;
        Ok(n)
    }

    /// Originals kept, and their bytes.
    pub fn kept_totals(&self) -> Result<(i64, u64), Error> {
        self.conn.query_row(
            "SELECT count(*), COALESCE(SUM(size), 0) FROM kept_originals",
            [],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
        )
    }

    /// Why a book cannot be converted, if it cannot (shown before it is
    /// queued; looked at again when it is converted).
    /// A book Default went through whose pages all stayed as they were:
    /// kept with the file it had, so a new file is offered again.
    pub fn convert_found_nothing(
        &self,
        book: i64,
        preset: Preset,
        original: &blake3::Hash,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO convert_nothing (book_id, preset, original, at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                book,
                preset.as_str(),
                original.as_bytes(),
                crate::accounts::now()
            ],
        )?;
        Ok(())
    }

    pub fn convert_blocker(&self, book: i64) -> Result<Option<&'static str>, Error> {
        Ok(match self.convert_info(book)? {
            None => Some("it is gone"),
            Some((.., why)) => why,
        })
    }

    /// What a book is, for the converter: its path, its original
    /// (`<hash>.<ext>`), its size, and why it cannot be converted, if not.
    fn convert_info(&self, book: i64) -> Result<Option<BookInfo>, Error> {
        self.conn
            .query_row(
                "SELECT path, original, original_ext, size, gone IS NOT NULL OR trash IS NOT NULL,
                   EXISTS(SELECT 1 FROM chapters WHERE book_id = books.id),
                   EXISTS(SELECT 1 FROM pages WHERE book_id = books.id AND file IS NOT NULL),
                   EXISTS(SELECT 1 FROM converted WHERE book_id = books.id),
                   EXISTS(SELECT 1 FROM convert_nothing n
                          WHERE n.book_id = books.id AND n.original = books.original)
                 FROM books WHERE id = ?1",
                [book],
                |r| {
                    let path: String = r.get(0)?;
                    let original: Option<(blake3::Hash, String)> = match (
                        r.get::<_, Option<[u8; 32]>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ) {
                        (Some(h), Some(e)) => Some((blake3::Hash::from_bytes(h), e)),
                        _ => None,
                    };
                    let why = if r.get(4)? {
                        Some("it was deleted")
                    } else if r.get(5)? {
                        Some("an EPUB keeps its pictures")
                    } else if r.get(6)? || original.is_none() {
                        Some("it is not stored as one file yet")
                    } else if r.get(7)? {
                        Some(CONVERTED)
                    } else if r.get(8)? {
                        Some(NOTHING_SMALLER)
                    } else if !original
                        .as_ref()
                        .is_some_and(|(_, e)| matches!(e.as_str(), "cbz" | "zip"))
                    {
                        Some("only CBZ and ZIP books are converted for now")
                    } else {
                        None
                    };
                    Ok((path, original, r.get::<_, i64>(3)? as u64, why))
                },
            )
            .optional()
    }
}

// A book.

/// Why a book is left: converted by Koma-1 already.
pub const CONVERTED: &str = "it was converted already";

/// Why a book is left: Optimize went through it and no page got smaller.
pub const NOTHING_SMALLER: &str = "it was optimized already: no page got smaller";

/// Schema 32 to 33: books Default went through without a page getting
/// smaller ([`NOTHING_SMALLER`]), with the file they had then.
pub(crate) const NOTHING_TABLE: &str = "CREATE TABLE IF NOT EXISTS convert_nothing (
    book_id   INTEGER PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    preset    TEXT NOT NULL,          -- crate::convert::Preset
    original  BLOB NOT NULL,          -- the book's file then (books.original)
    at        INTEGER NOT NULL
);";

/// Whether a book is left because Optimize has done what it can with it:
/// such books are not offered again.
pub fn optimized(why: Option<&str>) -> bool {
    matches!(why, Some(CONVERTED | NOTHING_SMALLER))
}

/// How converting a book went.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Converted: its bytes before and after.
    Converted(u64, u64),
    /// Left as it is, and why.
    Left(String),
    /// Stopped between pages; what was done is kept for next time.
    Stopped,
}

/// Where a change's progress is reported while a book is converted: the
/// change, its pages done before this book, and in all.
pub struct Progress<'a> {
    pub op: i64,
    pub before: i64,
    pub total: i64,
    pub message: &'a str,
}

/// A page handed to a thread.
struct Task {
    number: i64,
    hash: blake3::Hash,
    place: PageLocation,
    cost: u64,
}

/// What a thread made of a page: its new blob, none (kept as it is), or a
/// blob that could not be written.
type Made = Result<Option<(blake3::Hash, &'static str, u64)>, ScanError>;

/// Converts one book with `preset` for the change `op`: its pages encoded
/// ([`variants::workers`] at a time, within the memory budget), each
/// recorded as it is done, then the new file written, checked and swapped
/// in, the original kept. A stop is honoured between pages.
#[allow(clippy::too_many_arguments)]
pub fn convert_book(
    library: &Path,
    blobs: &BlobStore,
    catalog: &mut Catalog,
    (op, preset): (i64, Preset),
    book: i64,
    should_stop: &dyn Fn() -> bool,
    progress: &Progress<'_>,
) -> Result<Outcome, ScanError> {
    let Some((path, original, size, why)) = catalog.convert_info(book)? else {
        return Ok(Outcome::Left("it is gone".into()));
    };
    if let Some(why) = why {
        return Ok(Outcome::Left(why.into()));
    }
    let Some((orig_hash, orig_ext)) = original else {
        return Ok(Outcome::Left("it is not stored as one file yet".into()));
    };
    let pages = catalog.pages(book)?;
    if pages.is_empty() {
        return Ok(Outcome::Left("it has no pages".into()));
    }
    // Pages done before a stop, if the book is the same.
    let mut done: HashMap<i64, Option<(blake3::Hash, String, u64)>> = HashMap::new();
    for (number, source, new) in catalog.convert_done_pages(book)? {
        if pages.iter().any(|p| p.number == number && p.hash == source) {
            done.insert(number, new);
        }
    }
    if done.len() < catalog.convert_done_pages(book)?.len() {
        // The book changed since: start again.
        catalog.convert_forget_pages(book)?;
        done.clear();
    }
    let todo: Vec<&Page> = pages
        .iter()
        .filter(|p| !done.contains_key(&p.number))
        .collect();
    let limits = Limits::default();
    let report = |catalog: &Catalog, n: usize| {
        let _ = catalog.set_op(
            progress.op,
            "running",
            progress.before + n as i64,
            progress.total,
            progress.message,
        );
    };
    report(catalog, done.len());
    let threads = variants::workers().clamp(1, todo.len().max(1));
    let budget = variants::memory_budget();
    let (task_tx, task_rx) = mpsc::channel::<Task>();
    let task_rx = Mutex::new(task_rx);
    let (made_tx, made_rx) = mpsc::channel::<(Task, Made)>();
    let stopped = std::thread::scope(|scope| -> Result<bool, ScanError> {
        for _ in 0..threads {
            let (task_rx, made_tx, limits) = (&task_rx, made_tx.clone(), &limits);
            scope.spawn(move || {
                loop {
                    let next = task_rx.lock().map(|rx| rx.recv());
                    let Ok(Ok(task)) = next else { return };
                    let made = make_page(library, blobs, limits, preset, &task);
                    if made_tx.send((task, made)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(made_tx);
        let mut todo = todo.into_iter().peekable();
        let (mut in_flight, mut in_flight_cost) = (0usize, 0u64);
        let mut stopped = false;
        let mut failed: Option<ScanError> = None;
        loop {
            while failed.is_none() && !stopped && in_flight < threads {
                let Some(page) = todo.peek() else { break };
                let pixels = page.size.map(|s| u64::from(s.width) * u64::from(s.height));
                let cost = page_cost(preset, pixels, &limits);
                if in_flight > 0 && in_flight_cost + cost > budget {
                    break;
                }
                if should_stop() {
                    stopped = true;
                    break;
                }
                let Some(page) = todo.next() else { break };
                let task = Task {
                    number: page.number,
                    hash: page.hash,
                    place: PageLocation {
                        book_path: path.clone(),
                        format: page.format.clone(),
                        length: page.length,
                        offset: page.offset,
                        original: Some((orig_hash, orig_ext.clone())),
                    },
                    cost,
                };
                if task_tx.send(task).is_err() {
                    break;
                }
                in_flight += 1;
                in_flight_cost += cost;
            }
            if in_flight == 0 {
                break;
            }
            let Ok((task, made)) = made_rx.recv() else {
                break;
            };
            in_flight -= 1;
            in_flight_cost -= task.cost;
            if failed.is_some() {
                continue;
            }
            match made {
                Ok(new) => {
                    let row = new.as_ref().map(|(h, f, l)| (h, *f, *l));
                    if let Err(e) = catalog.convert_page_done(book, task.number, &task.hash, row) {
                        failed = Some(e.into());
                        continue;
                    }
                    done.insert(task.number, new.map(|(h, f, l)| (h, f.to_owned(), l)));
                    report(catalog, done.len());
                }
                Err(e) => failed = Some(e),
            }
        }
        drop(task_tx);
        match failed {
            Some(e) => Err(e),
            None => Ok(stopped),
        }
    })?;
    if stopped {
        return Ok(Outcome::Stopped);
    }
    if !done.values().any(Option::is_some) {
        catalog.convert_forget_pages(book)?;
        // Optimized already, as far as Default goes: not offered again
        // while the book's file stays this one. (A book Lossless leaves
        // may still get smaller with Default.)
        if preset == Preset::Default {
            catalog.convert_found_nothing(book, preset, &orig_hash)?;
        }
        return Ok(Outcome::Left("no page would get smaller".into()));
    }
    let written = match write_book(blobs, &pages, &done, (&orig_hash, &orig_ext)) {
        Ok(Ok(w)) => w,
        Ok(Err(why)) => {
            catalog.convert_forget_pages(book)?;
            return Ok(Outcome::Left(why));
        }
        Err(e) => return Err(e),
    };
    // Still the same book: not changed, moved to the trash or converted
    // meanwhile (a change runs between jobs).
    let still = catalog.convert_info(book)?;
    let same = still
        .as_ref()
        .is_some_and(|(_, o, _, why)| why.is_none() && o.as_ref().map(|o| o.0) == Some(orig_hash))
        && catalog.pages(book)? == pages;
    if !same {
        let _ = crate::system::remove_file(&written.temp);
        catalog.convert_forget_pages(book)?;
        return Ok(Outcome::Left("it changed while it was converted".into()));
    }
    blobs
        .commit(&written.temp, &written.hash, &orig_ext)
        .map_err(|e| ScanError::Io(written.temp.clone(), e))?;
    catalog.converted(
        book,
        (op, preset),
        (&written.hash, &orig_ext, written.crc),
        written.size,
        &written.pages,
    )?;
    crate::scan::relocate_videos(blobs, catalog, book)?;
    catalog.enqueue(JobKind::Variants, &path)?;
    Ok(Outcome::Converted(size, written.size))
}

/// Reads one page and converts it; its new bytes go to the blob store.
fn make_page(
    library: &Path,
    blobs: &BlobStore,
    limits: &Limits,
    preset: Preset,
    task: &Task,
) -> Made {
    let bytes = variants::read_page(library, blobs, &task.hash, &task.place).map_err(|e| {
        ScanError::Io(
            blobs.path(
                &task.place.original.as_ref().map_or(task.hash, |o| o.0),
                "page",
            ),
            e,
        )
    })?;
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        convert_page(&bytes, &task.place.format, preset, limits)
    }))
    .unwrap_or_else(|_| Err(variants::Error::Encode("the encoder failed".into())));
    match made {
        Ok(Some((new, ext))) => {
            let hash = blobs
                .put(&new, ext)
                .map_err(|e| ScanError::Io(blobs.path(&blake3::hash(&new), ext), e))?;
            Ok(Some((hash, ext, new.len() as u64)))
        }
        Ok(None) => Ok(None),
        // A page that cannot be converted stays as it is.
        Err(e) => {
            log::info(
                "convert: page left as it is",
                &[
                    ("path", &task.place.book_path),
                    ("page", &(task.number + 1).to_string()),
                    ("why", &e.to_string()),
                ],
            );
            Ok(None)
        }
    }
}

/// A book's new file, written and checked, not yet stored.
struct Written {
    temp: std::path::PathBuf,
    hash: blake3::Hash,
    crc: u32,
    size: u64,
    /// Its pages, at their offsets in it.
    pages: Vec<Page>,
}

/// Writes the book's new file to a temporary file in the blob store: every
/// member of its file in order, pages with their new bytes under their name
/// with the new extension, other files (`ComicInfo.xml`) as they are, all
/// stored; then reads it back and checks every page. `Ok(Err(why))`: the
/// book is left as it is.
fn write_book(
    blobs: &BlobStore,
    pages: &[Page],
    done: &HashMap<i64, Option<(blake3::Hash, String, u64)>>,
    (orig_hash, orig_ext): (&blake3::Hash, &str),
) -> Result<Result<Written, String>, ScanError> {
    let orig_path = blobs.path(orig_hash, orig_ext);
    let io_err = |p: &Path, e: io::Error| ScanError::Io(p.to_path_buf(), e);
    let entries = match zip::read_file_index(&orig_path, &ZipLimits::default()) {
        Ok(e) => e,
        Err(e) => return Ok(Err(format!("its file cannot be read: {e}"))),
    };
    let file = File::open(&orig_path).map_err(|e| io_err(&orig_path, e))?;
    let page_entries = archive::pages(&entries);
    if page_entries.len() != pages.len() {
        return Ok(Err("its file no longer matches the catalogue".into()));
    }
    // Each page's entry, its new name and the bytes it gets.
    let mut wanted: HashMap<&str, (usize, String)> = HashMap::new();
    let mut names = Vec::with_capacity(pages.len());
    for (i, (e, p)) in page_entries.iter().zip(pages).enumerate() {
        let name = match done.get(&p.number) {
            Some(Some((_, format, _))) => match e.name.rsplit_once('.') {
                Some((stem, _)) => format!("{stem}.{format}"),
                None => format!("{}.{format}", e.name),
            },
            _ => e.name.clone(),
        };
        names.push(name.clone());
        wanted.insert(e.name.as_str(), (i, name));
    }
    // The new names must read in the same order, and none twice.
    let mut sorted = names.clone();
    sorted.sort_by(|a, b| crate::natsort::compare_paths(a, b));
    let mut lower: HashSet<String> = HashSet::new();
    let kept_names: Vec<&str> = entries
        .iter()
        .filter(|e| {
            !e.is_dir() && !archive::is_hidden(&e.name) && !wanted.contains_key(e.name.as_str())
        })
        .map(|e| e.name.as_str())
        .collect();
    let unique = names
        .iter()
        .map(String::as_str)
        .chain(kept_names.iter().copied())
        .all(|n| lower.insert(n.to_lowercase()));
    if sorted != names || !unique {
        return Ok(Err("its page names would clash once converted".into()));
    }

    let (temp, out) = blobs
        .temp()
        .map_err(|e| io_err(Path::new("blobs/tmp"), e))?;
    let written = (|| -> io::Result<Result<NewFile, String>> {
        let mut out = crate::pack::HashingWriter::new(BufWriter::new(out));
        let mut members = Vec::with_capacity(entries.len());
        for e in &entries {
            if e.is_dir() || archive::is_hidden(&e.name) {
                continue;
            }
            let (name, bytes) = match wanted.get(e.name.as_str()) {
                Some((i, name)) => {
                    let p = &pages[*i];
                    let bytes = match done.get(&p.number) {
                        Some(Some((hash, format, len))) => {
                            let b = std::fs::read(blobs.path(hash, format))?;
                            if blake3::hash(&b) != *hash || b.len() as u64 != *len {
                                return Ok(Err(format!(
                                    "page {} changed since it was converted",
                                    p.number + 1
                                )));
                            }
                            b
                        }
                        _ => {
                            let mut b = Vec::with_capacity(e.uncompressed_size as usize);
                            if copy_page(&file, e, &PageLimits::default(), &mut b).is_err()
                                || blake3::hash(&b) != p.hash
                            {
                                return Ok(Err(format!(
                                    "page {} is not the bytes it was",
                                    p.number + 1
                                )));
                            }
                            b
                        }
                    };
                    (name.clone(), bytes)
                }
                None if crate::video::is_video_name(&e.name) => {
                    // A set's video (M10): streamed, never held whole.
                    if e.encrypted || matches!(e.method, Method::Other(_)) {
                        return Ok(Err(format!("{} cannot be copied", e.name)));
                    }
                    let size = e.uncompressed_size;
                    let offset = out.at;
                    out.write_all(&zipout::local_header(&e.name, e.crc32, size))?;
                    let limits = PageLimits {
                        max_bytes: crate::video::MAX_VIDEO_BYTES,
                        ..PageLimits::default()
                    };
                    if copy_page(&file, e, &limits, &mut out).is_err() {
                        return Ok(Err(format!("{} cannot be copied", e.name)));
                    }
                    members.push(Member {
                        name: e.name.clone(),
                        crc: e.crc32,
                        size,
                        offset,
                    });
                    continue;
                }
                None => {
                    if e.encrypted || matches!(e.method, Method::Other(_)) {
                        return Ok(Err(format!("{} cannot be copied", e.name)));
                    }
                    let limits = PageLimits {
                        max_bytes: MAX_OTHER_BYTES,
                        ..PageLimits::default()
                    };
                    let mut b = Vec::new();
                    if copy_page(&file, e, &limits, &mut b).is_err() {
                        return Ok(Err(format!("{} cannot be copied", e.name)));
                    }
                    (e.name.clone(), b)
                }
            };
            let size = bytes.len() as u64;
            let crc = crate::archive::crc32::checksum(&bytes);
            let offset = out.at;
            out.write_all(&zipout::local_header(&name, crc, size))?;
            out.write_all(&bytes)?;
            members.push(Member {
                name,
                crc,
                size,
                offset,
            });
        }
        let at = out.at;
        out.write_all(&zipout::central_directory(&members, at, 0xFFFF_FFFF))?;
        let (hash, crc, size, inner) = out.finish()?;
        let file = inner.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.sync_all()?;
        Ok(Ok((hash, crc, size, members)))
    })();
    let fail = |temp: &Path| {
        let _ = crate::system::remove_file(temp);
    };
    let (hash, crc, size, members) = match written {
        Ok(Ok(w)) => w,
        Ok(Err(why)) => {
            fail(&temp);
            return Ok(Err(why));
        }
        Err(e) => {
            fail(&temp);
            return Err(io_err(&temp, e));
        }
    };

    // Read back: the pages in the same order, each the bytes meant for it.
    let check = (|| -> Result<Vec<Page>, String> {
        let entries =
            zip::read_file_index(&temp, &ZipLimits::default()).map_err(|e| e.to_string())?;
        if entries.len() != members.len() {
            return Err("its new file has other members".into());
        }
        let file = File::open(&temp).map_err(|e| e.to_string())?;
        let read = archive::pages(&entries);
        if read.len() != pages.len() {
            return Err("its new file has other pages".into());
        }
        let mut out = Vec::with_capacity(pages.len());
        for ((e, p), name) in read.iter().zip(pages).zip(&names) {
            if e.name != *name || e.method != Method::Stored {
                return Err(format!("page {} is out of place", p.number + 1));
            }
            let (hash, format, length) = match done.get(&p.number) {
                Some(Some((h, f, l))) => (*h, f.clone(), *l),
                _ => (p.hash, p.format.clone(), p.length),
            };
            let mut b = vec![0; e.uncompressed_size as usize];
            crate::system::read_exact_at(&file, &mut b, e.data_offset)
                .map_err(|e| e.to_string())?;
            if b.len() as u64 != length || blake3::hash(&b) != hash {
                return Err(format!("page {} reads back wrong", p.number + 1));
            }
            out.push(Page {
                number: p.number,
                hash,
                format,
                length,
                offset: Some(e.data_offset),
                file: None,
                size: p.size,
            });
        }
        Ok(out)
    })();
    match check {
        Ok(pages) => Ok(Ok(Written {
            temp,
            hash,
            crc,
            size,
            pages,
        })),
        Err(why) => {
            fail(&temp);
            Ok(Err(format!("its new file failed its check: {why}")))
        }
    }
}

// The worker's side.

/// Takes up a `convert` change: queues its books (those of its payload's
/// `books`, or those the upload change `after` added), with its preset.
/// Nothing to do once taken up: [`step`] converts them.
pub fn take_up(catalog: &mut Catalog, op: &Op) {
    if catalog.op_state(op.id).ok().flatten().is_some() {
        return;
    }
    let p: Value = serde_json::from_str(&op.payload).unwrap_or_default();
    let preset = p
        .get("preset")
        .and_then(Value::as_str)
        .and_then(Preset::parse)
        .unwrap_or(Preset::Default);
    let mut books: Vec<i64> = p
        .get("books")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if let Some(after) = p.get("after").and_then(Value::as_i64) {
        books.extend(
            catalog
                .journal_of(after)
                .unwrap_or_default()
                .iter()
                .filter(|e| e.action == "add")
                .filter_map(|e| e.book),
        );
    }
    let queued = catalog.convert_queue(op.id, preset, &books);
    let (state, total, message) = match queued {
        Ok(0) => ("done", 0, "nothing to convert".to_owned()),
        Ok(total) => ("queued", total, "waiting for the worker".to_owned()),
        Err(e) => ("failed", 0, format!("catalogue: {e}")),
    };
    let _ = catalog.set_op(op.id, state, 0, total, &message);
}

/// What [`step`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A book converted or left, or a change paused or cancelled: look
    /// again.
    Did,
    /// Nothing that may run now.
    Nothing,
    /// The worker is stopping.
    Stopped,
}

/// Whether a change may convert now: no night window, inside it, or Run
/// now pressed.
fn may_run(window: Option<Window>, control: &str, now: i64) -> bool {
    control == "now" || window.is_none_or(|w| w.is_open(now))
}

/// Whether conversions wait that may run now (the idle worker looks).
pub fn due(data: &Path, catalog: &Catalog) -> bool {
    let Ok(ops) = catalog.convert_ops() else {
        return false;
    };
    if ops.is_empty() {
        return false;
    }
    let Ok(Some(a)) = Accounts::open_read_only(&data.join("accounts.db")) else {
        return true;
    };
    let (window, now) = (window(&a), crate::accounts::now());
    ops.iter().any(|&op| {
        let control = a
            .op(op)
            .ok()
            .flatten()
            .map(|o| o.control)
            .unwrap_or_default();
        control == "cancel"
            || (control == "pause"
                && catalog
                    .op_state(op)
                    .ok()
                    .flatten()
                    .is_some_and(|s| s.state != "paused"))
            || (control != "pause" && may_run(window, &control, now))
    })
}

/// Converts the next book that may be converted now, or carries out a
/// pause or a cancel. Called by the worker when its job queue is empty.
pub fn step(
    library: &Path,
    data: &Path,
    catalog: &mut Catalog,
    should_stop: &dyn Fn() -> bool,
) -> Result<Step, ScanError> {
    let ops = catalog.convert_ops()?;
    if ops.is_empty() {
        return Ok(Step::Nothing);
    }
    let accounts = Accounts::open_read_only(&data.join("accounts.db"))
        .ok()
        .flatten();
    let window = accounts.as_ref().and_then(window);
    let now = crate::accounts::now();
    let control_of = |op: i64| {
        accounts
            .as_ref()
            .and_then(|a| a.op(op).ok().flatten())
            .map(|o| o.control)
            .unwrap_or_default()
    };
    for op in ops {
        let control = control_of(op);
        let state = catalog.op_state(op)?;
        let (done, total) = catalog.convert_progress(op)?;
        match control.as_str() {
            "cancel" => {
                catalog.convert_drop(op)?;
                let s = catalog.convert_summary(op)?;
                let message = format!(
                    "cancelled: {}; what was converted stays, and can be undone",
                    s.text()
                );
                catalog.set_op(op, "cancelled", done, total, &message)?;
                return Ok(Step::Did);
            }
            "pause" => {
                if state.as_ref().is_none_or(|s| s.state != "paused") {
                    catalog.set_op(op, "paused", done, total, "paused")?;
                    return Ok(Step::Did);
                }
                continue;
            }
            _ => {}
        }
        if !may_run(window, &control, now) {
            let message = match window {
                Some(w) => format!("waiting for the night window, {}", w.label()),
                None => "waiting for the worker".to_owned(),
            };
            if state
                .as_ref()
                .is_none_or(|s| s.message != message || s.state != "queued")
            {
                catalog.set_op(op, "queued", done, total, &message)?;
            }
            continue;
        }
        let Some((book, preset)) = catalog.convert_next(op)? else {
            continue;
        };
        let name = catalog
            .book_label(book)?
            .map(|(name, ..)| name)
            .unwrap_or_default();
        let message = format!("optimizing {name}");
        catalog.set_op(op, "running", done, total, &message)?;
        // A pause or a cancel is looked for every few seconds, between pages.
        let last_look = std::cell::Cell::new(std::time::Instant::now());
        let interrupted = std::cell::Cell::new(false);
        let stop = || {
            if should_stop() {
                return true;
            }
            if last_look.get().elapsed() >= std::time::Duration::from_secs(2) {
                last_look.set(std::time::Instant::now());
                let c = Accounts::open_read_only(&data.join("accounts.db"))
                    .ok()
                    .flatten()
                    .and_then(|a| a.op(op).ok().flatten())
                    .map(|o| o.control)
                    .unwrap_or_default();
                let closed = !may_run(window, &c, crate::accounts::now());
                if matches!(c.as_str(), "pause" | "cancel") || closed {
                    interrupted.set(true);
                }
            }
            interrupted.get()
        };
        let blobs = BlobStore::new(data);
        let progress = Progress {
            op,
            before: done,
            total,
            message: &message,
        };
        let outcome = convert_book(
            library,
            &blobs,
            catalog,
            (op, preset),
            book,
            &stop,
            &progress,
        )?;
        match outcome {
            Outcome::Stopped if interrupted.get() => return Ok(Step::Did),
            Outcome::Stopped => {
                catalog.set_op(
                    op,
                    "queued",
                    done,
                    total,
                    "stopped with the worker; goes on at its next start",
                )?;
                return Ok(Step::Stopped);
            }
            Outcome::Converted(before, after) => {
                catalog.convert_mark(op, book, "done", Some((before, after)))?;
                let series = catalog.book(book)?.map(|b| b.series_id);
                let path = catalog.book(book)?.map(|b| b.path).unwrap_or_default();
                catalog.journal_add(&crate::journal::Entry {
                    seq: 0,
                    op,
                    action: "convert".into(),
                    book: Some(book),
                    series,
                    from: path.clone(),
                    to: path.clone(),
                    size: Some(after as i64),
                    mtime: None,
                    data: Some(
                        json!({ "preset": preset.as_str(), "before": before, "after": after })
                            .to_string(),
                    ),
                    at: 0,
                })?;
                log::info(
                    "convert: book converted",
                    &[
                        ("path", &path),
                        ("before", &before.to_string()),
                        ("after", &after.to_string()),
                    ],
                );
            }
            Outcome::Left(why) => {
                log::info(
                    "convert: book left as it is",
                    &[("book", &name), ("why", &why)],
                );
                catalog.convert_mark(op, book, &format!("left: {why}"), None)?;
            }
        }
        let (done, total) = catalog.convert_progress(op)?;
        let s = catalog.convert_summary(op)?;
        if s.todo == 0 {
            catalog.set_op(op, "done", done, total, &s.text())?;
            log::info(
                "convert: change done",
                &[("change", &op.to_string()), ("summary", &s.text())],
            );
            // The pages' old copies, and pages that were blobs of their own.
            crate::blobs::free_unused(data, catalog);
        } else {
            catalog.set_op(op, "running", done, total, &message)?;
        }
        return Ok(Step::Did);
    }
    Ok(Step::Nothing)
}

/// Forgets originals kept past the keep time, and frees their bytes.
pub fn expire(data: &Path, catalog: &mut Catalog) {
    let days = Accounts::open_read_only(&data.join("accounts.db"))
        .ok()
        .flatten()
        .map_or(30, |a| kept_days(&a));
    if days <= 0 {
        return;
    }
    match catalog.expire_kept(crate::accounts::now() - days * 86_400) {
        Ok(0) => {}
        Ok(n) => {
            log::info(
                "convert: kept originals freed",
                &[("books", &n.to_string())],
            );
            crate::blobs::free_unused(data, catalog);
        }
        Err(e) => log::error(
            "convert: cannot free kept originals",
            &[("error", &e.to_string())],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets() {
        for p in Preset::ALL {
            assert_eq!(Preset::parse(p.as_str()), Some(p));
        }
        assert_eq!(Preset::parse("fast"), None);
    }

    #[test]
    fn windows() {
        let w = Window::parse("1,6,0").unwrap();
        assert_eq!(w.label(), "01:00–06:00");
        let at = |h: i64, m: i64| 20_000 * 86_400 + h * 3600 + m * 60;
        assert!(!w.is_open(at(0, 59)));
        assert!(w.is_open(at(1, 0)));
        assert!(w.is_open(at(5, 59)));
        assert!(!w.is_open(at(6, 0)));
        // Across midnight, an hour ahead of UTC (a browser says -60).
        let w = Window::parse("22,6,-60").unwrap();
        assert!(w.is_open(at(21, 0)), "22:00 local");
        assert!(!w.is_open(at(20, 59)));
        assert!(w.is_open(at(4, 59)));
        assert!(!w.is_open(at(5, 0)), "06:00 local");
        assert_eq!(Window::parse(&w.store()), Some(w));
        for bad in ["", "1,1,0", "24,2,0", "1,x", "1,2,9999"] {
            assert_eq!(Window::parse(bad), None, "{bad}");
        }
        assert!(may_run(None, "", 0));
        assert!(may_run(
            Some(Window::parse("1,2,0").unwrap()),
            "now",
            at(12, 0)
        ));
        assert!(!may_run(
            Some(Window::parse("1,2,0").unwrap()),
            "",
            at(12, 0)
        ));
    }

    #[test]
    fn summaries() {
        let s = Summary {
            converted: 2,
            left: 1,
            todo: 0,
            before: 3_000_000,
            after: 1_000_000,
        };
        assert_eq!(
            s.text(),
            "2 books converted, 3.0 MB to 1.0 MB; 1 book left as it was"
        );
    }
}
