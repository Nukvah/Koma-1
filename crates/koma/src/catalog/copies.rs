//! What the catalogue keeps of page copies (crate::copies): the copies
//! made, by page content, and what each page was made for.

use rusqlite::{OptionalExtension, params};

use super::{
    Catalog, CopyStatus, Error, PageLocation, UNSUPPORTED, hash_from_row, original_from_row,
};
use crate::copies::{Kind, Screen};

/// A copy of a book's page: `(page number, kind, width, height, version
/// made with)`.
pub type BookCopy = (i64, Kind, u32, u32, i64);

/// Schema 27: page copies. Their bytes are blobs named
/// `<hash>.<kind>.<width>.c<version>.<format>` (`blobs::copy_suffix`;
/// formats by kind and version: `copies::formats`); a copy's length is
/// that of all its files.
pub(super) const COPIES: &str = "CREATE TABLE IF NOT EXISTS copies (
    hash      BLOB NOT NULL,          -- the page's
    kind      TEXT NOT NULL,          -- copies::Kind: cover, thumb, screen
    width     INTEGER NOT NULL,
    height    INTEGER NOT NULL,
    length    INTEGER NOT NULL,
    PRIMARY KEY (hash, kind)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS copy_pages (
    hash      BLOB PRIMARY KEY,       -- a page whose copies are made (maybe none)
    version   INTEGER NOT NULL,       -- copies::VERSION they were made with
    error     TEXT,                   -- why it has none, if it could not be decoded
    screen    INTEGER NOT NULL,       -- the screen edge made for (copies::Screen::edge)
    cover     INTEGER NOT NULL        -- 1: made as a book's cover too
) WITHOUT ROWID;
-- Copies of the chain before schema 27 (crate::variants): their files,
-- <hash>.<width>.v<version>.<format>, removed by the worker in the
-- background, each once its page has its new copies.
CREATE TABLE IF NOT EXISTS old_copies (
    hash      BLOB NOT NULL,
    width     INTEGER NOT NULL,
    version   INTEGER NOT NULL,
    format    TEXT NOT NULL,
    length    INTEGER,                -- its bytes (NULL: listed by schema 27, which kept none)
    PRIMARY KEY (hash, width, format)
) WITHOUT ROWID;";

/// Schema 26 to 27 (page copies, originals first): the old copies listed
/// for removal and their tables dropped; libraries get their screen copy
/// setting. Every page gets its new copies on the worker's next pass.
pub(super) const MIGRATE_26_TO_27: &str =
    "INSERT OR IGNORE INTO old_copies (hash, width, version, format, length)
  SELECT v.hash, v.width, p.version, v.format, v.length FROM variants v
  JOIN variant_pages p ON p.hash = v.hash;
DROP TABLE variants;
DROP TABLE variant_pages;
DELETE FROM variant_failures;";

/// Schema 27 to 28: the old copies' lengths, for the Storage page. Those
/// listed by 27 have none.
pub(super) const MIGRATE_27_TO_28: &str = "ALTER TABLE old_copies ADD COLUMN length INTEGER;";

// Schema 28 to 29 and 29 to 30 forgot the Default preset's estimate
// samples (made with rav1e, then before 10-bit `tune=iq`); schema 31 drops
// the samples' table, so those steps are left out.

/// Libraries' screen copy setting, for a new catalogue and an old one.
pub(super) const LIBRARY_SCREEN: &str =
    "ALTER TABLE libraries ADD COLUMN screen INTEGER NOT NULL DEFAULT 2560;";

/// The screen edge a page (`pages.hash`) is wanted at: the largest of the
/// libraries with a present book that has it; NULL for a page in none.
const WANTED_SCREEN: &str = "(SELECT MAX(COALESCE(ls.screen, 2560))
     FROM pages wp JOIN books wb ON wb.id = wp.book_id AND wb.gone IS NULL
     JOIN series ws ON ws.id = wb.series_id
     LEFT JOIN libraries ls ON ls.folder = ws.library
     WHERE wp.hash = pages.hash)";

