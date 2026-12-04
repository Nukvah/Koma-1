//! Estimates for Convert pages (M9, wave 4a): a few pages picked across the
//! books asked for are converted for real, by the worker, with each preset;
//! what they came to, scaled to every page the preset would convert, is the
//! estimate. The converted samples are kept a day as blobs, for the page's
//! before-and-after compare.
//!
//! `koma serve` picks the samples ([`samples`]) and asks for those not done
//! yet in accounts.db ([`ask`]); the worker converts them between its other
//! work ([`run`]).

use std::collections::HashMap;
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

/// accounts.db key: the samples asked for, `{"at": …, "pages": [[hash, preset], …]}`.
pub const ASKED: &str = "convert-samples";

/// Pages converted for an estimate, at most, per preset.
pub const SAMPLES: usize = 24;

/// Samples asked for at once, at most.
const MOST_ASKED: usize = 96;

/// How long a request stands: a lease, renewed by the page while it is
/// open (it looks every 1.5 s). Left, the worker stops converting for it
/// within this, once the few pages in hand are done.
const ASK_FOR: i64 = 15;

/// How long a converted sample is kept.
const KEPT_FOR: i64 = 86_400;

/// The page formats a preset converts.
pub fn formats(preset: Preset) -> &'static [&'static str] {
    match preset {
        Preset::Default => &["jpg", "jpeg", "png", "webp", "gif", "bmp"],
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

/// A page picked to estimate a preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub book: i64,
    /// 0-based.
    pub number: i64,
    pub hash: blake3::Hash,
    pub format: String,
    pub length: u64,
}

/// What a sample came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// Its new bytes, `<hash>.<format>`; None: not smaller.
    pub after: Option<(blake3::Hash, String)>,
    pub length: u64,
    pub ms: i64,
}

/// What a preset would do to the books asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Estimate {
    /// The books' bytes now.
    pub before: u64,
    /// About after; None until every sample is done.
    pub after: Option<u64>,
    /// Books with pages the preset converts.
    pub books: i64,
    /// Pages it converts, and their bytes.
    pub pages: i64,
    pub bytes: u64,
    /// About how long, in seconds, once the samples are done.
    pub seconds: Option<i64>,
    pub samples: usize,
    pub done: usize,
}

impl Estimate {
    /// About the bytes saved.
    pub fn saved(&self) -> Option<u64> {
        self.after.map(|a| self.before.saturating_sub(a))
    }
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

    /// Pages a preset converts in a book: how many, and their bytes.
    fn eligible(&self, book: i64, preset: Preset) -> Result<(i64, u64), Error> {
        self.conn.query_row(
            &format!(
                "SELECT count(*), COALESCE(SUM(length), 0) FROM pages
                 WHERE book_id = ?1 AND format IN ({})",
                format_list(preset)
            ),
            [book],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
        )
    }

    /// The pages a preset converts in a book, in order.
    fn eligible_pages(&self, book: i64, preset: Preset) -> Result<Vec<Sample>, Error> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT number, hash, format, length FROM pages
             WHERE book_id = ?1 AND format IN ({}) ORDER BY number",
            format_list(preset)
        ))?;
        stmt.query_map([book], |r| {
            Ok(Sample {
                book,
                number: r.get(0)?,
                hash: crate::catalog::hash_from_row(r, 1)?,
                format: r.get(2)?,
                length: r.get::<_, i64>(3)? as u64,
            })
        })?
        .collect()
    }

    /// What a sample came to, if it was converted.
    pub fn sample_done(&self, hash: &blake3::Hash, preset: Preset) -> Result<Option<Done>, Error> {
        self.conn
            .query_row(
                "SELECT after, format, length, ms FROM convert_samples WHERE hash = ?1 AND preset = ?2",
                params![hash.as_bytes(), preset.as_str()],
                |r| {
                    let after = match (
                        r.get::<_, Option<[u8; 32]>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                    ) {
                        (Some(h), Some(f)) => Some((blake3::Hash::from_bytes(h), f)),
                        _ => None,
                    };
                    Ok(Done {
                        after,
                        length: r.get::<_, i64>(2)? as u64,
                        ms: r.get(3)?,
                    })
                },
            )
            .optional()
    }

    /// Whether `after.<format>` is a converted sample (served for the compare).
    pub fn is_sample(&self, after: &blake3::Hash, format: &str) -> Result<bool, Error> {
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM convert_samples WHERE after = ?1 AND format = ?2)",
            params![after.as_bytes(), format],
            |r| r.get(0),
        )
    }

    fn store_sample(&self, hash: &blake3::Hash, preset: Preset, done: &Done) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO convert_samples (hash, preset, after, format, length, ms, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                hash.as_bytes(),
                preset.as_str(),
                done.after.as_ref().map(|a| a.0.as_bytes().to_vec()),
                done.after.as_ref().map(|a| a.1.clone()),
                done.length as i64,
                done.ms,
                crate::accounts::now()
            ],
        )?;
        Ok(())
    }

    /// Forgets samples converted before `before`; their bytes go with
    /// [`crate::blobs::free_unused`]. Returns how many.
    pub fn expire_samples(&self, before: i64) -> Result<usize, Error> {
        self.conn
            .execute("DELETE FROM convert_samples WHERE at < ?1", [before])
    }
}

