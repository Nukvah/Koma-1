//! Convert pages' numbers and preview (M9; was sample estimates): what the
//! books' pages weigh now, in bits per pixel, and the part of a page in
//! view encoded as a preset would encode it, shown at 1:1 beside the page.
//!
//! Bits per pixel (bpp) is a page's bytes over its pixels: read from the
//! catalogue, nothing converted. The heavier a page for its pixels, the
//! more a preset has to take off it, so the books and pages are ranked by
//! it.
//!
//! The preview is made by the worker, never by `koma serve`: the page asks
//! for a part of a page in accounts.db ([`ask`]), a lease it renews as it
//! looks; the worker encodes the parts asked for between its other work
//! ([`run`]) and keeps the last few in the catalogue, where `koma serve`
//! reads them.

use std::path::Path;
use std::time::Instant;

use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::accounts::Accounts;
use crate::blobs::BlobStore;
use crate::catalog::{Catalog, Error};
use crate::convert::Preset;
use crate::log;
use crate::variants::{self, Limits};

/// accounts.db key: the parts asked for,
/// `{"at": …, "parts": [[hash, preset, x, y, w, h], …]}`.
pub const ASKED: &str = "convert-previews";

/// Parts asked for at once, at most (pages open at once).
const MOST_ASKED: usize = 8;

/// How long an ask stands: a lease, renewed by the page while it waits
/// (it looks every few tenths of a second). Left, the worker drops it.
const ASK_FOR: i64 = 15;

/// Parts kept in the catalogue, the latest.
const KEPT: i64 = 64;

/// The largest side of a part: a 1:1 view on a QHD screen at 2×.
pub const MOST_SIDE: u32 = 2048;

/// The fewest pixels of a page to preview: smaller ones (a logo, a
/// credits strip) weigh a lot for their pixels and show little.
pub const LEAST_PIXELS: i64 = 250_000;

/// The page formats a preset converts.
pub fn formats(preset: Preset) -> &'static [&'static str] {
    match preset {
        Preset::Default => &["jpg", "jpeg", "png", "webp", "gif", "bmp", "heic"],
        Preset::Lossless => &["png", "bmp"],
    }
}