/// Whether a page (`pages.hash`) is a present book's cover.
const IS_COVER: &str = "EXISTS (SELECT 1 FROM pages cp
     JOIN books cb ON cb.id = cp.book_id AND cb.gone IS NULL
     WHERE cp.hash = pages.hash
       AND cp.number = CASE WHEN cb.cover_page < cb.page_count THEN cb.cover_page ELSE 0 END)";

/// A page of a present book whose copies need making: none made with
/// version ?1, or (made without an error) for another screen edge than
/// wanted now, or not as a cover when it is one now.
fn needing(screen_changed: bool) -> String {
    let screen = if screen_changed {
        format!(" OR c.screen <> COALESCE({WANTED_SCREEN}, 2560)")
    } else {
        String::new()
    };
    format!(
        "FROM books JOIN pages ON pages.book_id = books.id
         LEFT JOIN copy_pages c ON c.hash = pages.hash
         WHERE books.gone IS NULL
           AND (c.hash IS NULL OR c.version <> ?1
                OR (c.error IS NULL AND ((c.cover = 0 AND {IS_COVER}){screen})))"
    )
}

/// A video of a present book with no thumbnail made with version ?1
/// (video thumbnails, docs/video-thumbnails.md): its copies are kept by
/// its hash like a page's.
/// H.264 and HEVC videos, then VP8, VP9 and fragmented MP4 ones, were left as
/// unsupported until their decoders came in: their thumbnails are tried
/// again, by the error they were left with
/// ([`crate::video_frame::UNSUPPORTED`] is worded otherwise). So are H.264
/// videos in 4:4:4, which failed until 1.0.1 with words no decoder of now has.
const VIDEOS_NEEDING: &str = "FROM books JOIN videos ON videos.book_id = books.id
     LEFT JOIN copy_pages c ON c.hash = videos.hash
     WHERE books.gone IS NULL AND (c.hash IS NULL OR c.version <> ?1
           OR c.error IN ('no copies for H.264 video pages', 'no copies for HEVC video pages',
                       'no copies for this kind of video pages')
           OR c.error LIKE '%is not supported (4:4:4)')";

/// A copy of the chain before schema 27 (`old_copies`), named
/// `<hash>.<width>.v<version>.<format>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldCopy {
    pub hash: blake3::Hash,
    pub width: u32,
    pub version: i64,
    pub format: String,
}

/// A page whose copies are to be made: where it is, its size if known, what
/// it is wanted for, and what it was made for.
#[derive(Clone, Debug)]
pub struct CopyTask {
    pub hash: blake3::Hash,
    pub place: PageLocation,
    pub size: Option<(u32, u32)>,
    pub screen: Screen,
    pub cover: bool,
    /// The screen edge and cover it was made for, with this version and
    /// without an error, if it was.
    pub made: Option<(Screen, bool)>,
    /// A video of a photo set, not a page: its thumbnail is made from its
    /// first key frame.
    pub video: bool,
}