/// Up to [`SAMPLES`] pages to estimate `preset` on `books`, spread over them:
/// a few books evenly apart, and pages evenly apart in each. The same books
/// give the same samples.
pub fn samples(c: &Catalog, books: &[i64], preset: Preset) -> Result<Vec<Sample>, Error> {
    let mut with: Vec<i64> = Vec::new();
    for &b in books {
        if c.eligible(b, preset)?.0 > 0 {
            with.push(b);
        }
    }
    if with.is_empty() {
        return Ok(Vec::new());
    }
    let picked: Vec<i64> = spread(&with, SAMPLES.min(with.len()));
    let per_book = SAMPLES.div_ceil(picked.len());
    let mut out = Vec::new();
    for b in picked {
        let pages = c.eligible_pages(b, preset)?;
        out.extend(spread(&pages, per_book.min(pages.len())));
        if out.len() >= SAMPLES {
            break;
        }
    }
    out.truncate(SAMPLES);
    Ok(out)
}

/// `n` items of `all`, evenly apart (the middle of each stretch).
fn spread<T: Clone>(all: &[T], n: usize) -> Vec<T> {
    if n == 0 {
        return Vec::new();
    }
    (0..n)
        .map(|i| all[(2 * i + 1) * all.len() / (2 * n)].clone())
        .collect()
}

/// The estimate of `preset` on `books` (with their bytes now), from the
/// samples done so far.
pub fn estimate(
    c: &Catalog,
    books: &[(i64, u64)],
    preset: Preset,
    samples: &[Sample],
) -> Result<Estimate, Error> {
    let mut e = Estimate {
        before: books.iter().map(|b| b.1).sum(),
        samples: samples.len(),
        ..Estimate::default()
    };
    for &(b, _) in books {
        let (pages, bytes) = c.eligible(b, preset)?;
        if pages > 0 {
            e.books += 1;
            e.pages += pages;
            e.bytes += bytes;
        }
    }
    let (mut was, mut now, mut ms) = (0u64, 0u64, 0i64);
    for s in samples {
        if let Some(d) = c.sample_done(&s.hash, preset)? {
            e.done += 1;
            was += s.length;
            now += d.length.min(s.length);
            ms += d.ms;
        }
    }
    if e.done == e.samples {
        e.after = Some(if was == 0 {
            e.before
        } else {
            let kept = (e.bytes as f64 * now as f64 / was as f64) as u64;
            e.before - e.bytes + kept.min(e.bytes)
        });
        e.seconds = (e.done > 0).then(|| {
            let per_page = ms as f64 / e.done as f64 / 1000.0;
            (per_page * e.pages as f64 / variants::workers().max(1) as f64).ceil() as i64
        });
    }
    Ok(e)
}

/// Asks the worker for the samples not done yet, with the ones asked for
/// before that still stand.
pub fn ask(a: &Accounts, missing: &[(blake3::Hash, Preset)]) -> Result<(), crate::accounts::Error> {
    if missing.is_empty() {
        return Ok(());
    }
    let now = crate::accounts::now();
    let mut pages: Vec<(String, String)> = missing
        .iter()
        .map(|(h, p)| (h.to_hex().to_string(), p.as_str().to_owned()))
        .collect();
    if let Some(v) = a.setting(ASKED)?
        && let Ok(old) = serde_json::from_str::<Value>(&v)
        && old["at"].as_i64().is_some_and(|at| now - at < ASK_FOR)
    {
        for p in old["pages"].as_array().into_iter().flatten() {
            if let (Some(h), Some(preset)) = (p[0].as_str(), p[1].as_str()) {
                let p = (h.to_owned(), preset.to_owned());
                if !pages.contains(&p) {
                    pages.push(p);
                }
            }
        }
    }
    pages.truncate(MOST_ASKED);
    a.set_setting(ASKED, &json!({ "at": now, "pages": pages }).to_string())
}