fn format_list(preset: Preset) -> String {
    formats(preset)
        .iter()
        .map(|f| format!("'{f}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Bits per pixel of `bytes` over `pixels`.
pub fn bpp(bytes: u64, pixels: u64) -> f64 {
    if pixels == 0 {
        0.0
    } else {
        bytes as f64 * 8.0 / pixels as f64
    }
}

/// A part of a page to preview: `w` by `h` from `x`, `y`, as shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub hash: blake3::Hash,
    pub preset: Preset,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Part {
    fn to_json(self) -> Value {
        json!([
            self.hash.to_hex().as_str(),
            self.preset.as_str(),
            self.x,
            self.y,
            self.w,
            self.h
        ])
    }

    fn from_json(v: &Value) -> Option<Part> {
        let n = |i: usize| v[i].as_u64().and_then(|n| u32::try_from(n).ok());
        Some(Part {
            hash: blake3::Hash::from_hex(v[0].as_str()?).ok()?,
            preset: Preset::parse(v[1].as_str()?)?,
            x: n(2)?,
            y: n(3)?,
            w: n(4)?.clamp(1, MOST_SIDE),
            h: n(5)?.clamp(1, MOST_SIDE),
        })
    }
}

/// What a part came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    /// Its format (`avif`, `webp`); `None`: the preset leaves the page as
    /// it is, or it could not be read.
    pub format: Option<String>,
    pub length: u64,
    pub ms: i64,
}

/// A book's pages, weighed.
#[derive(Clone, Debug, PartialEq)]
pub struct BookWeight {
    pub id: i64,
    /// Bytes and pixels of its pages whose size is known.
    pub bytes: u64,
    pub pixels: u64,
    pub pages: i64,
}

impl BookWeight {
    pub fn bpp(&self) -> f64 {
        bpp(self.bytes, self.pixels)
    }
}

/// A page to preview.
#[derive(Clone, Debug, PartialEq)]
pub struct HeavyPage {
    pub book: i64,
    /// 0-based.
    pub number: i64,
    pub hash: blake3::Hash,
    pub format: String,
    pub length: u64,
    pub width: u32,
    pub height: u32,
}

impl HeavyPage {
    pub fn bpp(&self) -> f64 {
        bpp(self.length, u64::from(self.width) * u64::from(self.height))
    }
}

/// `books` as a JSON array, for `json_each`.
fn ids(books: &[i64]) -> String {
    json!(books).to_string()
}

impl Catalog {
    /// The collection a series is in (`''`: none).
    pub fn series_collection(&self, series: i64) -> Result<Option<String>, Error> {
        self.conn
            .query_row(
                "SELECT collection FROM series WHERE id = ?1",
                [series],
                |r| r.get(0),
            )
            .optional()
    }

    /// Each book's pages weighed: those whose size is known.
    pub fn book_weights(&self, books: &[i64]) -> Result<Vec<BookWeight>, Error> {
        // Animated pages are left out: one frame's pixels for every
        // frame's bytes.
        let mut stmt = self.conn.prepare(&format!(
            "SELECT b.value, COALESCE(SUM(p.length), 0),
                    COALESCE(SUM(CAST(p.width AS INTEGER) * p.height), 0), count(p.hash)
             FROM json_each(?1) b
             LEFT JOIN pages p ON p.book_id = b.value AND p.width > 0 AND p.height > 0
                AND NOT {}
             GROUP BY b.value",
            crate::motion::moving("p")
        ))?;
        stmt.query_map([ids(books)], |r| {
            Ok(BookWeight {
                id: r.get(0)?,
                bytes: r.get::<_, i64>(1)? as u64,
                pixels: r.get::<_, i64>(2)? as u64,
                pages: r.get(3)?,
            })
        })?
        .collect()
    }

    /// Pages a preset converts in `books`: how many, their bytes, and their
    /// pixels (of those whose size is known).
    pub fn preset_pages(&self, books: &[i64], preset: Preset) -> Result<(i64, u64, u64), Error> {
        self.conn.query_row(
            &format!(
                "SELECT count(*), COALESCE(SUM(length), 0),
                        COALESCE(SUM(CASE WHEN width > 0 AND height > 0
                                     THEN CAST(width AS INTEGER) * height END), 0)
                 FROM pages WHERE book_id IN (SELECT value FROM json_each(?1))
                   AND format IN ({}) AND NOT {}",
                format_list(preset),
                crate::motion::moving("pages")
            ),
            [ids(books)],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                ))
            },
        )
    }

    /// The `n` pages of `books` a preset converts with the most bits per
    /// pixel, the heaviest first; pages of at least [`LEAST_PIXELS`].
    pub fn heaviest_pages(
        &self,
        books: &[i64],
        preset: Preset,
        n: usize,
    ) -> Result<Vec<HeavyPage>, Error> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT book_id, number, hash, format, length, width, height FROM pages
             WHERE book_id IN (SELECT value FROM json_each(?1))
               AND format IN ({}) AND CAST(width AS INTEGER) * height >= ?3 AND NOT {}
             ORDER BY CAST(length AS REAL) / (CAST(width AS REAL) * height) DESC, book_id, number
             LIMIT ?2",
            format_list(preset),
            crate::motion::moving("pages")
        ))?;
        stmt.query_map(params![ids(books), n as i64, LEAST_PIXELS], |r| {
            Ok(HeavyPage {
                book: r.get(0)?,
                number: r.get(1)?,
                hash: crate::catalog::hash_from_row(r, 2)?,
                format: r.get(3)?,
                length: r.get::<_, i64>(4)? as u64,
                width: r.get(5)?,
                height: r.get(6)?,
            })
        })?
        .collect()
    }

    /// A page of `books` by its hash, if it is one.
    pub fn page_of(&self, books: &[i64], hash: &blake3::Hash) -> Result<Option<HeavyPage>, Error> {
        self.conn
            .query_row(
                "SELECT book_id, number, format, length, width, height FROM pages
                 WHERE hash = ?2 AND book_id IN (SELECT value FROM json_each(?1))
                   AND width > 0 AND height > 0 LIMIT 1",
                params![ids(books), hash.as_bytes()],
                |r| {
                    Ok(HeavyPage {
                        book: r.get(0)?,
                        number: r.get(1)?,
                        hash: *hash,
                        format: r.get(2)?,
                        length: r.get::<_, i64>(3)? as u64,
                        width: r.get(4)?,
                        height: r.get(5)?,
                    })
                },
            )
            .optional()
    }

    /// What a part came to, if it was made.
    pub fn preview_made(&self, p: &Part) -> Result<Option<Made>, Error> {
        self.conn
            .query_row(
                "SELECT format, length, ms FROM convert_previews
                 WHERE hash = ?1 AND preset = ?2 AND x = ?3 AND y = ?4 AND w = ?5 AND h = ?6",
                params![p.hash.as_bytes(), p.preset.as_str(), p.x, p.y, p.w, p.h],
                |r| {
                    Ok(Made {
                        format: r.get(0)?,
                        length: r.get::<_, i64>(1)? as u64,
                        ms: r.get(2)?,
                    })
                },
            )
            .optional()
    }

    /// A part's bytes and format, if it was made and encoded.
    pub fn preview_bytes(&self, p: &Part) -> Result<Option<(Vec<u8>, String)>, Error> {
        self.conn
            .query_row(
                "SELECT bytes, format FROM convert_previews
                 WHERE hash = ?1 AND preset = ?2 AND x = ?3 AND y = ?4 AND w = ?5 AND h = ?6
                   AND bytes IS NOT NULL",
                params![p.hash.as_bytes(), p.preset.as_str(), p.x, p.y, p.w, p.h],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
    }

    /// Keeps what a part came to, and the latest [`KEPT`] parts only.
    fn store_preview(
        &self,
        p: &Part,
        made: Option<&(Vec<u8>, &'static str)>,
        ms: i64,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO convert_previews (hash, preset, x, y, w, h, bytes, format, length, ms, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                p.hash.as_bytes(),
                p.preset.as_str(),
                p.x,
                p.y,
                p.w,
                p.h,
                made.map(|m| m.0.as_slice()),
                made.map(|m| m.1),
                made.map_or(0, |m| m.0.len() as i64),
                ms,
                crate::accounts::now()
            ],
        )?;
        self.conn.execute(
            "DELETE FROM convert_previews WHERE rowid NOT IN
               (SELECT rowid FROM convert_previews ORDER BY at DESC, rowid DESC LIMIT ?1)",
            [KEPT],
        )?;
        Ok(())
    }
}