impl Catalog {
    /// Whether any library's screen setting, or any page's copies, is other
    /// than the default: if not, no page can want another screen edge.
    fn screen_changed(&self) -> Result<bool, Error> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM libraries WHERE screen <> 2560)
                 OR EXISTS (SELECT 1 FROM copy_pages WHERE screen <> 2560)",
            [],
            |r| r.get(0),
        )
    }

    /// Queues a copies job for every present book with a page whose copies
    /// need making (see [`CopyTask`]). Returns how many were queued.
    pub fn queue_copies(&self, version: i64) -> Result<usize, Error> {
        let changed = self.screen_changed()?;
        let pages = self.conn.execute(
            &format!(
                "INSERT INTO jobs (kind, path)
                 SELECT 'variants', books.path {}
                 GROUP BY books.id ORDER BY books.id
                 ON CONFLICT (kind, path) DO NOTHING",
                needing(changed)
            ),
            [version],
        )?;
        let videos = self.conn.execute(
            &format!(
                "INSERT INTO jobs (kind, path)
                 SELECT 'variants', books.path {VIDEOS_NEEDING}
                 GROUP BY books.id ORDER BY books.id
                 ON CONFLICT (kind, path) DO NOTHING"
            ),
            [version],
        )?;
        Ok(pages + videos)
    }

    /// The pages of the present book at `path` whose copies need making,
    /// each content once: its cover first (the slowest to make, with its
    /// AVIF cover copy), then in reading order; then its videos lacking a
    /// thumbnail, in order.
    pub fn pages_needing_copies(&self, path: &str, version: i64) -> Result<Vec<CopyTask>, Error> {
        let changed = self.screen_changed()?;
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT pages.hash, COALESCE(pages.file, books.path), pages.format, pages.length,
                    pages.offset, books.original, books.original_ext, MIN(pages.number) AS first,
                    pages.width, pages.height, COALESCE({WANTED_SCREEN}, 2560), {IS_COVER},
                    c.version = ?1 AND c.error IS NULL, c.screen, c.cover
             {} AND books.path = ?2 GROUP BY pages.hash ORDER BY {IS_COVER} DESC, first",
            needing(changed)
        ))?;
        let rows = stmt.query_map(params![version, path], |r| {
            let made = r.get::<_, Option<bool>>(12)?.unwrap_or(false);
            Ok(CopyTask {
                hash: hash_from_row(r, 0)?,
                place: PageLocation {
                    book_path: r.get(1)?,
                    format: r.get(2)?,
                    length: r.get::<_, i64>(3)? as u64,
                    offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                    original: original_from_row(r, 5)?,
                },
                size: match (r.get::<_, Option<u32>>(8)?, r.get::<_, Option<u32>>(9)?) {
                    (Some(w), Some(h)) => Some((w, h)),
                    _ => None,
                },
                screen: Screen::from_edge(r.get(10)?).unwrap_or_default(),
                cover: r.get(11)?,
                made: if made {
                    Some((
                        Screen::from_edge(r.get(13)?).unwrap_or_default(),
                        r.get(14)?,
                    ))
                } else {
                    None
                },
                video: false,
            })
        })?;
        let mut tasks = rows.collect::<Result<Vec<_>, _>>()?;
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT videos.hash, COALESCE(videos.file, books.path), videos.format, videos.length,
                    videos.offset, books.original, books.original_ext, videos.width, videos.height
             {VIDEOS_NEEDING} AND books.path = ?2
             GROUP BY videos.hash ORDER BY MIN(videos.number)"
        ))?;
        let rows = stmt.query_map(params![version, path], |r| {
            Ok(CopyTask {
                hash: hash_from_row(r, 0)?,
                place: PageLocation {
                    book_path: r.get(1)?,
                    format: r.get(2)?,
                    length: r.get::<_, i64>(3)? as u64,
                    offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                    original: original_from_row(r, 5)?,
                },
                size: match (r.get::<_, Option<u32>>(7)?, r.get::<_, Option<u32>>(8)?) {
                    (Some(w), Some(h)) => Some((w, h)),
                    _ => None,
                },
                screen: Screen::default(),
                cover: false,
                made: None,
                video: true,
            })
        })?;
        for task in rows {
            tasks.push(task?);
        }
        Ok(tasks)
    }

    /// A page's copies, as `(kind, width, height)`.
    pub fn copies_of(&self, hash: &blake3::Hash) -> Result<Vec<(Kind, u32, u32)>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT kind, width, height FROM copies WHERE hash = ?1")?;
        let rows = stmt.query_map([hash.as_bytes()], |r| {
            Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, w, h) = row?;
            if let Some(k) = Kind::parse(&kind) {
                out.push((k, w, h));
            }
        }
        Ok(out)
    }

    /// The version a page's copies were made with, if they were.
    pub fn copies_version(&self, hash: &blake3::Hash) -> Result<Option<i64>, Error> {
        self.conn
            .prepare_cached("SELECT version FROM copy_pages WHERE hash = ?1")?
            .query_row([hash.as_bytes()], |r| r.get(0))
            .optional()
    }

    /// Records a page's copies (`(kind, width, height, length)`; their
    /// blobs already written), made with `version` for `screen` and, if
    /// `cover`, as a cover, replacing any it had. `error` says why a page
    /// has none: then `copies` is empty and any it had are kept (they are
    /// still of this page). A failure is counted, to be tried again later
    /// ([`Catalog::retry_failed_pages`]); a format not decoded is not.
    pub fn store_copies(
        &mut self,
        hash: &blake3::Hash,
        version: i64,
        (screen, cover): (Screen, bool),
        copies: &[(Kind, u32, u32, u64)],
        error: Option<&str>,
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        if error.is_none() {
            tx.execute("DELETE FROM copies WHERE hash = ?1", [hash.as_bytes()])?;
        }
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO copies (hash, kind, width, height, length)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for &(kind, width, height, length) in copies {
                insert.execute(params![
                    hash.as_bytes(),
                    kind.name(),
                    width,
                    height,
                    length as i64
                ])?;
            }
        }
        tx.execute(
            "INSERT INTO copy_pages (hash, version, error, screen, cover)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (hash) DO UPDATE SET version = excluded.version, error = excluded.error,
                                              screen = excluded.screen, cover = excluded.cover",
            params![hash.as_bytes(), version, error, screen.edge(), cover],
        )?;
        match error {
            Some(e) if !e.starts_with(UNSUPPORTED) => tx.execute(
                "INSERT INTO variant_failures (hash, tries, at) VALUES (?1, 1, ?2)
                 ON CONFLICT (hash) DO UPDATE SET tries = tries + 1, at = ?2",
                params![hash.as_bytes(), crate::accounts::now()],
            )?,
            _ => tx.execute(
                "DELETE FROM variant_failures WHERE hash = ?1",
                [hash.as_bytes()],
            )?,
        };
        tx.commit()
    }

    /// Records that a page's copies, unchanged, stand for `screen` now: a
    /// setting changed that changes nothing for it.
    pub fn set_copies_screen(&self, hash: &blake3::Hash, screen: Screen) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE copy_pages SET screen = ?2 WHERE hash = ?1",
            params![hash.as_bytes(), screen.edge()],
        )?;
        Ok(())
    }

    /// Forgets the failures of pages whose copies are to be tried again,
    /// so the next look for pages needing copies takes them: each failure
    /// after 1, 2, 4 and 8 days, then no more; failures from before they
    /// were counted at once; every failure if `all` (the admin asked). Not
    /// pages of a format Koma-1 does not decode. Returns how many.
    pub fn retry_failed_pages(&self, now: i64, all: bool) -> Result<usize, Error> {
        self.conn.execute(
            &format!(
                "DELETE FROM copy_pages WHERE error IS NOT NULL AND error NOT LIKE '{UNSUPPORTED}%'
                   AND (?2 OR hash NOT IN (SELECT hash FROM variant_failures)
                        OR hash IN (SELECT hash FROM variant_failures
                                    WHERE tries < 5 AND at + 86400 * (1 << (tries - 1)) <= ?1))"
            ),
            params![now, all],
        )
    }

    /// Where the page copies of present books stand ([`CopyStatus`]).
    /// `narrow`: pages that need none (no bigger than a thumbnail).
    pub fn copy_status(&self, version: i64) -> Result<CopyStatus, Error> {
        let (tw, th) = crate::copies::THUMB_BOX;
        let (pages, made, waiting, failed, unsupported, narrow) = self.conn.query_row(
            &format!(
                "SELECT count(*), COALESCE(SUM(c.hash IS NOT NULL AND c.error IS NULL), 0),
                   COALESCE(SUM(c.hash IS NULL AND NOT (p.width <= ?2 OR p.height <= ?3)), 0),
                   COALESCE(SUM(c.error IS NOT NULL AND c.error NOT LIKE '{UNSUPPORTED}%'), 0),
                   COALESCE(SUM(c.error LIKE '{UNSUPPORTED}%'), 0),
                   COALESCE(SUM(c.hash IS NULL AND (p.width <= ?2 OR p.height <= ?3)), 0)
                 FROM (SELECT DISTINCT pages.hash, pages.width, pages.height FROM pages
                       JOIN books ON books.id = pages.book_id WHERE books.gone IS NULL) p
                 LEFT JOIN copy_pages c ON c.hash = p.hash AND c.version = ?1"
            ),
            params![version, tw, th],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT c.error, count(*) FROM copy_pages c
             WHERE c.error IS NOT NULL AND c.version = ?1 AND c.hash IN
               (SELECT pages.hash FROM pages JOIN books ON books.id = pages.book_id
                WHERE books.gone IS NULL)
             GROUP BY c.error ORDER BY count(*) DESC LIMIT 8",
        )?;
        let reasons = stmt
            .query_map([version], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(CopyStatus {
            pages,
            made,
            waiting,
            failed,
            unsupported,
            narrow,
            reasons,
        })
    }

    /// How many page contents have their copies made with `version`.
    pub fn copy_page_count(&self, version: i64) -> Result<i64, Error> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM copy_pages WHERE version = ?1",
            [version],
            |r| r.get(0),
        )
    }

    /// The copies of every page of a book, as `(page number, kind, width,
    /// height, version made with)`, by page: a page keeps serving those of
    /// an older version until it is made again.
    pub fn book_copies(&self, book_id: i64) -> Result<Vec<BookCopy>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT pages.number, copies.kind, copies.width, copies.height, cp.version FROM pages
             JOIN copies ON copies.hash = pages.hash
             JOIN copy_pages cp ON cp.hash = pages.hash
             WHERE pages.book_id = ?1
             ORDER BY pages.number",
        )?;
        let rows = stmt.query_map(params![book_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (n, kind, w, h, v) = row?;
            if let Some(k) = Kind::parse(&kind) {
                out.push((n, k, w, h, v));
            }
        }
        Ok(out)
    }

    /// Whether a page or a video of a present book has this copy, made with
    /// `version`.
    pub fn has_copy(
        &self,
        hash: &blake3::Hash,
        kind: Kind,
        width: u32,
        version: i64,
    ) -> Result<bool, Error> {
        self.conn
            .prepare_cached(
                "SELECT 1 FROM copies
                 JOIN copy_pages c ON c.hash = copies.hash AND c.version = ?4
                 WHERE copies.hash = ?1 AND copies.kind = ?2 AND copies.width = ?3
                   AND (EXISTS (SELECT 1 FROM pages JOIN books ON books.id = pages.book_id
                                WHERE pages.hash = ?1 AND books.gone IS NULL)
                        OR EXISTS (SELECT 1 FROM videos JOIN books ON books.id = videos.book_id
                                   WHERE videos.hash = ?1 AND books.gone IS NULL))",
            )?
            .query_row(
                params![hash.as_bytes(), kind.name(), width, version],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
    }

    /// Whether a page of a present book has this copy of the chain before
    /// schema 27, not removed yet.
    pub fn has_old_copy(
        &self,
        hash: &blake3::Hash,
        width: u32,
        version: i64,
        format: &str,
    ) -> Result<bool, Error> {
        self.conn
            .prepare_cached(
                "SELECT 1 FROM old_copies
                 WHERE hash = ?1 AND width = ?2 AND version = ?3 AND format = ?4
                   AND EXISTS (SELECT 1 FROM pages JOIN books ON books.id = pages.book_id
                               WHERE pages.hash = ?1 AND books.gone IS NULL)",
            )?
            .query_row(params![hash.as_bytes(), width, version, format], |_| Ok(()))
            .optional()
            .map(|r| r.is_some())
    }

    /// The first page still lacking copies in the present book at `path`,
    /// if any: the one the worker died on, given up with `error`.
    pub fn give_up_copies(
        &mut self,
        path: &str,
        version: i64,
        error: &str,
    ) -> Result<Option<String>, Error> {
        let Some(t) = self.pages_needing_copies(path, version)?.into_iter().next() else {
            return Ok(None);
        };
        self.store_copies(&t.hash, version, (t.screen, t.cover), &[], Some(error))?;
        Ok(Some(t.place.book_path))
    }

    /// Forgets the copies of pages and videos no book has any more (their files go
    /// with [`crate::blobs::free_unused`]).
    pub fn forget_unused_copies(&self) -> Result<(), Error> {
        self.conn.execute_batch(
            "DELETE FROM copies
               WHERE hash NOT IN (SELECT hash FROM pages UNION SELECT hash FROM videos);
             DELETE FROM copy_pages
               WHERE hash NOT IN (SELECT hash FROM pages UNION SELECT hash FROM videos);
             DELETE FROM old_copies WHERE hash NOT IN (SELECT hash FROM pages);
             DELETE FROM variant_failures
               WHERE hash NOT IN (SELECT hash FROM pages UNION SELECT hash FROM videos);",
        )
    }

    /// Up to `limit` old copies no longer needed: their page has its copies
    /// made with `version`, without an error (so its cover and thumbnail,
    /// where it has any, exist). A page whose copies failed keeps its old
    /// ones, still shown in their place.
    pub fn old_copies_done(&self, version: i64, limit: usize) -> Result<Vec<OldCopy>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT o.hash, o.width, o.version, o.format FROM old_copies o
             JOIN copy_pages c ON c.hash = o.hash AND c.version = ?1 AND c.error IS NULL
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![version, limit as i64], |r| {
            Ok(OldCopy {
                hash: hash_from_row(r, 0)?,
                width: r.get(1)?,
                version: r.get(2)?,
                format: r.get(3)?,
            })
        })?;
        rows.collect()
    }

    /// Forgets old copies, before their files are removed: from then on
    /// they are not served.
    pub fn forget_old_copies(&mut self, copies: &[OldCopy]) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        {
            let mut delete = tx.prepare_cached(
                "DELETE FROM old_copies WHERE hash = ?1 AND width = ?2 AND format = ?3",
            )?;
            for c in copies {
                delete.execute(params![c.hash.as_bytes(), c.width, c.format])?;
            }
        }
        tx.commit()
    }

    /// The old copies not removed yet: how many, and their bytes (of those
    /// whose length is known).
    pub fn old_copies_left(&self) -> Result<(i64, u64), Error> {
        self.conn.query_row(
            "SELECT count(*), COALESCE(SUM(length), 0) FROM old_copies",
            [],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
        )
    }

    /// The pages whose copies were made with a version before `version`:
    /// they are served until the page is made again, so the sweep keeps
    /// their files ([`crate::blobs::BlobStore::sweep`]).
    pub fn pages_with_copies_before(&self, version: i64) -> Result<super::Hashes, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT hash FROM copy_pages WHERE version < ?1")?;
        let rows = stmt.query_map([version], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = super::Hashes::new();
        for h in rows {
            if let Ok(h) = <[u8; 32]>::try_from(h?.as_slice()) {
                out.insert(h);
            }
        }
        Ok(out)
    }

    /// The pages with old copies not removed yet, whose old-style files
    /// are kept ([`crate::blobs::BlobStore::sweep`]).
    pub fn pages_with_old_copies(&self) -> Result<super::Hashes, Error> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT hash FROM old_copies")?;
        let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = super::Hashes::new();
        for h in rows {
            if let Ok(h) = <[u8; 32]>::try_from(h?.as_slice()) {
                out.insert(h);
            }
        }
        Ok(out)
    }
}