/// The samples asked for in accounts.db and not done yet.
fn asked(data: &Path, c: &Catalog) -> Vec<(blake3::Hash, Preset)> {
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
    v["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let hash = blake3::Hash::from_hex(p[0].as_str()?).ok()?;
            let preset = Preset::parse(p[1].as_str()?)?;
            Some((hash, preset))
        })
        .filter(|(h, p)| c.sample_done(h, *p).ok().flatten().is_none())
        .collect()
}

/// Converts the samples asked for, a few at a time in parallel. Returns
/// whether it did any.
pub fn run(library: &Path, data: &Path, catalog: &Catalog) -> bool {
    let mut todo = asked(data, catalog);
    // A few at a time, so that a stop, or the worker's next look at the
    // queue, waits seconds at most; the rest go at the next tick.
    todo.truncate(variants::workers().max(1) * 2);
    if todo.is_empty() {
        return false;
    }
    let blobs = BlobStore::new(data);
    let limits = Limits::default();
    let places: Vec<_> = todo
        .into_iter()
        .filter_map(|(h, p)| Some((h, p, catalog.page_by_hash(&h).ok()??)))
        .collect();
    if places.is_empty() {
        return false;
    }
    let threads = variants::workers().clamp(1, places.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let made = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((hash, preset, place)) = places.get(i) else {
                        return;
                    };
                    let started = Instant::now();
                    let result = (|| -> std::io::Result<Done> {
                        let bytes = variants::read_page(library, &blobs, hash, place)?;
                        let converted =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                crate::convert::convert_page(
                                    &bytes,
                                    &place.format,
                                    *preset,
                                    &limits,
                                )
                            }));
                        let ms = started.elapsed().as_millis() as i64;
                        Ok(match converted {
                            Ok(Ok(Some((new, ext)))) => Done {
                                after: Some((blobs.put(&new, ext)?, ext.to_owned())),
                                length: new.len() as u64,
                                ms,
                            },
                            _ => Done {
                                after: None,
                                length: bytes.len() as u64,
                                ms,
                            },
                        })
                    })();
                    if let Ok(mut m) = made.lock() {
                        m.push((*hash, *preset, result));
                    }
                }
            });
        }
    });
    let made = made.into_inner().unwrap_or_default();
    let mut stored = 0;
    for (hash, preset, result) in made {
        // A page that cannot be read counts as not getting smaller: it is
        // not asked for again.
        let done = result.unwrap_or_else(|e| {
            log::error(
                "estimate: sample unreadable",
                &[("page", hash.to_hex().as_str()), ("error", &e.to_string())],
            );
            let length = places
                .iter()
                .find(|p| p.0 == hash)
                .map_or(0, |p| p.2.length);
            Done {
                after: None,
                length,
                ms: 0,
            }
        });
        match catalog.store_sample(&hash, preset, &done) {
            Ok(()) => stored += 1,
            Err(e) => log::error(
                "estimate: sample not stored",
                &[("page", hash.to_hex().as_str()), ("error", &e.to_string())],
            ),
        }
    }
    log::info(
        "estimate: samples converted",
        &[("pages", &stored.to_string())],
    );
    stored > 0
}

/// Forgets samples older than a day, and frees their bytes.
pub fn expire(data: &Path, catalog: &Catalog) {
    if let Ok(n) = catalog.expire_samples(crate::accounts::now() - KEPT_FOR)
        && n > 0
    {
        crate::blobs::free_unused(data, catalog);
    }
}

/// The estimate of each preset, and the samples of each, for `books`.
pub fn all(
    c: &Catalog,
    books: &[(i64, u64)],
) -> Result<HashMap<&'static str, (Estimate, Vec<Sample>)>, Error> {
    let ids: Vec<i64> = books.iter().map(|b| b.0).collect();
    let mut out = HashMap::new();
    for preset in Preset::ALL {
        let s = samples(c, &ids, preset)?;
        let e = estimate(c, books, preset, &s)?;
        out.insert(preset.as_str(), (e, s));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_takes_the_middles() {
        let all: Vec<i32> = (0..10).collect();
        assert_eq!(spread(&all, 2), [2, 7]);
        assert_eq!(spread(&all, 5), [1, 3, 5, 7, 9]);
        assert_eq!(spread(&all, 10), all);
        assert_eq!(spread(&all, 0), Vec::<i32>::new());
        assert_eq!(spread(&[7], 1), [7]);
    }
}