/// Asks the worker for a part, with the asks that still stand.
pub fn ask(a: &Accounts, part: Part) -> Result<(), crate::accounts::Error> {
    let now = crate::accounts::now();
    let mut parts = vec![part.to_json()];
    if let Some(v) = a.setting(ASKED)?
        && let Ok(old) = serde_json::from_str::<Value>(&v)
        && old["at"].as_i64().is_some_and(|at| now - at < ASK_FOR)
    {
        for p in old["parts"].as_array().into_iter().flatten() {
            if !parts.contains(p) {
                parts.push(p.clone());
            }
        }
    }
    parts.truncate(MOST_ASKED);
    a.set_setting(ASKED, &json!({ "at": now, "parts": parts }).to_string())
}

/// The parts asked for that stand and are not made yet.
fn asked(data: &Path, c: &Catalog) -> Vec<Part> {
    let Ok(Some(a)) = Accounts::open_read_only(&data.join("accounts.db")) else {
        return Vec::new();
    };
    let Ok(Some(v)) = a.setting(ASKED) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&v) else {
        return Vec::new();
    };
    if v["at"]
        .as_i64()
        .is_none_or(|at| crate::accounts::now() - at >= ASK_FOR)
    {
        return Vec::new();
    }
    v["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Part::from_json)
        .filter(|p| c.preview_made(p).ok().flatten().is_none())
        .collect()
}

/// Makes the parts asked for, the newest first, a few at a time in
/// parallel. Returns whether it made any.
pub fn run(library: &Path, data: &Path, catalog: &Catalog) -> bool {
    let mut todo = asked(data, catalog);
    todo.truncate(variants::workers().max(1));
    if todo.is_empty() {
        return false;
    }
    let blobs = BlobStore::new(data);
    let limits = Limits::default();
    let made = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for part in &todo {
            let (blobs, limits, made) = (&blobs, &limits, &made);
            let place = catalog.page_by_hash(&part.hash).ok().flatten();
            scope.spawn(move || {
                let started = Instant::now();
                let result = place
                    .ok_or_else(|| "the page is gone".to_owned())
                    .and_then(|place| {
                        let bytes = variants::read_page(library, blobs, &part.hash, &place)
                            .map_err(|e| e.to_string())?;
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            crate::convert::preview_part(
                                &bytes,
                                &place.format,
                                part.preset,
                                limits,
                                (part.x, part.y, part.w, part.h),
                            )
                        }))
                        .map_err(|_| "the encoder failed".to_owned())?
                        .map_err(|e| e.to_string())
                    });
                let ms = started.elapsed().as_millis() as i64;
                if let Ok(mut m) = made.lock() {
                    m.push((*part, result, ms));
                }
            });
        }
    });
    let mut stored = 0;
    for (part, result, ms) in made.into_inner().unwrap_or_default() {
        // A page that cannot be read is kept as not converted: not asked
        // for again.
        let out = result.unwrap_or_else(|e| {
            log::error(
                "preview: page unreadable",
                &[("page", part.hash.to_hex().as_str()), ("error", &e)],
            );
            None
        });
        match catalog.store_preview(&part, out.as_ref(), ms) {
            Ok(()) => stored += 1,
            Err(e) => log::error(
                "preview: not stored",
                &[
                    ("page", part.hash.to_hex().as_str()),
                    ("error", &e.to_string()),
                ],
            ),
        }
    }
    stored > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_per_pixel() {
        assert_eq!(bpp(1_000, 8_000), 1.0);
        assert_eq!(bpp(5, 0), 0.0);
    }

    #[test]
    fn a_part_reads_back_from_its_ask() {
        let p = Part {
            hash: blake3::hash(b"page"),
            preset: Preset::Default,
            x: 8,
            y: 16,
            w: 640,
            h: 480,
        };
        assert_eq!(Part::from_json(&p.to_json()), Some(p));
        // Too large a side is cut to the largest.
        let big = json!([p.hash.to_hex().as_str(), "default", 0, 0, 99_999, 1]);
        assert_eq!(Part::from_json(&big).map(|p| p.w), Some(MOST_SIDE));
        assert_eq!(Part::from_json(&json!(["x", "default", 0, 0, 1, 1])), None);
    }
}
