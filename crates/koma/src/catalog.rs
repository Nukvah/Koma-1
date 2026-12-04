//! The catalogue: series, books and pages in SQLite.
//!
//! `koma worker` writes it; `koma serve` only reads it. Names and paths sort
//! with the `natsort` collation: [`crate::natsort::compare_paths`].
//!
//! It also holds what the scan needs to stay incremental (folders and their
//! modification times) and the worker's job queue.

use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

pub use crate::archive::size::Size;

pub use rusqlite::Error;

const SCHEMA_VERSION: i64 = 28;

/// A job claimed this many times without finishing is given up: the worker
/// died on it each time (crash, out of memory), so it would only die again.
pub const MAX_ATTEMPTS: i64 = 3;

const SCHEMA: &str = "
CREATE TABLE series (
    id    INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused: ids are kept for good
    path  TEXT NOT NULL UNIQUE,      -- folder relative to the library; for books loose in the
                                     -- root, NUL + the lower-cased series name from the file name
    name  TEXT NOT NULL,
    library TEXT GENERATED ALWAYS AS ({LIBRARY_OF_PATH}) VIRTUAL,
    collection TEXT GENERATED ALWAYS AS ({COLLECTION_OF_PATH}) VIRTUAL
);
CREATE INDEX series_library ON series(library);
CREATE INDEX series_shelf ON series(library, collection, name COLLATE natsort, path COLLATE natsort);
CREATE INDEX series_names ON series(library, name COLLATE natsort, path COLLATE natsort);
CREATE TABLE books (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused: ids are kept for good
    series_id  INTEGER NOT NULL REFERENCES series(id),
    path       TEXT NOT NULL UNIQUE, -- file (or photo folder) relative to the library
    folder     TEXT NOT NULL,        -- its folder relative to the library ('' is the root);
                                     -- a photo folder's own path
    name       TEXT NOT NULL,
    size       INTEGER NOT NULL,     -- with mtime: skip unchanged files on rescan
    mtime      INTEGER NOT NULL,
    page_count INTEGER NOT NULL,     -- what the reader shows: pages, and a photo set's videos
    added      INTEGER NOT NULL,     -- unix seconds: when first seen; kept through moves
    gone       INTEGER,              -- unix seconds: when its file vanished; NULL while present
    -- Details: its metadata files (metadata.json over ComicInfo.xml), gaps
    -- filled from the file name. See docs/naming.md.
    title      TEXT NOT NULL DEFAULT '',
    number     REAL,                 -- chapter or volume number
    kind       TEXT,                 -- 'chapter' or 'volume'
    summary    TEXT NOT NULL DEFAULT '',
    year       INTEGER,
    language   TEXT NOT NULL DEFAULT '',
    direction  TEXT,                 -- 'ltr' or 'rtl'; NULL: not stated
    cover_page INTEGER,              -- 0-based page to show as the cover; NULL: the first
    trash      INTEGER,              -- the trash item it is in (crate::journal); NULL: not trashed
    original   BLOB,                 -- BLAKE3 of an archive's file, stored as the blob
    original_ext TEXT                --   <hash>.<ext>; NULL for a photo folder, and until stored
);
CREATE INDEX books_series ON books(series_id);
CREATE INDEX books_folder ON books(folder);
CREATE INDEX books_gone_stamp ON books(size, mtime) WHERE gone IS NOT NULL;
CREATE TABLE book_terms (
    book_id  INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    kind     TEXT NOT NULL,          -- 'author', 'publisher', 'genre', 'tag'; edits add 'character', 'work'
    name     TEXT NOT NULL,
    pos      INTEGER NOT NULL,       -- order as given
    PRIMARY KEY (book_id, kind, pos)
) WITHOUT ROWID;
CREATE INDEX book_terms_name ON book_terms(kind, name);
CREATE TABLE pages (
    book_id  INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    number   INTEGER NOT NULL,       -- 0-based reading order
    hash     BLOB NOT NULL,          -- BLAKE3 of the page bytes
    format   TEXT NOT NULL,          -- file extension: jpg, png, webp...
    length   INTEGER NOT NULL,
    offset   INTEGER,                -- byte offset in the book file; NULL: in the blob store
    file     TEXT,                   -- the file holding the page if not the book's (photo folders)
    width    INTEGER,                -- as displayed (EXIF orientation applied); NULL: unreadable header
    height   INTEGER,
    PRIMARY KEY (book_id, number)
) WITHOUT ROWID;
CREATE INDEX pages_hash ON pages(hash);
-- An EPUB's chapters, cleaned at ingest (crate::epub), and its contents.
-- Its pictures are its pages.
CREATE TABLE chapters (
    book_id  INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    number   INTEGER NOT NULL,       -- 0-based reading order
    hash     BLOB NOT NULL,          -- BLAKE3 of the cleaned chapter: blob <hash>.html
    length   INTEGER NOT NULL,
    title    TEXT NOT NULL,          -- its first entry in the contents, else ''
    PRIMARY KEY (book_id, number)
) WITHOUT ROWID;
CREATE TABLE toc (
    book_id  INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    pos      INTEGER NOT NULL,       -- order in the contents
    level    INTEGER NOT NULL,       -- 1 for the top level
    title    TEXT NOT NULL,
    chapter  INTEGER NOT NULL,       -- 0-based chapter number
    anchor   TEXT,                   -- the place in it (an id, as the book writes it)
    PRIMARY KEY (book_id, pos)
) WITHOUT ROWID;
CREATE TABLE scan_errors (
    path    TEXT PRIMARY KEY,        -- a book file, or a folder that could not be read
    folder  TEXT NOT NULL,           -- the folder it is in
    size    INTEGER,                 -- with mtime: don't retry an unchanged broken file
    mtime   INTEGER,
    error   TEXT NOT NULL
);
CREATE INDEX scan_errors_folder ON scan_errors(folder);
CREATE TABLE folders (
    path    TEXT PRIMARY KEY,        -- relative to the library; '' is the root
    parent  TEXT,                    -- NULL for the root
    mtime   INTEGER                  -- when last read in full; NULL: read it next time
);
CREATE INDEX folders_parent ON folders(parent);
CREATE TABLE jobs (
    id        INTEGER PRIMARY KEY,
    kind      TEXT NOT NULL,         -- see JobKind
    path      TEXT NOT NULL,         -- what it works on, relative to the library
    running   INTEGER NOT NULL DEFAULT 0,
    attempts  INTEGER NOT NULL DEFAULT 0,
    UNIQUE (kind, path)
);
-- Page variants (see crate::variants), by page content: a page in two books,
-- or moved, has them once. Their bytes are blobs named <hash>.<width>.<format>.
CREATE TABLE variants (
    hash    BLOB NOT NULL,           -- the page's
    width   INTEGER NOT NULL,
    format  TEXT NOT NULL,           -- 'jpg' or 'webp'
    height  INTEGER NOT NULL,
    length  INTEGER NOT NULL,
    PRIMARY KEY (hash, width, format)
) WITHOUT ROWID;
-- Search (crate::search): one row per present series (its name and its
-- books' people, genres and tags) and per present book (its title), rebuilt
-- by the worker after a scan that changed something. Trigram: any part of a
-- word matches, so Japanese and Korean need no word splitter.
CREATE VIRTUAL TABLE search USING fts5(
    name, people, genres, tags,
    kind UNINDEXED,                  -- 's' series, 'b' book
    ref UNINDEXED,                   -- its id
    tokenize = 'trigram'
);
CREATE TABLE variant_pages (
    hash     BLOB PRIMARY KEY,       -- a page whose variants are made (maybe none)
    version  INTEGER NOT NULL,       -- variants::VERSION they were made with
    error    TEXT,                   -- why it has none, if it could not be decoded
    formats  INTEGER NOT NULL DEFAULT 3, -- formats tried (variants::Format::bit)
    widths   INTEGER NOT NULL DEFAULT 7  -- widths made for (variants::width_bit)
) WITHOUT ROWID;
";

/// The library a series is in, from its path (see `crate::libraries`): the
/// first folder of a path with more than one, else `''`, the default library.
const LIBRARY_OF_PATH: &str = "CASE WHEN substr(path, 1, 1) = char(0) THEN '' \
     WHEN substr(path, 1, 1) = '~' THEN CASE \
       WHEN instr(path, '/') = 0 THEN path \
       WHEN instr(substr(path, instr(path, '/') + 1), '/') = 0 THEN substr(path, 1, instr(path, '/') - 1) \
       ELSE substr(path, 1, instr(path, '/') + instr(substr(path, instr(path, '/') + 1), '/') - 1) END \
     WHEN instr(path, '/') > 0 THEN substr(path, 1, instr(path, '/') - 1) ELSE '' END";

/// The widths a page (`pages.hash`) is wanted at: every width bit set in
/// the setting of a library with a present book that has it (7, all, for a
/// library never changed). NULL for a page in no present book.
const WANTED_WIDTHS: &str =
    "(SELECT MAX(COALESCE(ls.widths, 7) & 1) + MAX(COALESCE(ls.widths, 7) & 2)
              + MAX(COALESCE(ls.widths, 7) & 4)
     FROM pages wp JOIN books wb ON wb.id = wp.book_id AND wb.gone IS NULL
     JOIN series ws ON ws.id = wb.series_id
     LEFT JOIN libraries ls ON ls.folder = ws.library
     WHERE wp.hash = pages.hash)";

/// Pages of present books wider than ?2 (or of unknown size) whose
/// variants, made with version ?1 without an error, were made for other
/// widths than wanted.
/// A page made for other widths than wanted: its hash and place, the
/// formats it was made in, the widths made for, the widths wanted.
pub type OtherWidths = (blake3::Hash, PageLocation, u8, u8, u8);

fn other_widths() -> String {
    format!(
        "FROM books JOIN pages ON pages.book_id = books.id
         JOIN variant_pages v ON v.hash = pages.hash AND v.version = ?1
         WHERE books.gone IS NULL AND v.error IS NULL
           AND (pages.width IS NULL OR pages.width > ?2)
           AND v.widths <> COALESCE({WANTED_WIDTHS}, 7)"
    )
}

/// Pages of present books wider than ?2 (or of unknown size) whose
/// variants, made with version ?1 without an error, were not tried in the
/// format bit ?3.
const LACKING_FORMAT: &str = "FROM books JOIN pages ON pages.book_id = books.id
     JOIN variant_pages v ON v.hash = pages.hash AND v.version = ?1
     WHERE books.gone IS NULL AND v.error IS NULL AND v.formats & ?3 = 0
       AND (pages.width IS NULL OR pages.width > ?2)";

/// Pages of present books whose variants, made with version ?1, include a
/// WebP ?2 wide but nothing ?3 wide.
const LACKING_WIDTH: &str = "FROM books JOIN pages ON pages.book_id = books.id
     JOIN variant_pages v ON v.hash = pages.hash AND v.version = ?1
     JOIN variants a ON a.hash = pages.hash AND a.width = ?2 AND a.format = 'webp'
     LEFT JOIN variants t ON t.hash = pages.hash AND t.width = ?3
     WHERE books.gone IS NULL AND t.hash IS NULL";

/// Schema 7 to 8: series get their library. Nothing else changes, so the
/// catalogue (and the page variants, which are costly to remake) is kept.
fn migrate_7_to_8() -> String {
    format!(
        "ALTER TABLE series ADD COLUMN library TEXT GENERATED ALWAYS AS ({LIBRARY_OF_PATH}) VIRTUAL;
         CREATE INDEX series_library ON series(library);"
    )
}

/// The collection a series is in, from its path and library (see
/// `crate::libraries`): the folders between the library's and the series',
/// else `''`. The parent folder of the rest is cut with `rtrim` by every
/// character but `/`.
const COLLECTION_OF_PATH: &str = "CASE WHEN library = '' OR length(library) >= length(path) THEN '' \
     WHEN instr(substr(path, length(library) + 2), '/') = 0 THEN '' \
     ELSE substr(substr(path, length(library) + 2), 1, length(rtrim(substr(path, length(library) + 2), \
     replace(substr(path, length(library) + 2), '/', ''))) - 1) END";

/// Schema 9 to 10: series get their collection, and an index that pages a
/// library's shelf without reading all of it.
fn migrate_9_to_10() -> String {
    format!(
        "ALTER TABLE series ADD COLUMN collection TEXT GENERATED ALWAYS AS ({COLLECTION_OF_PATH}) VIRTUAL;
         CREATE INDEX series_shelf ON series(library, collection, name COLLATE natsort, path COLLATE natsort);
         CREATE INDEX series_names ON series(library, name COLLATE natsort, path COLLATE natsort);"
    )
}

/// Schema 8 to 9: the search index, filled by the next scan.
const MIGRATE_8_TO_9: &str = "CREATE VIRTUAL TABLE search USING fts5(
    name, people, genres, tags, kind UNINDEXED, ref UNINDEXED, tokenize = 'trigram');";

/// Schema 10 to 11: EPUB chapters and contents. Every folder is read again
/// at the next scan, so EPUB files, not books before, are found; books
/// already known are not read again.
const MIGRATE_10_TO_11: &str = "CREATE TABLE chapters (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE, number INTEGER NOT NULL,
    hash BLOB NOT NULL, length INTEGER NOT NULL, title TEXT NOT NULL,
    PRIMARY KEY (book_id, number)) WITHOUT ROWID;
CREATE TABLE toc (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE, pos INTEGER NOT NULL,
    level INTEGER NOT NULL, title TEXT NOT NULL, chapter INTEGER NOT NULL, anchor TEXT,
    PRIMARY KEY (book_id, pos)) WITHOUT ROWID;
UPDATE folders SET mtime = NULL;";

/// Schema 11 to 12: a library in an account's folder is its first two
/// folders (`~mirelle/sketchbooks`), and library settings changed in the UI
/// are kept. The generated columns are made again; nothing else changes.
fn migrate_11_to_12() -> String {
    format!(
        "DROP INDEX series_library; DROP INDEX series_shelf; DROP INDEX series_names;
         ALTER TABLE series DROP COLUMN collection;
         ALTER TABLE series DROP COLUMN library;
         ALTER TABLE series ADD COLUMN library TEXT GENERATED ALWAYS AS ({LIBRARY_OF_PATH}) VIRTUAL;
         ALTER TABLE series ADD COLUMN collection TEXT GENERATED ALWAYS AS ({COLLECTION_OF_PATH}) VIRTUAL;
         CREATE INDEX series_library ON series(library);
         CREATE INDEX series_shelf ON series(library, collection, name COLLATE natsort, path COLLATE natsort);
         CREATE INDEX series_names ON series(library, name COLLATE natsort, path COLLATE natsort);
         {LIBRARY_SETTINGS}"
    )
}

/// Schema 26 to 27: tags for one sex are kept as `female:robot` and
/// `male:robot`, not `robot ♀` and `robot ♂`; the search index is filled
/// again by the next scan.
const MIGRATE_26_TO_27: &str = "UPDATE OR IGNORE book_terms
    SET name = 'female:' || rtrim(substr(name, 1, length(name) - 1))
    WHERE kind = 'tag' AND name LIKE '_% ♀';
UPDATE OR IGNORE book_terms
    SET name = 'male:' || rtrim(substr(name, 1, length(name) - 1))
    WHERE kind = 'tag' AND name LIKE '_% ♂';
DELETE FROM search;";

/// Schema 27 to 28: Convert pages' estimates from converted sample pages
/// give way to bits per pixel and a preview (crate::preview, made by
/// OPTIMISE); the samples go, their blobs with the next sweep.
const MIGRATE_27_TO_28: &str = "DROP TABLE IF EXISTS convert_samples;";

/// Library settings changed in the UI (`koma serve` queues them in
/// accounts.db, the worker writes them here).
const LIBRARY_SETTINGS: &str = "CREATE TABLE IF NOT EXISTS library_settings (
    folder    TEXT PRIMARY KEY,       -- the library's folder, '' for the default one
    name      TEXT NOT NULL,
    kind      TEXT NOT NULL,          -- 'manga', 'comics' or 'cosplay'
    direction TEXT NOT NULL,          -- 'rtl' or 'ltr'
    colour    TEXT NOT NULL,          -- a name from libraries::COLOURS
    change    INTEGER NOT NULL,       -- the id of the queued change applied last
    widths    INTEGER NOT NULL DEFAULT 7 -- page variant widths (variants::width_bit)
) WITHOUT ROWID;";

/// What organising the library keeps (crate::journal): the state of each
/// change, the append-only journal of what it did to files, the trash, and
/// details edited in the UI.
const ORGANISE: &str = "CREATE TABLE IF NOT EXISTS ops (
    id        INTEGER PRIMARY KEY,    -- the change's id in accounts.db
    state     TEXT NOT NULL,          -- running, paused, done, failed, cancelled
    done      INTEGER NOT NULL,
    total     INTEGER NOT NULL,
    message   TEXT NOT NULL,          -- what it is doing, or why it failed
    started   INTEGER NOT NULL,
    finished  INTEGER,
    kind      TEXT,                   -- the worker's own changes (negative ids) only
    title     TEXT
);
CREATE TABLE IF NOT EXISTS journal (
    seq       INTEGER PRIMARY KEY AUTOINCREMENT,  -- only ever appended
    op        INTEGER NOT NULL,
    action    TEXT NOT NULL,          -- move, folder, trash, restore, erase, edit, write
    book      INTEGER,
    series    INTEGER,
    from_path TEXT NOT NULL,          -- relative to the library ('' when nothing was there)
    to_path   TEXT NOT NULL,
    size      INTEGER,                -- of what is at to_path afterwards, for undo
    mtime     INTEGER,
    data      TEXT,                   -- what an edit replaced (JSON)
    at        INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS journal_op ON journal(op);
CREATE TABLE IF NOT EXISTS trash (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    op        INTEGER NOT NULL,
    kind      TEXT NOT NULL,          -- 'book' or 'series'
    name      TEXT NOT NULL,
    series    INTEGER NOT NULL,
    from_path TEXT NOT NULL,          -- where it was, relative to the library
    to_path   TEXT NOT NULL,          -- where it is, under .koma-trash
    size      INTEGER NOT NULL,
    by        TEXT NOT NULL,
    at        INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS edits (
    book_id   INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    field     TEXT NOT NULL,          -- see crate::journal::FIELDS
    value     TEXT NOT NULL,          -- JSON
    PRIMARY KEY (book_id, field)
) WITHOUT ROWID;";

/// Schema 13 to 14: the worker's own changes (the cosplay tidy) carry their
/// kind and title, and names the tidy must leave alone.
const MIGRATE_13_TO_14: &str = "ALTER TABLE ops ADD COLUMN kind TEXT;
ALTER TABLE ops ADD COLUMN title TEXT;";

/// Schema 14 to 15: the formats each page's variants were made in. Pages
/// made before AVIF have JPEG and WebP (3); their AVIF ones are added.
const MIGRATE_14_TO_15: &str =
    "ALTER TABLE variant_pages ADD COLUMN formats INTEGER NOT NULL DEFAULT 3;";

/// Schema 15 to 16: variant widths as a library setting. Every page so far
/// was made for all three widths.
const MIGRATE_15_TO_16: &str =
    "ALTER TABLE variant_pages ADD COLUMN widths INTEGER NOT NULL DEFAULT 7;";
const MIGRATE_15_TO_16_SETTINGS: &str =
    "ALTER TABLE library_settings ADD COLUMN widths INTEGER NOT NULL DEFAULT 7;";

/// Schema 16 to 17: thumbnails made again. Those added to older pages were
/// made from their 720 JPEG, which `image` decodes wrong when in colour
/// (see `variants::add_thumb`); the worker makes them again from the WebP.
const MIGRATE_16_TO_17: &str = "DELETE FROM variants WHERE width = 240;";

/// Schema 17 to 18: books' originals in the blob store (M9, wave 2d). The
/// worker stores those of the books it knows at its next start
/// (`scan::store_blobs`).
const MIGRATE_17_TO_18: &str = "ALTER TABLE books ADD COLUMN original BLOB;
ALTER TABLE books ADD COLUMN original_ext TEXT;";

/// Schema 20 to 21 (M9, wave 2e): the CRC-32 of a book's original, so a
/// ZIP of books (a series download, a takeout) has every header known
/// without reading a byte: any part of it can be sent at once, and a
/// download resumed.
const MIGRATE_20_TO_21: &str = "ALTER TABLE books ADD COLUMN original_crc INTEGER;";

/// Schema 21 to 22 (U wave 1-2): each cover's colour, taken once by the
/// worker from the page (crate::colour): the library's banner is tinted
/// by it, and a cover shows it until its picture is in. Filled for the
/// covers already there by the worker's next pass.
const COVER_COLOURS: &str = "CREATE TABLE IF NOT EXISTS cover_colours (
    hash      BLOB PRIMARY KEY,       -- the cover page's
    colour    TEXT                    -- #rrggbb; NULL: the page could not be read
) WITHOUT ROWID;";

/// Schema 22 to 23: AVIF pages are decoded now (crate::variants). Those
/// the worker gave up on as a format it could not read get their variants
/// on its next pass, and covers left without a colour are tried again,
/// from those variants. The error is `variants::Error::Unsupported("AVIF")`
/// as stored.
const MIGRATE_22_TO_23: &str =
    "DELETE FROM variant_pages WHERE error = 'no variants for AVIF pages';
     DELETE FROM cover_colours WHERE colour IS NULL;";

/// Schema 23 to 24 (M9, wave 3): the book converter and its kept
/// originals (crate::convert), and the page copies a failure is retried
/// for (crate::variants).
const CONVERTER: &str = "CREATE TABLE IF NOT EXISTS convert_queue (
    op        INTEGER NOT NULL,       -- the change (accounts.db) converting it
    book_id   INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    preset    TEXT NOT NULL,          -- crate::convert::Preset
    pages     INTEGER NOT NULL,       -- its pages when queued, for progress
    state     TEXT,                   -- NULL: to do; 'done'; 'left: <why>'
    before    INTEGER,                -- its bytes, once converted
    after     INTEGER,
    PRIMARY KEY (op, book_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS convert_pages (
    book_id   INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    number    INTEGER NOT NULL,       -- a page done for the conversion under way
    source    BLOB NOT NULL,          -- its hash when it was done
    hash      BLOB,                   -- its new bytes, blob <hash>.<format>; NULL: kept as it is
    format    TEXT,
    length    INTEGER,
    PRIMARY KEY (book_id, number)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kept_originals (
    book_id   INTEGER PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    op        INTEGER NOT NULL,       -- the change that converted it
    preset    TEXT NOT NULL,
    original  BLOB NOT NULL,          -- the book's file before: blob <hash>.<ext>
    original_ext TEXT NOT NULL,
    original_crc INTEGER,
    size      INTEGER NOT NULL,
    mtime     INTEGER NOT NULL,
    converted BLOB NOT NULL,          -- its file after: Undo only while the book still has it
    at        INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS kept_pages (
    book_id   INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    number    INTEGER NOT NULL,       -- the pages as they were, as in `pages`
    hash      BLOB NOT NULL,
    format    TEXT NOT NULL,
    length    INTEGER NOT NULL,
    offset    INTEGER,
    file      TEXT,
    width     INTEGER,
    height    INTEGER,
    PRIMARY KEY (book_id, number)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS variant_failures (
    hash      BLOB PRIMARY KEY,       -- a page whose copies failed
    tries     INTEGER NOT NULL,       -- how many times in a row
    at        INTEGER NOT NULL        -- when last
) WITHOUT ROWID;";

/// Schema 24 to 25 (M9, wave 4): the books converted, for the storage
/// page; from 28, Convert pages' previews (crate::preview).
const OPTIMISE: &str = "CREATE TABLE IF NOT EXISTS convert_previews (
    hash      BLOB NOT NULL,          -- a page
    preset    TEXT NOT NULL,          -- crate::convert::Preset
    x         INTEGER NOT NULL,       -- the part of it, as shown
    y         INTEGER NOT NULL,
    w         INTEGER NOT NULL,
    h         INTEGER NOT NULL,
    bytes     BLOB,                   -- the part encoded; NULL: the preset leaves the page
    format    TEXT,
    length    INTEGER NOT NULL,
    ms        INTEGER NOT NULL,       -- how long it took
    at        INTEGER NOT NULL,       -- when; the latest few are kept
    UNIQUE (hash, preset, x, y, w, h)
);
CREATE TABLE IF NOT EXISTS converted (
    book_id   INTEGER PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    preset    TEXT NOT NULL,          -- a book converted, until undone
    before    INTEGER NOT NULL,
    after     INTEGER NOT NULL,
    at        INTEGER NOT NULL
);
INSERT OR IGNORE INTO converted (book_id, preset, before, after, at)
  SELECT q.book_id, q.preset, q.before, q.after, 0 FROM convert_queue q
  WHERE q.state = 'done' AND q.before IS NOT NULL
    AND q.book_id IN (SELECT id FROM books)
    AND NOT EXISTS (SELECT 1 FROM journal j WHERE j.book = q.book_id AND j.action = 'unconvert');";

/// Schema 19 to 20 (M9, wave 2c-2): every library a row, its settings and
/// its owner, an account id (NULL: shared). The worker makes the rows
/// (`Catalog::ensure_libraries`); until then a library with none is read
/// by its folder, as before.
const MIGRATE_19_TO_20: &str = "ALTER TABLE library_settings RENAME TO libraries;
ALTER TABLE libraries ADD COLUMN owner INTEGER;";

/// Schema 18 to 19: what the catalogue remembers of itself, such as
/// whether the library folder's one-time intake is done (M9, wave 2d).
const META: &str = "CREATE TABLE IF NOT EXISTS meta (
    key       TEXT PRIMARY KEY,
    value     TEXT NOT NULL
) WITHOUT ROWID;";

/// Schema 25 to 26: the videos of photo sets (M10), between their photos.
/// Not pages: nothing is made of them, they are served as they are.
const VIDEOS: &str = "CREATE TABLE IF NOT EXISTS videos (
    book_id  INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    number   INTEGER NOT NULL,       -- 0-based, in the set's order
    at       INTEGER NOT NULL,       -- photos before it: it plays after page at - 1
    name     TEXT NOT NULL,          -- its file name, as in the set
    hash     BLOB NOT NULL,          -- BLAKE3 of the video's bytes
    format   TEXT NOT NULL,          -- file extension: mp4, webm...
    length   INTEGER NOT NULL,
    offset   INTEGER,                -- byte offset in the book's original; NULL: in the blob store
    file     TEXT,                   -- the file holding it (a photo folder's), before it is stored
    duration INTEGER,                -- milliseconds, from its header; NULL: unknown
    width    INTEGER,
    height   INTEGER,
    PRIMARY KEY (book_id, number)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS videos_hash ON videos(hash);";

/// Names to keep as they are (a tidy undone).
/// Also the cosplayers renamed or merged: the name a spelling of a
/// cosplayer (lower case) is filed under, in each cosplay library.
const NAMING: &str = "CREATE TABLE IF NOT EXISTS name_keep (
    path      TEXT PRIMARY KEY        -- relative to the library
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cosplayer_names (
    library   TEXT NOT NULL,          -- the library's folder
    spelling  TEXT NOT NULL,          -- as file names have it, in lower case
    name      TEXT NOT NULL,          -- the cosplayer it is filed under
    PRIMARY KEY (library, spelling)
) WITHOUT ROWID;";

/// Schema 12 to 13: organising the library.
const MIGRATE_12_TO_13: &str = "ALTER TABLE books ADD COLUMN trash INTEGER;";

/// Tables of schema versions before 7, dropped when upgrading: until then
/// the catalogue held nothing that the next scan cannot rebuild.
const DROP_OLD: &str = "
DROP TABLE IF EXISTS toc;
DROP TABLE IF EXISTS chapters;
DROP TABLE IF EXISTS pages;
DROP TABLE IF EXISTS book_terms;
DROP TABLE IF EXISTS books;
DROP TABLE IF EXISTS series;
DROP TABLE IF EXISTS scan_errors;
DROP TABLE IF EXISTS folders;
DROP TABLE IF EXISTS jobs;
DROP TABLE IF EXISTS variants;
DROP TABLE IF EXISTS variant_pages;
DROP TABLE IF EXISTS search;
DROP TABLE IF EXISTS library_settings;
DROP TABLE IF EXISTS libraries;
DROP TABLE IF EXISTS ops;
DROP TABLE IF EXISTS journal;
DROP TABLE IF EXISTS trash;
DROP TABLE IF EXISTS edits;
DROP TABLE IF EXISTS name_keep;
DROP TABLE IF EXISTS sqlite_sequence;
";

/// SQL that is true when the library `column` may be seen by the account
/// whose id is parameter `?n`: shared libraries, and its own. A library
/// with no row yet (before the worker makes it) is shared unless it is in
/// an account's folder (`~name`), which then no one sees.
fn visible(column: &str, n: usize) -> String {
    format!(
        "({column} IN (SELECT folder FROM libraries WHERE owner IS NULL OR owner = ?{n})
          OR ({column} NOT IN (SELECT folder FROM libraries) AND substr({column}, 1, 1) <> '~'))"
    )
}

/// How the error of a page whose format Koma-1 does not decode starts
/// (`variants::Error::Unsupported`): it is not a failure to try again.
const UNSUPPORTED: &str = "no variants for ";

/// Where the page copies of present books stand, each page content once
/// (the Jobs page shows it to the admin).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyStatus {
    pub pages: i64,
    /// Made (some may have none: none came out smaller than the page).
    pub made: i64,
    /// Not made yet.
    pub waiting: i64,
    /// Failed: tried again after a while, or when the admin asks.
    pub failed: i64,
    /// Of a format Koma-1 does not decode yet (JPEG XL): served as they are.
    pub unsupported: i64,
    /// No wider than the smallest copy: served as they are.
    pub narrow: i64,
    /// Why, with how many pages, most first.
    pub reasons: Vec<(String, i64)>,
}

/// A set of BLAKE3 hashes, as bytes.
pub type Hashes = std::collections::HashSet<[u8; 32]>;

/// A file's size and modification time (nanoseconds since the epoch): if
/// both are unchanged, the file is not read again.
pub type Stamp = (u64, i64);

pub struct Catalog {
    pub(crate) conn: Connection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    pub id: i64,
    pub path: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    pub id: i64,
    pub series_id: i64,
    pub path: String,
    pub name: String,
    pub page_count: i64,
    /// Unix seconds when Koma-1 first saw it; kept through moves and renames.
    pub added: i64,
    /// Bytes: the book file's, or a photo folder's images together.
    pub size: u64,
    /// A photo folder (its path is a folder of images), not one file.
    pub photos: bool,
    /// Read as text: an EPUB of chapters. An EPUB whose every page is one
    /// picture (M11) is a book of pages, read like a comic.
    pub text: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub number: i64,
    pub hash: blake3::Hash,
    pub format: String,
    pub length: u64,
    /// Offset in the book file (or in `file`), or `None` when the page is in
    /// the blob store.
    pub offset: Option<u64>,
    /// The file holding the page, relative to the library, when it is not
    /// the book file: each page of a photo folder is a file of its own. Once
    /// the page is in the blob store (`offset` is `None`), it only names it.
    pub file: Option<String>,
    /// Width and height as displayed, read from the header at ingest;
    /// `None` if the header could not be read.
    pub size: Option<Size>,
}

/// A video of a photo set (M10): where it plays among the photos, and where
/// its bytes are, like a [`Page`]'s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Video {
    pub number: i64,
    /// How many photos come before it.
    pub at: i64,
    pub name: String,
    pub hash: blake3::Hash,
    pub format: String,
    pub length: u64,
    /// Offset in the book file (or in `file`), or `None` in the blob store.
    pub offset: Option<u64>,
    /// The file holding it, relative to the library, when not the book file.
    pub file: Option<String>,
    pub duration_ms: Option<u64>,
    pub size: Option<Size>,
}

/// A book's number and kind, as [`Catalog::book_numbers`] reads them.
pub type BookNumber = (Option<f64>, Option<String>);

/// What a series' page says about it ([`Catalog::series_about`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesAbout {
    pub summary: String,
    pub authors: Vec<String>,
    pub genres: Vec<String>,
}

/// A series as a row of the library's table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesRow {
    pub series: Series,
    pub books: i64,
    pub pages: i64,
    /// Unix seconds: when its first book was first seen.
    pub added: i64,
    /// Unix seconds: when its newest book was first seen.
    pub latest: i64,
    /// Its first two authors, then its first three genres, comma-separated.
    pub authors: String,
    pub genres: String,
}

/// What a book is called where it is read on: `(name, number, kind,
/// pages)`.
pub type BookLabel = (String, Option<f64>, Option<String>, i64);

/// A series or book a search found ([`Catalog::search_hits`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// A series; else a book.
    pub series: bool,
    pub id: i64,
    /// Its library's folder.
    pub library: String,
    /// The series, or the book's series.
    pub series_id: i64,
    /// A book with a title of its own.
    pub titled: bool,
}

/// A book as a search shows it ([`Catalog::found_book`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FoundBook {
    pub id: i64,
    pub series_id: i64,
    pub series: String,
    pub path: String,
    pub name: String,
    pub title: String,
    pub number: Option<f64>,
    pub kind: Option<String>,
    /// Pages, or chapters for an EPUB.
    pub pages: i64,
    pub added: i64,
    /// Read as text ([`Book::text`]).
    pub text: bool,
}

/// The page shown as a book's or series' cover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cover {
    pub hash: blake3::Hash,
    /// The page's own format (file extension).
    pub format: String,
    /// Formats (`jpg`, `webp`) of its variant at the asked width, if made.
    pub variant_formats: Vec<String>,
    /// Its colour (`#rrggbb`), once the worker has taken it.
    pub colour: Option<String>,
}

/// Where a page's bytes are, found by hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageLocation {
    /// The book's path in the library (or a photo folder's image there, for a
    /// page not yet in the blob store): what logs name, and what is read if
    /// the book has no [`PageLocation::original`] yet.
    pub book_path: String,
    pub format: String,
    pub length: u64,
    /// Where the page starts in the book's file; `None`: it is a blob of its
    /// own (a compressed page, a photo folder's image).
    pub offset: Option<u64>,
    /// The book's file in the blob store, `<hash>.<ext>`: what is read at
    /// `offset`.
    pub original: Option<(blake3::Hash, String)>,
}

/// A book's original from columns `at` (`books.original`) and `at + 1`
/// (`books.original_ext`).
fn insert_videos(tx: &rusqlite::Transaction<'_>, book: i64, videos: &[Video]) -> Result<(), Error> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO videos (book_id, number, at, name, hash, format, length, offset, file,
                             duration, width, height)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for v in videos {
        insert.execute(params![
            book,
            v.number,
            v.at,
            v.name,
            v.hash.as_bytes(),
            v.format,
            v.length as i64,
            v.offset.map(|o| o as i64),
            v.file,
            v.duration_ms.map(|d| d as i64),
            v.size.map(|s| s.width),
            v.size.map(|s| s.height),
        ])?;
    }
    Ok(())
}

fn video_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Video> {
    let size = match (r.get::<_, Option<u32>>(9)?, r.get::<_, Option<u32>>(10)?) {
        (Some(width), Some(height)) => Some(Size { width, height }),
        _ => None,
    };
    Ok(Video {
        number: r.get(0)?,
        at: r.get(1)?,
        name: r.get(2)?,
        hash: hash_from_row(r, 3)?,
        format: r.get(4)?,
        length: r.get::<_, i64>(5)? as u64,
        offset: r.get::<_, Option<i64>>(6)?.map(|o| o as u64),
        file: r.get(7)?,
        duration_ms: r.get::<_, Option<i64>>(8)?.map(|d| d as u64),
        size,
    })
}

const VIDEO_COLUMNS: &str =
    "number, at, name, hash, format, length, offset, file, duration, width, height";

fn original_from_row(
    r: &rusqlite::Row<'_>,
    at: usize,
) -> rusqlite::Result<Option<(blake3::Hash, String)>> {
    let hash: Option<Vec<u8>> = r.get(at)?;
    let ext: Option<String> = r.get(at + 1)?;
    Ok(match (hash, ext) {
        (Some(h), Some(e)) => <[u8; 32]>::try_from(h.as_slice())
            .ok()
            .map(|h| (blake3::Hash::from_bytes(h), e)),
        _ => None,
    })
}

/// Where a book is: its path and the series it belongs to.
pub struct Place<'a> {
    pub path: &'a str,
    pub folder: &'a str,
    pub name: &'a str,
    pub series_path: &'a str,
    pub series_name: &'a str,
}

/// A book as the scanner found it, ready to store.
pub struct NewBook<'a> {
    pub series_path: &'a str,
    pub series_name: &'a str,
    pub path: &'a str,
    pub folder: &'a str,
    pub name: &'a str,
    pub size: u64,
    pub mtime: i64,
    pub pages: &'a [Page],
    /// A photo set's videos.
    pub videos: &'a [Video],
    /// An EPUB's chapters and contents; empty for a book of pages.
    pub chapters: &'a [Chapter],
    pub toc: &'a [TocRow],
    pub details: &'a Details,
}

/// A chapter of an EPUB, cleaned (see [`crate::epub::clean`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    /// 0-based reading order.
    pub number: i64,
    /// The cleaned chapter is the blob `<hash>.html`.
    pub hash: blake3::Hash,
    pub length: u64,
    pub title: String,
}

/// An entry of an EPUB's contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocRow {
    pub level: u32,
    pub title: String,
    /// 0-based chapter number.
    pub chapter: i64,
    pub anchor: Option<String>,
}

/// What a book says about itself: its metadata files, with gaps filled from
/// its file name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub title: String,
    pub number: Option<f64>,
    /// `"chapter"` or `"volume"`.
    pub kind: Option<&'static str>,
    pub summary: String,
    pub year: Option<i32>,
    pub language: String,
    /// `"ltr"` or `"rtl"`.
    pub direction: Option<&'static str>,
    /// 0-based page to show as the cover.
    pub cover_page: Option<u32>,
    pub authors: Vec<String>,
    pub publishers: Vec<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
}

/// [`Details`] as stored, read back by [`Catalog::details`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredDetails {
    pub title: String,
    pub number: Option<f64>,
    pub kind: Option<String>,
    pub summary: String,
    pub year: Option<i32>,
    pub language: String,
    pub direction: Option<String>,
    pub cover_page: Option<u32>,
    pub authors: Vec<String>,
    pub publishers: Vec<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    /// A cosplay set's characters and the works they come from: only ever
    /// typed in the UI.
    pub characters: Vec<String>,
    pub works: Vec<String>,
}

const TERM_KINDS: [&str; 4] = ["author", "publisher", "genre", "tag"];

impl Catalog {
    /// Opens (creating if needed) the catalogue for writing.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let catalog = Self::configure(conn)?;
        catalog.migrate()?;
        // Tables added without a new schema version (each made if missing).
        catalog.conn.execute_batch(NAMING)?;
        Ok(catalog)
    }

    /// Opens an existing catalogue read-only, as `koma serve` does.
    pub fn open_read_only(path: &Path) -> Result<Self, Error> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let catalog = Self::configure(conn)?;
        let version: i64 = catalog
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            return Err(Error::InvalidQuery);
        }
        Ok(catalog)
    }

    fn configure(conn: Connection) -> Result<Self, Error> {
        conn.pragma_update(None, "foreign_keys", true)?;
        // Temporary tables and indexes in memory: the image is `FROM
        // scratch`, with no /tmp or /var/tmp, so a large `NOT IN` or
        // `UNION` (freeing the blobs, over every page's hash) that spilled
        // to a temporary file failed with "disk I/O error".
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.create_collation("natsort", crate::natsort::compare_paths)?;
        // A statement planned once stays planned: without this, SQLite
        // plans a statement again each time its parameters are bound
        // whenever it carried one into an ORDER BY or a join (constant
        // propagation), which was most of a reader page's time. The
        // catalogue's LIKE patterns start with `%`, so they lose nothing.
        conn.set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG,
            true,
        )?;
        Ok(Self { conn })
    }

    fn migrate(&self) -> Result<(), Error> {
        let version: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            // From 7 on the catalogue is upgraded in place, one step at a
            // time: remaking page variants is too costly to start over.
            7..=27 => {
                let mut steps = String::new();
                if version == 7 {
                    steps.push_str(&migrate_7_to_8());
                }
                if version <= 8 {
                    steps.push_str(MIGRATE_8_TO_9);
                }
                if version <= 9 {
                    steps.push_str(&migrate_9_to_10());
                }
                if version <= 10 {
                    steps.push_str(MIGRATE_10_TO_11);
                }
                if version <= 11 {
                    steps.push_str(&migrate_11_to_12());
                }
                let has_trash: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM pragma_table_info('books') WHERE name = 'trash'",
                    [],
                    |r| r.get(0),
                )?;
                if !has_trash {
                    steps.push_str(MIGRATE_12_TO_13);
                }
                let has_kind: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM pragma_table_info('ops') WHERE name = 'kind'",
                    [],
                    |r| r.get(0),
                )?;
                if version == 13 && !has_kind {
                    steps.push_str(MIGRATE_13_TO_14);
                }
                let has_formats: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM pragma_table_info('variant_pages') WHERE name = 'formats'",
                    [],
                    |r| r.get(0),
                )?;
                if !has_formats {
                    steps.push_str(MIGRATE_14_TO_15);
                }
                let has_widths: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM pragma_table_info('variant_pages') WHERE name = 'widths'",
                    [],
                    |r| r.get(0),
                )?;
                if !has_widths {
                    steps.push_str(MIGRATE_15_TO_16);
                }
                // Before 12 the settings table is made by a step above,
                // with the column.
                let settings_widths: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM pragma_table_info('library_settings') WHERE name = 'widths'",
                    [],
                    |r| r.get(0),
                )?;
                // From 20 on the table is `libraries`, made with the column.
                if (12..20).contains(&version) && !settings_widths {
                    steps.push_str(MIGRATE_15_TO_16_SETTINGS);
                }
                if version <= 16 {
                    steps.push_str(MIGRATE_16_TO_17);
                }
                let has_original: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM pragma_table_info('books') WHERE name = 'original'",
                    [],
                    |r| r.get(0),
                )?;
                if !has_original {
                    steps.push_str(MIGRATE_17_TO_18);
                }
                let has_libraries: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'libraries'",
                    [],
                    |r| r.get(0),
                )?;
                if !has_libraries {
                    steps.push_str(MIGRATE_19_TO_20);
                }
                let has_crc: bool = self.conn.query_row(
                    "SELECT count(*) > 0 FROM pragma_table_info('books') WHERE name = 'original_crc'",
                    [],
                    |r| r.get(0),
                )?;
                if !has_crc {
                    steps.push_str(MIGRATE_20_TO_21);
                }
                steps.push_str(ORGANISE);
                steps.push_str(NAMING);
                steps.push_str(META);
                steps.push_str(COVER_COLOURS);
                if version <= 22 {
                    steps.push_str(MIGRATE_22_TO_23);
                }
                steps.push_str(CONVERTER);
                steps.push_str(OPTIMISE);
                steps.push_str(VIDEOS);
                if version <= 26 {
                    steps.push_str(MIGRATE_26_TO_27);
                }
                if version <= 27 {
                    steps.push_str(MIGRATE_27_TO_28);
                }
                self.conn.execute_batch(&format!(
                    "BEGIN; {steps} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
                ))?;
                Ok(())
            }
            0..SCHEMA_VERSION => {
                // Before 7, nothing was kept that a scan cannot rebuild.
                let drop = if version > 0 { DROP_OLD } else { "" };
                let schema = SCHEMA
                    .replace("{LIBRARY_OF_PATH}", LIBRARY_OF_PATH)
                    .replace("{COLLECTION_OF_PATH}", COLLECTION_OF_PATH)
                    + LIBRARY_SETTINGS
                    + MIGRATE_19_TO_20
                    + MIGRATE_20_TO_21
                    + ORGANISE
                    + NAMING
                    + META
                    + COVER_COLOURS
                    + CONVERTER
                    + OPTIMISE
                    + VIDEOS;
                self.conn.execute_batch(&format!(
                    "BEGIN; {drop} {schema} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
                ))?;
                Ok(())
            }
            SCHEMA_VERSION => Ok(()),
            _ => Err(Error::InvalidQuery),
        }
    }

    /// Size and modification time recorded for a present book, if it is known.
    pub fn book_stamp(&self, path: &str) -> Result<Option<Stamp>, Error> {
        self.conn
            .query_row(
                "SELECT size, mtime FROM books WHERE path = ?1 AND gone IS NULL",
                [path],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
            )
            .optional()
    }

    /// Stores a book and its pages, replacing what was known about that
    /// file. A book already known at this path (present or gone) keeps its
    /// id and date added.
    pub fn replace_book(&mut self, book: &NewBook<'_>, now: i64) -> Result<i64, Error> {
        let tx = self.conn.transaction()?;
        let before: Option<(i64, i64)> = tx
            .query_row(
                "SELECT id, series_id FROM books WHERE path = ?1",
                [book.path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let series_id = place_in_series(&tx, book.series_path, book.series_name, before)?;
        let book_id: i64 = tx.query_row(
            "INSERT INTO books (series_id, path, folder, name, size, mtime, page_count, added)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (path) DO UPDATE SET series_id = excluded.series_id,
                 folder = excluded.folder, name = excluded.name, size = excluded.size,
                 mtime = excluded.mtime, page_count = excluded.page_count, gone = NULL
             RETURNING id",
            params![
                series_id,
                book.path,
                book.folder,
                book.name,
                book.size as i64,
                book.mtime,
                if book.chapters.is_empty() {
                    book.pages.len() + book.videos.len()
                } else {
                    book.chapters.len()
                } as i64,
                now
            ],
            |r| r.get(0),
        )?;
        let d = book.details;
        tx.execute(
            "UPDATE books SET title = ?2, number = ?3, kind = ?4, summary = ?5, year = ?6,
                 language = ?7, direction = ?8, cover_page = ?9
             WHERE id = ?1",
            params![
                book_id,
                d.title,
                d.number,
                d.kind,
                d.summary,
                d.year,
                d.language,
                d.direction,
                d.cover_page
            ],
        )?;
        tx.execute("DELETE FROM book_terms WHERE book_id = ?1", [book_id])?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO book_terms (book_id, kind, name, pos) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (kind, names) in
                TERM_KINDS
                    .iter()
                    .zip([&d.authors, &d.publishers, &d.genres, &d.tags])
            {
                for (pos, name) in names.iter().enumerate() {
                    let name = match *kind {
                        "tag" => crate::meta::tag_name(name),
                        _ => name.clone(),
                    };
                    insert.execute(params![book_id, kind, name, pos as i64])?;
                }
            }
        }
        // Details edited in the UI win over what the files say.
        crate::journal::apply_edits(&tx, book_id)?;
        tx.execute("DELETE FROM pages WHERE book_id = ?1", [book_id])?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO pages (book_id, number, hash, format, length, offset, file, width, height)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for page in book.pages {
                insert.execute(params![
                    book_id,
                    page.number,
                    page.hash.as_bytes(),
                    page.format,
                    page.length as i64,
                    page.offset.map(|o| o as i64),
                    page.file,
                    page.size.map(|s| s.width),
                    page.size.map(|s| s.height),
                ])?;
            }
        }
        tx.execute("DELETE FROM videos WHERE book_id = ?1", [book_id])?;
        insert_videos(&tx, book_id, book.videos)?;
        tx.execute("DELETE FROM chapters WHERE book_id = ?1", [book_id])?;
        tx.execute("DELETE FROM toc WHERE book_id = ?1", [book_id])?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO chapters (book_id, number, hash, length, title) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for c in book.chapters {
                insert.execute(params![
                    book_id,
                    c.number,
                    c.hash.as_bytes(),
                    c.length as i64,
                    c.title
                ])?;
            }
            let mut insert = tx.prepare(
                "INSERT INTO toc (book_id, pos, level, title, chapter, anchor) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (pos, t) in book.toc.iter().enumerate() {
                insert.execute(params![
                    book_id, pos as i64, t.level, t.title, t.chapter, t.anchor
                ])?;
            }
        }
        tx.execute("DELETE FROM scan_errors WHERE path = ?1", [book.path])?;
        // The series may have been left empty by a book that changed series.
        prune_series(&tx)?;
        tx.commit()?;
        Ok(book_id)
    }

    /// The details stored for the book at this path.
    pub fn details(&self, path: &str) -> Result<Option<StoredDetails>, Error> {
        let found = self
            .conn
            .query_row(
                "SELECT id, title, number, kind, summary, year, language, direction, cover_page
                 FROM books WHERE path = ?1",
                [path],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        StoredDetails {
                            title: r.get(1)?,
                            number: r.get(2)?,
                            kind: r.get(3)?,
                            summary: r.get(4)?,
                            year: r.get(5)?,
                            language: r.get(6)?,
                            direction: r.get(7)?,
                            cover_page: r.get(8)?,
                            ..StoredDetails::default()
                        },
                    ))
                },
            )
            .optional()?;
        let Some((id, mut details)) = found else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT kind, name FROM book_terms WHERE book_id = ?1 ORDER BY kind, pos",
        )?;
        let rows = stmt.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
        for row in rows {
            let (kind, name) = row?;
            match kind.as_str() {
                "author" => details.authors.push(name),
                "publisher" => details.publishers.push(name),
                "genre" => details.genres.push(name),
                "character" => details.characters.push(name),
                "work" => details.works.push(name),
                _ => details.tags.push(name),
            }
        }
        Ok(Some(details))
    }

    /// The book known at this path: its id, stamp, and whether it is gone.
    pub fn book_at(&self, path: &str) -> Result<Option<(i64, Stamp, bool)>, Error> {
        self.conn
            .query_row(
                "SELECT id, size, mtime, gone IS NOT NULL FROM books WHERE path = ?1",
                [path],
                |r| {
                    Ok((
                        r.get(0)?,
                        (r.get::<_, i64>(1)? as u64, r.get(2)?),
                        r.get(3)?,
                    ))
                },
            )
            .optional()
    }

    /// Moves a known book (present or gone) to a new place without reading
    /// it again: its id, pages, progress and date added stay. A book that
    /// leaves a series where no other book is present takes the series (and
    /// its id) along, so a renamed or moved series folder keeps its id too.
    pub fn relink(&mut self, id: i64, to: &Place<'_>) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        let old_series: i64 =
            tx.query_row("SELECT series_id FROM books WHERE id = ?1", [id], |r| {
                r.get(0)
            })?;
        let series_id =
            place_in_series(&tx, to.series_path, to.series_name, Some((id, old_series)))?;
        // Whatever was known at the new path is replaced by the moved book.
        tx.execute(
            "DELETE FROM books WHERE path = ?1 AND id != ?2",
            params![to.path, id],
        )?;
        tx.execute(
            "UPDATE books SET series_id = ?1, path = ?2, folder = ?3, name = ?4, gone = NULL
             WHERE id = ?5",
            params![series_id, to.path, to.folder, to.name, id],
        )?;
        tx.execute("DELETE FROM scan_errors WHERE path = ?1", [to.path])?;
        prune_series(&tx)?;
        tx.commit()
    }

    /// Marks a book whose file vanished (or can no longer be read) as gone:
    /// it disappears from the library, and is forgotten when the scan ends
    /// ([`Catalog::purge_gone`]). Returns whether a present book was known
    /// there.
    pub fn vanish_book(&mut self, path: &str, now: i64) -> Result<bool, Error> {
        let n = self.conn.execute(
            "UPDATE books SET gone = ?2 WHERE path = ?1 AND gone IS NULL",
            params![path, now],
        )?;
        Ok(n > 0)
    }

    /// Forgets books gone since before `before` for good, and series left
    /// with no books. Returns how many books were forgotten.
    pub fn purge_gone(&mut self, before: i64) -> Result<usize, Error> {
        let tx = self.conn.transaction()?;
        // Books in the trash are kept until the trash lets them go.
        let n = tx.execute(
            "DELETE FROM books WHERE gone < ?1 AND trash IS NULL",
            [before],
        )?;
        prune_series(&tx)?;
        tx.commit()?;
        Ok(n)
    }

    /// Forgets a folder that is gone: its books are marked gone (see
    /// [`Catalog::vanish_book`]), what else is known under it is dropped.
    /// Returns how many present books vanished.
    pub fn remove_tree(&mut self, folder: &str, now: i64) -> Result<usize, Error> {
        let tx = self.conn.transaction()?;
        // Inside `folder`: the folder itself, or anything under `folder/`
        // (paths that sort from "folder/" up to, not including, "folder0").
        let under = "(?1 = col OR (col >= ?1 || '/' AND col < ?1 || '0'))";
        let removed = tx.execute(
            &format!(
                "UPDATE books SET gone = ?2 WHERE gone IS NULL AND {}",
                under.replace("col", "folder")
            ),
            params![folder, now],
        )?;
        tx.execute(
            &format!(
                "DELETE FROM scan_errors WHERE {}",
                under.replace("col", "folder")
            ),
            [folder],
        )?;
        tx.execute(
            &format!(
                "DELETE FROM scan_errors WHERE path = ?1 OR {}",
                under.replace("col", "path")
            ),
            [folder],
        )?;
        tx.execute(
            &format!("DELETE FROM folders WHERE {}", under.replace("col", "path")),
            [folder],
        )?;
        prune_series(&tx)?;
        tx.commit()?;
        Ok(removed)
    }

    /// Records a book or folder that could not be read, with the size and
    /// modification time it had, so it is retried only once it changes.
    pub fn record_error(
        &self,
        path: &str,
        folder: &str,
        stamp: Option<Stamp>,
        error: &str,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO scan_errors (path, folder, size, mtime, error) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (path) DO UPDATE SET folder = excluded.folder, size = excluded.size,
                 mtime = excluded.mtime, error = excluded.error",
            params![
                path,
                folder,
                stamp.map(|s| s.0 as i64),
                stamp.map(|s| s.1),
                error
            ],
        )?;
        Ok(())
    }

    pub fn remove_error(&self, path: &str) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM scan_errors WHERE path = ?1", [path])?;
        Ok(())
    }

    /// Size and modification time of a file that failed, if it is recorded.
    pub fn error_stamp(&self, path: &str) -> Result<Option<Stamp>, Error> {
        self.conn
            .query_row(
                "SELECT size, mtime FROM scan_errors WHERE path = ?1 AND size IS NOT NULL",
                [path],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
            )
            .optional()
    }

    /// Books directly in `folder`, with their size and modification time.
    pub fn books_in(&self, folder: &str) -> Result<Vec<(String, u64, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT path, size, mtime FROM books WHERE folder = ?1 AND gone IS NULL",
        )?;
        let rows = stmt.query_map([folder], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?))
        })?;
        rows.collect()
    }

    /// Failed files and folders directly in `folder`, with the size and
    /// modification time of files.
    pub fn errors_in(&self, folder: &str) -> Result<Vec<(String, Option<Stamp>)>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path, size, mtime FROM scan_errors WHERE folder = ?1")?;
        let rows = stmt.query_map([folder], |r| {
            let size: Option<i64> = r.get(1)?;
            let mtime: Option<i64> = r.get(2)?;
            Ok((r.get(0)?, size.zip(mtime).map(|(s, m)| (s as u64, m))))
        })?;
        rows.collect()
    }

    /// A folder's modification time when it was last read in full: `None`
    /// if it was never read, `Some(None)` if it must be read again.
    pub fn folder_mtime(&self, path: &str) -> Result<Option<Option<i64>>, Error> {
        self.conn
            .prepare_cached("SELECT mtime FROM folders WHERE path = ?1")?
            .query_row([path], |r| r.get(0))
            .optional()
    }

    /// The known folders directly inside `path`.
    pub fn subfolders(&self, path: &str) -> Result<Vec<String>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path FROM folders WHERE parent = ?1")?;
        let rows = stmt.query_map([path], |r| r.get(0))?;
        rows.collect()
    }

    /// Records that a folder was read in full when it had this modification
    /// time (`None`: read it again next time).
    pub fn set_folder(
        &self,
        path: &str,
        parent: Option<&str>,
        mtime: Option<i64>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO folders (path, parent, mtime) VALUES (?1, ?2, ?3)
             ON CONFLICT (path) DO UPDATE SET parent = excluded.parent, mtime = excluded.mtime",
            params![path, parent, mtime],
        )?;
        Ok(())
    }

    /// Queues a job, unless the same one is already waiting or running.
    /// Returns whether it was added.
    pub fn enqueue(&self, kind: JobKind, path: &str) -> Result<bool, Error> {
        let added = self.conn.execute(
            "INSERT INTO jobs (kind, path) VALUES (?1, ?2) ON CONFLICT (kind, path) DO NOTHING",
            params![kind.as_str(), path],
        )?;
        Ok(added > 0)
    }

    /// Takes the oldest waiting job and marks it running, counting the attempt.
    /// Variants jobs wait for every other kind: new books are readable first.
    pub fn claim_job(&self) -> Result<Option<Job>, Error> {
        self.conn
            .prepare_cached(
                "UPDATE jobs SET running = 1, attempts = attempts + 1
                 WHERE id = (SELECT id FROM jobs WHERE running = 0
                             ORDER BY kind = 'variants', id LIMIT 1)
                 RETURNING id, kind, path, attempts",
            )?
            .query_row([], |r| {
                let kind: String = r.get(1)?;
                Ok(Job {
                    id: r.get(0)?,
                    kind: JobKind::parse(&kind).ok_or_else(|| {
                        Error::FromSqlConversionFailure(
                            1,
                            rusqlite::types::Type::Text,
                            format!("unknown job kind: {kind}").into(),
                        )
                    })?,
                    path: r.get(2)?,
                    attempts: r.get(3)?,
                })
            })
            .optional()
    }

    /// Removes a job that is done (or given up).
    pub fn finish_job(&self, id: i64) -> Result<(), Error> {
        self.conn.execute("DELETE FROM jobs WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Puts a job claimed but not worked on back in the queue, without
    /// counting the attempt: the worker is stopping.
    pub fn release_job(&self, id: i64) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE jobs SET running = 0, attempts = attempts - 1 WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    /// A job made progress (a page's copies stored): the worker did not die
    /// on what it did, so its earlier attempts no longer count.
    pub fn job_progressed(&self, kind: JobKind, path: &str) -> Result<(), Error> {
        self.conn
            .prepare_cached(
                "UPDATE jobs SET attempts = 1 WHERE kind = ?1 AND path = ?2 AND attempts > 1",
            )?
            .execute(params![kind.as_str(), path])?;
        Ok(())
    }

    /// Puts jobs that were running when the worker last stopped back in the
    /// queue. Returns how many there were.
    pub fn requeue_running(&self) -> Result<usize, Error> {
        self.conn
            .execute("UPDATE jobs SET running = 0 WHERE running = 1", [])
    }

    /// Jobs waiting or running.
    pub fn job_count(&self) -> Result<i64, Error> {
        self.conn
            .query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get(0))
    }

    /// What the worker has waiting or running, by kind (`index`,
    /// `variants`): how many, and the path of the oldest.
    pub fn job_summary(&self) -> Result<Vec<(String, i64, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT kind, COUNT(*), (SELECT path FROM jobs j WHERE j.kind = jobs.kind ORDER BY id LIMIT 1)
             FROM jobs GROUP BY kind ORDER BY kind",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    }

    /// Files the last scan could not read, with the reason.
    pub fn errors(&self) -> Result<Vec<(String, String)>, Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, error FROM scan_errors ORDER BY path COLLATE natsort")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// All series with a book present, in natural order of their names.
    pub fn series(&self) -> Result<Vec<Series>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path, name FROM series
             WHERE EXISTS (SELECT 1 FROM books WHERE series_id = series.id AND gone IS NULL)
             ORDER BY name COLLATE natsort, path COLLATE natsort",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Series {
                id: r.get(0)?,
                path: r.get(1)?,
                name: r.get(2)?,
            })
        })?;
        rows.collect()
    }

    /// All series with how many books each has, in natural order of their names.
    pub fn series_with_counts(&self) -> Result<Vec<(Series, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT series.id, series.path, series.name, COUNT(books.id)
             FROM series JOIN books ON books.series_id = series.id AND books.gone IS NULL
             GROUP BY series.id
             ORDER BY series.name COLLATE natsort, series.path COLLATE natsort",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                Series {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    name: r.get(2)?,
                },
                r.get(3)?,
            ))
        })?;
        rows.collect()
    }

    /// Every library with a present book, as `(folder, series count)`:
    /// `''` (the default library) first, then folders in natural order.
    /// Library settings changed in the UI.
    pub fn library_settings(&self) -> Result<Vec<crate::libraries::Settings>, Error> {
        use crate::libraries::{Direction, Kind, Settings, colour};
        let mut stmt = self.conn.prepare_cached(
            "SELECT folder, name, kind, direction, colour, widths, owner FROM libraries",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, u8>(5)?,
                r.get::<_, Option<i64>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (folder, name, kind, direction, c, widths, owner) = row?;
            out.push(Settings {
                folder,
                name,
                kind: Kind::parse(&kind).unwrap_or(Kind::Manga),
                direction: Direction::from_code(&direction).unwrap_or(Direction::RightToLeft),
                colour: colour(&c).unwrap_or(crate::libraries::COLOURS[0]),
                widths: widths & crate::variants::ALL_WIDTHS,
                owner,
            });
        }
        Ok(out)
    }

    /// Every library row's owner, by folder (`None`: shared).
    ///
    /// A deleted library has no row, but its series wait in the trash: it
    /// keeps the owner its deletion recorded, so its owner (or the admin,
    /// for a shared one) still sees them there, restores or erases them.
    /// Without it a private library's series were no one's, out of sight
    /// and never erased.
    pub fn library_owners(&self) -> Result<std::collections::HashMap<String, Option<i64>>, Error> {
        let mut owners = std::collections::HashMap::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT from_path, data FROM journal WHERE action = 'library' ORDER BY seq",
        )?;
        let deleted = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        for row in deleted {
            let (folder, data) = row?;
            let owner = data
                .and_then(|d| serde_json::from_str::<serde_json::Value>(&d).ok())
                .and_then(|d| d.get("owner").and_then(serde_json::Value::as_i64));
            owners.insert(folder, owner);
        }
        let mut stmt = self
            .conn
            .prepare_cached("SELECT folder, owner FROM libraries")?;
        for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (folder, owner) = row?;
            owners.insert(folder, owner);
        }
        Ok(owners)
    }

    /// The account a library belongs to, by id; `None`: shared. A library
    /// with no row yet is read by its folder: shared, unless in an
    /// account's folder (`~name`), which is then no one's (id 0).
    pub fn library_owner(&self, folder: &str) -> Result<Option<i64>, Error> {
        let row: Option<Option<i64>> = self
            .conn
            .query_row(
                "SELECT owner FROM libraries WHERE folder = ?1",
                [folder],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match row {
            Some(owner) => owner,
            None => crate::libraries::unrowed_owner(folder),
        })
    }

    /// Makes a row for every library that has none (the worker's job, after
    /// the intake and after changes): its settings from its folder name, at
    /// its place in library order, and its owner: the account `~name`'s
    /// folder is named after (`owner_of`, by name, then kept by id), else
    /// shared. A `~name` folder with no such account yet gets no row: no one
    /// sees it until there is one. Returns how many.
    pub fn ensure_libraries(&self, owner_of: &dyn Fn(&str) -> Option<i64>) -> Result<usize, Error> {
        let rows = self.library_settings()?;
        let mut made = 0;
        for (i, (folder, _)) in self.library_keys()?.into_iter().enumerate() {
            if rows.iter().any(|r| r.folder == folder) {
                continue;
            }
            let l = crate::libraries::Library::from_folder(&folder, i, 0);
            let owner = match crate::libraries::owner_of(&folder) {
                None => None,
                Some(name) => match owner_of(name) {
                    Some(id) => Some(id),
                    None => continue,
                },
            };
            self.conn.execute(
                "INSERT OR IGNORE INTO libraries
                   (folder, name, kind, direction, colour, change, widths, owner)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
                params![
                    folder,
                    l.name,
                    l.kind.as_str(),
                    l.direction.code(),
                    l.colour.0,
                    l.widths,
                    owner
                ],
            )?;
            made += 1;
        }
        Ok(made)
    }

    /// Makes a library (M9, wave 2c-2): its row, at `folder`, which must be
    /// free (no library and no book there). Its direction follows its kind,
    /// its colour the next in [`crate::libraries::COLOURS`]. Returns whether
    /// it was made.
    pub fn create_library(
        &self,
        folder: &str,
        name: &str,
        kind: crate::libraries::Kind,
        owner: Option<i64>,
    ) -> Result<bool, Error> {
        if self.library_taken(folder)? {
            return Ok(false);
        }
        let count: i64 = self
            .conn
            .query_row("SELECT count(*) FROM libraries", [], |r| r.get(0))?;
        let colour = crate::libraries::COLOURS[count as usize % crate::libraries::COLOURS.len()];
        let direction = kind.direction();
        self.conn.execute(
            "INSERT INTO libraries (folder, name, kind, direction, colour, change, widths, owner)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
            params![
                folder,
                name,
                kind.as_str(),
                direction.code(),
                colour.0,
                crate::variants::ALL_WIDTHS,
                owner
            ],
        )?;
        Ok(true)
    }

    /// Whether `folder` is taken: a library's, or a place books are at.
    pub fn library_taken(&self, folder: &str) -> Result<bool, Error> {
        let row: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM libraries WHERE folder = ?1)
                 OR EXISTS(SELECT 1 FROM series WHERE library = ?1)",
            [folder],
            |r| r.get(0),
        )?;
        Ok(row || self.path_taken(folder)?)
    }

    /// Removes an empty library's row: one no book is in, the trash's
    /// included (they come back to it). Returns whether it went.
    pub fn remove_library(&self, folder: &str) -> Result<bool, Error> {
        if self.library_books(folder)? > 0 {
            return Ok(false);
        }
        Ok(self
            .conn
            .execute("DELETE FROM libraries WHERE folder = ?1", [folder])?
            > 0)
    }

    /// Removes a library's row whatever it holds (a library deleted: its
    /// series sent to the trash first). Returns whether there was one.
    pub fn remove_library_row(&self, folder: &str) -> Result<bool, Error> {
        Ok(self
            .conn
            .execute("DELETE FROM libraries WHERE folder = ?1", [folder])?
            > 0)
    }

    /// Puts a deleted library's row back as it was (undo), over a row the
    /// worker made for it since (a series restored from the trash alone).
    pub fn restore_library_row(&self, l: &crate::libraries::Settings) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO libraries
               (folder, name, kind, direction, colour, change, widths, owner)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
            params![
                l.folder,
                l.name,
                l.kind.as_str(),
                l.direction.code(),
                l.colour.0,
                l.widths,
                l.owner
            ],
        )?;
        Ok(())
    }

    /// How many books are in the library `folder`, those in the trash too.
    pub fn library_books(&self, folder: &str) -> Result<i64, Error> {
        self.conn.query_row(
            "SELECT count(*) FROM books b JOIN series s ON s.id = b.series_id
             WHERE s.library = ?1
                OR (b.trash IS NOT NULL AND EXISTS (SELECT 1 FROM trash t
                    WHERE t.id = b.trash
                      AND (t.from_path = ?1 OR substr(t.from_path, 1, length(?1) + 1) = ?1 || '/')))",
            [folder],
            |r| r.get(0),
        )
    }

    /// The settings of one library, if changed in the UI.
    pub fn library_setting(
        &self,
        folder: &str,
    ) -> Result<Option<crate::libraries::Settings>, Error> {
        Ok(self
            .library_settings()?
            .into_iter()
            .find(|s| s.folder == folder))
    }

    /// Whether the library folder was taken in (M9, wave 2d): its books
    /// found and queued once, after which the catalogue alone is the
    /// library and the folder is not read again.
    pub fn intake_done(&self) -> Result<bool, Error> {
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'intake')",
            [],
            |r| r.get(0),
        )
    }

    /// Records the library folder's intake as done.
    pub fn set_intake_done(&self) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('intake', ?1)",
            [crate::accounts::now().to_string()],
        )?;
        Ok(())
    }

    /// The id of the last queued settings change applied; 0 if none.
    pub fn settings_applied(&self) -> Result<i64, Error> {
        self.conn
            .query_row("SELECT coalesce(max(change), 0) FROM libraries", [], |r| {
                r.get(0)
            })
    }

    /// Writes a queued settings change (the worker's job).
    pub fn apply_setting(&self, c: &crate::accounts::SettingChange) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO libraries (folder, name, kind, direction, colour, change, widths, owner)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (folder) DO UPDATE SET name = ?2, kind = ?3, direction = ?4,
               colour = ?5, change = ?6, widths = ?7",
            params![
                c.folder,
                c.name,
                c.kind,
                c.direction,
                c.colour,
                c.id,
                c.widths,
                // A row made here (none yet) is owned as one with none is
                // read; a setting never changes the owner.
                crate::libraries::unrowed_owner(&c.folder)
            ],
        )?;
        Ok(())
    }

    pub fn library_keys(&self) -> Result<Vec<(String, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT library, COUNT(*) FROM series
             WHERE EXISTS (SELECT 1 FROM books WHERE series_id = series.id AND gone IS NULL)
             GROUP BY library ORDER BY library <> '', library COLLATE natsort",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// The series of one library (`''`: the default one) with how many
    /// books each has, in natural order of their names.
    pub fn series_in_library(&self, library: &str) -> Result<Vec<(Series, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT series.id, series.path, series.name, COUNT(books.id)
             FROM series JOIN books ON books.series_id = series.id AND books.gone IS NULL
             WHERE series.library = ?1
             GROUP BY series.id
             ORDER BY series.name COLLATE natsort, series.path COLLATE natsort",
        )?;
        let rows = stmt.query_map([library], |r| {
            Ok((
                Series {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    name: r.get(2)?,
                },
                r.get(3)?,
            ))
        })?;
        rows.collect()
    }

    /// A book's cover: its `cover_page` (from its metadata) if it has that
    /// many pages, else its first page; with the formats of its variant
    /// `width` pixels wide made under `version`, if any.
    pub fn book_cover(
        &self,
        book_id: i64,
        width: u32,
        version: i64,
    ) -> Result<Option<Cover>, Error> {
        self.conn
            .prepare_cached(
                "SELECT pages.hash, pages.format,
                        (SELECT group_concat(v.format) FROM variants v
                         JOIN variant_pages vp ON vp.hash = v.hash AND vp.version = ?3
                         WHERE v.hash = pages.hash AND v.width = ?2),
                        (SELECT colour FROM cover_colours c WHERE c.hash = pages.hash)
                 FROM books JOIN pages ON pages.book_id = books.id
                  AND pages.number = CASE WHEN books.cover_page < books.page_count
                                          THEN books.cover_page ELSE 0 END
                 WHERE books.id = ?1",
            )?
            .query_row(params![book_id, width, version], |r| {
                let formats: Option<String> = r.get(2)?;
                Ok(Cover {
                    hash: hash_from_row(r, 0)?,
                    format: r.get(1)?,
                    variant_formats: formats
                        .map(|f| f.split(',').map(str::to_owned).collect())
                        .unwrap_or_default(),
                    colour: r.get(3)?,
                })
            })
            .optional()
    }

    /// The first present book of a series, in natural order of paths.
    pub fn first_book(&self, series_id: i64) -> Result<Option<i64>, Error> {
        self.conn
            .prepare_cached(
                "SELECT id FROM books WHERE series_id = ?1 AND gone IS NULL
                 ORDER BY path COLLATE natsort LIMIT 1",
            )?
            .query_row([series_id], |r| r.get(0))
            .optional()
    }

    /// Refills the search index from the catalogue.
    pub fn rebuild_search(&mut self) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM search;
             INSERT INTO search (name, people, genres, tags, kind, ref)
             SELECT series.name,
                    coalesce(group_concat(DISTINCT CASE WHEN t.kind IN ('author', 'publisher')
                                                   THEN t.name END), ''),
                    coalesce(group_concat(DISTINCT CASE WHEN t.kind = 'genre' THEN t.name END), ''),
                    coalesce(group_concat(DISTINCT CASE WHEN t.kind IN ('tag', 'character', 'work')
                                                   THEN t.name END), ''),
                    's', series.id
             FROM series JOIN books ON books.series_id = series.id AND books.gone IS NULL
             LEFT JOIN book_terms t ON t.book_id = books.id
             GROUP BY series.id;
             INSERT INTO search (name, people, genres, tags, kind, ref)
             SELECT CASE WHEN title <> '' THEN title ELSE name END, '', '', '', 'b', id
             FROM books WHERE gone IS NULL;",
        )?;
        tx.commit()
    }

    /// Whether the search index is empty while there are books: a catalogue
    /// just upgraded to the index, which the next scan fills.
    pub fn search_needs_filling(&self) -> Result<bool, Error> {
        self.conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM search)
                AND EXISTS (SELECT 1 FROM books WHERE gone IS NULL)",
            [],
            |r| r.get(0),
        )
    }

    /// Runs a search built by [`crate::search`]: `fts` is an FTS5 query (or
    /// none), each of `likes` a `(column, LIKE pattern)` every hit must also
    /// match (for terms too short for trigrams), all in `library` if given,
    /// and only in libraries the account `viewer` (by id) may see.
    /// Returns `(kind, id)`, best first: `'s'` for series, `'b'` for books.
    pub fn search(
        &self,
        fts: Option<&str>,
        likes: &[(&str, String)],
        library: Option<&str>,
        viewer: i64,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, Error> {
        let mut sql = String::from(
            "SELECT search.kind, search.ref FROM search
             LEFT JOIN series ON search.kind = 's' AND series.id = search.ref
             LEFT JOIN books ON search.kind = 'b' AND books.id = search.ref
             LEFT JOIN series bs ON bs.id = books.series_id
             WHERE 1",
        );
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(q) = fts {
            args.push(q.to_owned().into());
            sql.push_str(&format!(" AND search MATCH ?{}", args.len()));
        }
        for (column, pattern) in likes {
            args.push(pattern.clone().into());
            let n = args.len();
            // Only the four text columns, never the kind or id.
            let cols: &[&str] = match *column {
                "people" | "genres" | "tags" | "name" => std::slice::from_ref(column),
                _ => &["name", "people", "genres", "tags"],
            };
            let any: Vec<String> = cols
                .iter()
                .map(|c| format!("search.{c} LIKE ?{n} ESCAPE '\\'"))
                .collect();
            sql.push_str(&format!(" AND ({})", any.join(" OR ")));
        }
        if let Some(l) = library {
            args.push(l.to_owned().into());
            sql.push_str(&format!(
                " AND coalesce(series.library, bs.library) = ?{}",
                args.len()
            ));
        }
        args.push(viewer.into());
        sql.push_str(&format!(
            " AND {}",
            visible("coalesce(series.library, bs.library)", args.len())
        ));
        sql.push_str(if fts.is_some() {
            " ORDER BY search.kind DESC, rank"
        } else {
            " ORDER BY search.kind DESC, search.name COLLATE natsort"
        });
        args.push((limit as i64).into());
        sql.push_str(&format!(" LIMIT ?{}", args.len()));
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        rows.collect()
    }

    /// People, genres and tags whose name contains `pattern` (a LIKE
    /// pattern), as `(kind, name, books)`, most books first, counting only
    /// books the account `viewer` (by id) may see, in `library` if given.
    pub fn matching_terms(
        &self,
        pattern: &str,
        library: Option<&str>,
        viewer: i64,
        limit: usize,
    ) -> Result<Vec<(String, String, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT kind, name, COUNT(DISTINCT book_id) AS n FROM book_terms
             WHERE name LIKE ?1 ESCAPE '\\'
               AND EXISTS (SELECT 1 FROM books JOIN series ON series.id = books.series_id
                           WHERE books.id = book_id AND gone IS NULL AND {}
                             AND (?4 IS NULL OR series.library = ?4))
             GROUP BY kind, name ORDER BY n DESC, name COLLATE natsort LIMIT ?2",
            visible("series.library", 3)
        ))?;
        let rows = stmt.query_map(params![pattern, limit as i64, viewer, library], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect()
    }

    /// Like [`Catalog::search`], in every library the account `viewer` may
    /// see, with what a results page counts and groups by: each hit's
    /// library, its series (a book's own; a series' itself) and whether a
    /// book has a title of its own (else it was found by its file's name).
    /// Best first, series before books; at most `limit`.
    pub fn search_hits(
        &self,
        fts: Option<&str>,
        likes: &[(&str, String)],
        viewer: i64,
        limit: usize,
    ) -> Result<Vec<Hit>, Error> {
        let mut sql = String::from(
            "SELECT search.kind, search.ref, coalesce(series.library, bs.library),
                    coalesce(series.id, bs.id), coalesce(books.title, '') <> ''
             FROM search
             LEFT JOIN series ON search.kind = 's' AND series.id = search.ref
             LEFT JOIN books ON search.kind = 'b' AND books.id = search.ref
             LEFT JOIN series bs ON bs.id = books.series_id
             WHERE coalesce(series.id, bs.id) IS NOT NULL",
        );
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(q) = fts {
            args.push(q.to_owned().into());
            sql.push_str(&format!(" AND search MATCH ?{}", args.len()));
        }
        for (column, pattern) in likes {
            args.push(pattern.clone().into());
            let n = args.len();
            let cols: &[&str] = match *column {
                "people" | "genres" | "tags" | "name" => std::slice::from_ref(column),
                _ => &["name", "people", "genres", "tags"],
            };
            let any: Vec<String> = cols
                .iter()
                .map(|c| format!("search.{c} LIKE ?{n} ESCAPE '\\'"))
                .collect();
            sql.push_str(&format!(" AND ({})", any.join(" OR ")));
        }
        args.push(viewer.into());
        sql.push_str(&format!(
            " AND {}",
            visible("coalesce(series.library, bs.library)", args.len())
        ));
        sql.push_str(if fts.is_some() {
            " ORDER BY search.kind DESC, rank"
        } else {
            " ORDER BY search.kind DESC, search.name COLLATE natsort"
        });
        args.push((limit as i64).into());
        sql.push_str(&format!(" LIMIT ?{}", args.len()));
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok(Hit {
                series: r.get::<_, String>(0)? == "s",
                id: r.get(1)?,
                library: r.get(2)?,
                series_id: r.get(3)?,
                titled: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// What a book found by a search shows: its name, title, number and
    /// kind, length, path and when it came in, and its series' name.
    pub fn found_book(&self, id: i64) -> Result<Option<FoundBook>, Error> {
        self.conn
            .prepare_cached(
                "SELECT b.id, b.series_id, s.name, b.path, b.name, b.title, b.number, b.kind,
                        b.page_count, b.added,
                        EXISTS (SELECT 1 FROM chapters WHERE book_id = b.id)
                 FROM books b JOIN series s ON s.id = b.series_id
                 WHERE b.id = ?1 AND b.gone IS NULL",
            )?
            .query_row([id], |r| {
                Ok(FoundBook {
                    id: r.get(0)?,
                    series_id: r.get(1)?,
                    series: r.get(2)?,
                    path: r.get(3)?,
                    name: r.get(4)?,
                    title: r.get(5)?,
                    number: r.get(6)?,
                    kind: r.get(7)?,
                    pages: r.get(8)?,
                    added: r.get(9)?,
                    text: r.get(10)?,
                })
            })
            .optional()
    }

    /// Every series of a library (or of one of its collections) with what its
    /// table row shows but people and genres ([`Catalog::series_terms`]),
    /// in natural order of names.
    pub fn series_rows(
        &self,
        library: &str,
        collection: Option<&str>,
    ) -> Result<Vec<SeriesRow>, Error> {
        let mut stmt = self.conn.prepare_cached(
            // Book counts in one pass over books, then the series in index
            // order (series_names): no sort of every name through the
            // natsort collation on each request.
            "WITH b AS MATERIALIZED (
                 SELECT series_id, COUNT(*) AS n, SUM(page_count) AS pages, MIN(added) AS added,
                        MAX(added) AS latest
                 FROM books WHERE gone IS NULL GROUP BY series_id)
             SELECT s.id, s.path, s.name, b.n, b.pages, b.added, b.latest
             FROM series s JOIN b ON b.series_id = s.id
             WHERE s.library = ?1 AND (?2 IS NULL OR s.collection = ?2)
             ORDER BY s.name COLLATE natsort, s.path COLLATE natsort",
        )?;
        let rows = stmt.query_map(params![library, collection], |r| {
            Ok(SeriesRow {
                series: Series {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    name: r.get(2)?,
                },
                books: r.get(3)?,
                pages: r.get(4)?,
                added: r.get(5)?,
                latest: r.get(6)?,
                authors: String::new(),
                genres: String::new(),
            })
        })?;
        rows.collect()
    }

    /// The books among `ids` that are present, as `(id, series id, pages,
    /// path)`: what a reading position needs to say how far it is.
    pub fn books_brief(&self, ids: &[i64]) -> Result<Vec<(i64, i64, i64, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, series_id, page_count, path FROM books WHERE id = ?1 AND gone IS NULL",
        )?;
        let mut out = Vec::with_capacity(ids.len());
        for &id in ids {
            if let Some(row) = stmt
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .optional()?
            {
                out.push(row);
            }
        }
        Ok(out)
    }

    /// Fills in each row's first two authors and first three genres.
    pub fn series_terms(&self, rows: &mut [SeriesRow]) -> Result<(), Error> {
        for row in rows {
            (row.authors, row.genres) = self.terms(row.series.id)?;
        }
        Ok(())
    }

    /// What a series' page says about it, from its books' details: its
    /// summary (the first book's that has one, in natural order), and
    /// its authors and genres, each in the order they were first given.
    pub fn series_about(&self, series_id: i64) -> Result<SeriesAbout, Error> {
        let summary = self
            .conn
            .prepare_cached(
                "SELECT summary FROM books WHERE series_id = ?1 AND gone IS NULL AND summary <> ''
                 ORDER BY path COLLATE natsort LIMIT 1",
            )?
            .query_row([series_id], |r| r.get::<_, String>(0))
            .optional()?
            .unwrap_or_default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT t.name FROM book_terms t JOIN books b ON b.id = t.book_id
             WHERE b.series_id = ?1 AND b.gone IS NULL AND t.kind = ?2
             GROUP BY t.name ORDER BY MIN(t.pos), MIN(b.path COLLATE natsort), t.name LIMIT ?3",
        )?;
        let mut list = |kind: &str, limit: i64| -> Result<Vec<String>, Error> {
            stmt.query_map(params![series_id, kind, limit], |r| r.get::<_, String>(0))?
                .collect()
        };
        Ok(SeriesAbout {
            summary,
            authors: list("author", 3)?,
            genres: list("genre", 8)?,
        })
    }

    /// Each present book of a series: its number and kind (`volume`,
    /// `chapter`), as its details have them.
    pub fn book_numbers(
        &self,
        series_id: i64,
    ) -> Result<std::collections::HashMap<i64, BookNumber>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, number, kind FROM books WHERE series_id = ?1 AND gone IS NULL",
        )?;
        let rows = stmt.query_map([series_id], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        rows.collect()
    }

    /// The series with a present book by `author`, but `except`, as `(id,
    /// path, name, books)` in natural order of names: at most `limit`.
    pub fn series_by_author(
        &self,
        author: &str,
        except: i64,
        limit: i64,
    ) -> Result<Vec<(i64, String, String, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, s.path, s.name,
                    (SELECT COUNT(*) FROM books WHERE series_id = s.id AND gone IS NULL)
             FROM series s
             WHERE s.id <> ?2 AND s.id IN (
                 SELECT b.series_id FROM book_terms t JOIN books b ON b.id = t.book_id
                 WHERE t.kind = 'author' AND t.name = ?1 AND b.gone IS NULL)
             ORDER BY s.name COLLATE natsort, s.path COLLATE natsort LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![author, except, limit], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        rows.collect()
    }

    /// A series' first two authors and first three genres, each
    /// comma-separated.
    pub fn terms(&self, series_id: i64) -> Result<(String, String), Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT t.name FROM book_terms t JOIN books b ON b.id = t.book_id
             WHERE b.series_id = ?1 AND b.gone IS NULL AND t.kind = ?2
             GROUP BY t.name ORDER BY MIN(t.pos), t.name LIMIT ?3",
        )?;
        let mut list = |kind: &str, limit: i64| -> Result<String, Error> {
            let names = stmt
                .query_map(params![series_id, kind, limit], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(names.join(", "))
        };
        Ok((list("author", 2)?, list("genre", 3)?))
    }

    /// The collections of a library, as `(name, series, books, first
    /// series' id)`, in natural order of names.
    pub fn collections(&self, library: &str) -> Result<Vec<(String, i64, i64, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT collection, COUNT(*), SUM(n), MIN(CASE WHEN rn = 1 THEN id END) FROM (
                 SELECT series.id, series.collection,
                        (SELECT COUNT(*) FROM books WHERE series_id = series.id AND gone IS NULL) AS n,
                        ROW_NUMBER() OVER (PARTITION BY series.collection
                            ORDER BY series.name COLLATE natsort, series.path COLLATE natsort) AS rn
                 FROM series
                 WHERE series.library = ?1 AND series.collection <> ''
                   AND EXISTS (SELECT 1 FROM books WHERE series_id = series.id AND gone IS NULL))
             GROUP BY collection ORDER BY collection COLLATE natsort",
        )?;
        let rows = stmt.query_map([library], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        rows.collect()
    }

    /// The bytes of a collection's present books.
    pub fn collection_size(&self, library: &str, collection: &str) -> Result<u64, Error> {
        self.conn
            .prepare_cached(
                "SELECT COALESCE(SUM(b.size), 0) FROM series s
                 JOIN books b ON b.series_id = s.id AND b.gone IS NULL
                 WHERE s.library = ?1 AND s.collection = ?2",
            )?
            .query_row([library, collection], |r| r.get::<_, i64>(0))
            .map(|n| n.max(0) as u64)
    }

    /// The bytes of each library's present books, by folder.
    pub fn library_sizes(&self) -> Result<std::collections::HashMap<String, u64>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.library, COALESCE(SUM(b.size), 0) FROM series s
             JOIN books b ON b.series_id = s.id AND b.gone IS NULL
             GROUP BY s.library",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))
        })?;
        rows.collect()
    }

    pub fn series_by_id(&self, id: i64) -> Result<Option<Series>, Error> {
        self.conn
            .prepare_cached("SELECT id, path, name FROM series WHERE id = ?1")?
            .query_row([id], |r| {
                Ok(Series {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    name: r.get(2)?,
                })
            })
            .optional()
    }

    pub fn book(&self, id: i64) -> Result<Option<Book>, Error> {
        self.conn
            .prepare_cached(
                "SELECT id, series_id, path, name, page_count, added, size, folder = path,
                        EXISTS (SELECT 1 FROM chapters WHERE book_id = books.id) FROM books
                 WHERE id = ?1 AND gone IS NULL",
            )?
            .query_row([id], |r| {
                Ok(Book {
                    id: r.get(0)?,
                    series_id: r.get(1)?,
                    path: r.get(2)?,
                    name: r.get(3)?,
                    page_count: r.get(4)?,
                    added: r.get(5)?,
                    size: r.get::<_, i64>(6)? as u64,
                    photos: r.get(7)?,
                    text: r.get(8)?,
                })
            })
            .optional()
    }

    /// A book, present or not (in the trash, say).
    pub fn book_any(&self, id: i64) -> Result<Option<Book>, Error> {
        self.conn
            .prepare_cached(
                "SELECT id, series_id, path, name, page_count, added, size, folder = path,
                        EXISTS (SELECT 1 FROM chapters WHERE book_id = books.id) FROM books
                 WHERE id = ?1",
            )?
            .query_row([id], |r| {
                Ok(Book {
                    id: r.get(0)?,
                    series_id: r.get(1)?,
                    path: r.get(2)?,
                    name: r.get(3)?,
                    page_count: r.get(4)?,
                    added: r.get(5)?,
                    size: r.get::<_, i64>(6)? as u64,
                    photos: r.get(7)?,
                    text: r.get(8)?,
                })
            })
            .optional()
    }

    /// The books of a series, in natural order of their file names.
    pub fn books(&self, series_id: i64) -> Result<Vec<Book>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, series_id, path, name, page_count, added, size, folder = path,
                        EXISTS (SELECT 1 FROM chapters WHERE book_id = books.id) FROM books
             WHERE series_id = ?1 AND gone IS NULL ORDER BY path COLLATE natsort",
        )?;
        let rows = stmt.query_map([series_id], |r| {
            Ok(Book {
                id: r.get(0)?,
                series_id: r.get(1)?,
                path: r.get(2)?,
                name: r.get(3)?,
                page_count: r.get(4)?,
                added: r.get(5)?,
                size: r.get::<_, i64>(6)? as u64,
                photos: r.get(7)?,
                text: r.get(8)?,
            })
        })?;
        rows.collect()
    }

    /// The pages of a book, in reading order.
    pub fn pages(&self, book_id: i64) -> Result<Vec<Page>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT number, hash, format, length, offset, file, width, height FROM pages
             WHERE book_id = ?1 ORDER BY number",
        )?;
        let rows = stmt.query_map([book_id], |r| {
            Ok(Page {
                number: r.get(0)?,
                hash: hash_from_row(r, 1)?,
                format: r.get(2)?,
                length: r.get::<_, i64>(3)? as u64,
                offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                file: r.get(5)?,
                size: match (r.get::<_, Option<u32>>(6)?, r.get::<_, Option<u32>>(7)?) {
                    (Some(width), Some(height)) => Some(Size { width, height }),
                    _ => None,
                },
            })
        })?;
        rows.collect()
    }

    /// One chapter of an EPUB, 0-based.
    pub fn chapter(&self, book_id: i64, number: i64) -> Result<Option<Chapter>, Error> {
        self.conn
            .prepare_cached(
                "SELECT number, hash, length, title FROM chapters WHERE book_id = ?1 AND number = ?2",
            )?
            .query_row(params![book_id, number], |r| {
                Ok(Chapter {
                    number: r.get(0)?,
                    hash: hash_from_row(r, 1)?,
                    length: r.get::<_, i64>(2)? as u64,
                    title: r.get(3)?,
                })
            })
            .optional()
    }

    /// An EPUB's chapters' lengths (bytes of their cleaned text), in
    /// reading order.
    pub fn chapter_lengths(&self, book_id: i64) -> Result<Vec<u64>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT length FROM chapters WHERE book_id = ?1 ORDER BY number")?;
        let rows = stmt.query_map([book_id], |r| Ok(r.get::<_, i64>(0)?.max(0) as u64))?;
        rows.collect()
    }

    /// An EPUB's contents, in order.
    pub fn toc(&self, book_id: i64) -> Result<Vec<TocRow>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT level, title, chapter, anchor FROM toc WHERE book_id = ?1 ORDER BY pos",
        )?;
        let rows = stmt.query_map([book_id], |r| {
            Ok(TocRow {
                level: r.get(0)?,
                title: r.get(1)?,
                chapter: r.get(2)?,
                anchor: r.get(3)?,
            })
        })?;
        rows.collect()
    }

    /// A book's videos, in order (M10).
    pub fn videos_of(&self, book: i64) -> Result<Vec<Video>, Error> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {VIDEO_COLUMNS} FROM videos WHERE book_id = ?1 ORDER BY number"
        ))?;
        let rows = stmt.query_map([book], video_from_row)?;
        rows.collect()
    }

    /// Replaces a book's videos (its file was written again: their offsets moved).
    pub fn set_videos(&mut self, book: i64, videos: &[Video]) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM videos WHERE book_id = ?1", [book])?;
        insert_videos(&tx, book, videos)?;
        tx.commit()
    }

    /// The books holding a video with this hash, and where to read it in
    /// each, those inside an archive first.
    pub fn video_by_hash(&self, hash: &blake3::Hash) -> Result<Vec<(i64, PageLocation)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT books.id, COALESCE(videos.file, books.path), videos.format, videos.length,
                    videos.offset, books.original, books.original_ext
             FROM videos JOIN books ON books.id = videos.book_id AND books.gone IS NULL
             WHERE videos.hash = ?1 ORDER BY videos.offset IS NULL, books.id",
        )?;
        let rows = stmt.query_map([hash.as_bytes()], |r| {
            Ok((
                r.get(0)?,
                PageLocation {
                    book_path: r.get(1)?,
                    format: r.get(2)?,
                    length: r.get::<_, i64>(3)? as u64,
                    offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                    original: original_from_row(r, 5)?,
                },
            ))
        })?;
        rows.collect()
    }

    /// A photo folder's videos still read from their own files:
    /// `(number, hash, format, file)`.
    pub fn videos_in_files(
        &self,
        book: i64,
    ) -> Result<Vec<(i64, blake3::Hash, String, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT number, hash, format, file FROM videos
             WHERE book_id = ?1 AND file IS NOT NULL AND offset IS NOT NULL ORDER BY number",
        )?;
        let rows = stmt.query_map([book], |r| {
            Ok((r.get(0)?, hash_from_row(r, 1)?, r.get(2)?, r.get(3)?))
        })?;
        rows.collect()
    }

    /// A photo folder's video now in the blob store.
    pub fn set_video_stored(&self, book: i64, number: i64) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE videos SET offset = NULL WHERE book_id = ?1 AND number = ?2",
            [book, number],
        )?;
        Ok(())
    }

    /// Where to read a page with this hash, preferring one inside an archive.
    pub fn page_by_hash(&self, hash: &blake3::Hash) -> Result<Option<PageLocation>, Error> {
        self.conn
            .prepare_cached(
                "SELECT COALESCE(pages.file, books.path), pages.format, pages.length, pages.offset,
                        books.original, books.original_ext
                 FROM pages JOIN books ON books.id = pages.book_id AND books.gone IS NULL
                 WHERE pages.hash = ?1 ORDER BY pages.offset IS NULL LIMIT 1",
            )?
            .query_row([hash.as_bytes()], |r| {
                Ok(PageLocation {
                    book_path: r.get(0)?,
                    format: r.get(1)?,
                    length: r.get::<_, i64>(2)? as u64,
                    offset: r.get::<_, Option<i64>>(3)?.map(|o| o as u64),
                    original: original_from_row(r, 4)?,
                })
            })
            .optional()
    }

    /// Up to `limit` cover pages of present books whose colour is not taken
    /// yet, with where their bytes are.
    pub fn covers_lacking_colour(
        &self,
        limit: usize,
    ) -> Result<Vec<(blake3::Hash, PageLocation)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT pages.hash FROM books JOIN pages ON pages.book_id = books.id
              AND pages.number = CASE WHEN books.cover_page < books.page_count
                                      THEN books.cover_page ELSE 0 END
             WHERE books.gone IS NULL
               AND NOT EXISTS (SELECT 1 FROM cover_colours c WHERE c.hash = pages.hash)
             LIMIT ?1",
        )?;
        let hashes = stmt
            .query_map([limit as i64], |r| hash_from_row(r, 0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(hashes.len());
        for h in hashes {
            if let Some(place) = self.page_by_hash(&h)? {
                out.push((h, place));
            }
        }
        Ok(out)
    }

    /// Keeps a cover page's colour (`None`: it could not be taken; not
    /// tried again).
    pub fn set_cover_colour(&self, hash: &blake3::Hash, colour: Option<&str>) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO cover_colours (hash, colour) VALUES (?1, ?2)
             ON CONFLICT (hash) DO UPDATE SET colour = excluded.colour",
            params![hash.as_bytes(), colour],
        )?;
        Ok(())
    }

    /// What a book is called where it is read on, if it is present.
    pub fn book_label(&self, id: i64) -> Result<Option<BookLabel>, Error> {
        self.conn
            .prepare_cached(
                "SELECT name, number, kind, page_count FROM books WHERE id = ?1 AND gone IS NULL",
            )?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()
    }

    /// Queues a variants job for every present book with a page that lacks
    /// variants made with `version` and may need some: wider than
    /// `min_width`, or of unknown size. Returns how many were queued.
    pub fn queue_missing_variants(&self, version: i64, min_width: u32) -> Result<usize, Error> {
        self.conn.execute(
            "INSERT INTO jobs (kind, path)
             SELECT 'variants', books.path FROM books
             JOIN pages ON pages.book_id = books.id
             LEFT JOIN variant_pages v ON v.hash = pages.hash AND v.version = ?1
             WHERE books.gone IS NULL AND v.hash IS NULL
               AND (pages.width IS NULL OR pages.width > ?2)
             GROUP BY books.id ORDER BY books.id
             ON CONFLICT (kind, path) DO NOTHING",
            params![version, min_width],
        )
    }

    /// Queues a variants job for each present book with a page whose
    /// variants, made with `version`, include a `from`-wide JPEG but nothing
    /// `width` wide: pages made before that width was. Returns how many.
    pub fn queue_missing_width(&self, version: i64, from: u32, width: u32) -> Result<usize, Error> {
        self.conn.execute(
            &format!(
                "INSERT INTO jobs (kind, path)
                 SELECT 'variants', books.path {LACKING_WIDTH}
                 GROUP BY books.id ORDER BY books.id
                 ON CONFLICT (kind, path) DO NOTHING"
            ),
            params![version, from, width],
        )
    }

    /// The pages of the present book at `path` lacking a `width`-wide
    /// variant (see [`Catalog::queue_missing_width`]), each content once.
    pub fn pages_lacking_width(
        &self,
        path: &str,
        version: i64,
        from: u32,
        width: u32,
    ) -> Result<Vec<blake3::Hash>, Error> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT pages.hash, MIN(pages.number) AS first {LACKING_WIDTH}
             AND books.path = ?4 GROUP BY pages.hash ORDER BY first"
        ))?;
        let rows = stmt.query_map(params![version, from, width, path], |r| hash_from_row(r, 0))?;
        rows.collect()
    }

    /// Adds variants to a page (`(width, height, format, length)`; their
    /// blobs already written), keeping those it has.
    pub fn add_variants(
        &mut self,
        hash: &blake3::Hash,
        variants: &[(u32, u32, &str, u64)],
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT OR REPLACE INTO variants (hash, width, format, height, length)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for &(width, height, format, length) in variants {
                insert.execute(params![
                    hash.as_bytes(),
                    width,
                    format,
                    height,
                    length as i64
                ])?;
            }
        }
        tx.commit()
    }

    /// Queues a variants job for each present book with a page whose
    /// variants, made with `version`, were not tried in the format `bit`:
    /// pages made before that format was. Returns how many.
    pub fn queue_missing_format(
        &self,
        version: i64,
        min_width: u32,
        bit: u8,
    ) -> Result<usize, Error> {
        self.conn.execute(
            &format!(
                "INSERT INTO jobs (kind, path)
                 SELECT 'variants', books.path {LACKING_FORMAT}
                 GROUP BY books.id ORDER BY books.id
                 ON CONFLICT (kind, path) DO NOTHING"
            ),
            params![version, min_width, bit],
        )
    }

    /// The pages of the present book at `path` whose variants were not
    /// tried in the format `bit` (see [`Catalog::queue_missing_format`]),
    /// each content once, in reading order.
    pub fn pages_lacking_format(
        &self,
        path: &str,
        version: i64,
        min_width: u32,
        bit: u8,
    ) -> Result<Vec<(blake3::Hash, PageLocation)>, Error> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT pages.hash, COALESCE(pages.file, books.path), pages.format, pages.length,
                    pages.offset, books.original, books.original_ext, MIN(pages.number) AS first {LACKING_FORMAT}
             AND books.path = ?4 GROUP BY pages.hash ORDER BY first"
        ))?;
        let rows = stmt.query_map(params![version, min_width, bit, path], |r| {
            Ok((
                hash_from_row(r, 0)?,
                PageLocation {
                    book_path: r.get(1)?,
                    format: r.get(2)?,
                    length: r.get::<_, i64>(3)? as u64,
                    offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                    original: original_from_row(r, 5)?,
                },
            ))
        })?;
        rows.collect()
    }

    /// The widths (bits of `variants::width_bit`) a page's variants are
    /// wanted at: those of every library with a present book that has it.
    /// All of them for a page in no present book.
    pub fn wanted_widths(&self, hash: &blake3::Hash) -> Result<u8, Error> {
        let w: Option<u8> = self
            .conn
            .prepare_cached(&format!(
                "SELECT {WANTED_WIDTHS} FROM pages WHERE hash = ?1 LIMIT 1"
            ))?
            .query_row([hash.as_bytes()], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(w.unwrap_or(crate::variants::ALL_WIDTHS))
    }

    /// Queues a variants job for each present book with a page whose
    /// variants were made for other widths than its libraries want now.
    /// Cheap when no library's widths were ever changed. Returns how many.
    pub fn queue_other_widths(&self, version: i64, min_width: u32) -> Result<usize, Error> {
        let changed: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM libraries WHERE widths <> 7)
                 OR EXISTS (SELECT 1 FROM variant_pages WHERE widths <> 7)",
            [],
            |r| r.get(0),
        )?;
        if !changed {
            return Ok(0);
        }
        self.conn.execute(
            &format!(
                "INSERT INTO jobs (kind, path)
                 SELECT 'variants', books.path {}
                 GROUP BY books.id ORDER BY books.id
                 ON CONFLICT (kind, path) DO NOTHING",
                other_widths()
            ),
            params![version, min_width],
        )
    }

    /// The pages of the present book at `path` made for other widths than
    /// wanted (see [`Catalog::queue_other_widths`]), each content once, with
    /// the formats they were made in, the widths made for and the widths
    /// wanted.
    pub fn pages_with_other_widths(
        &self,
        path: &str,
        version: i64,
        min_width: u32,
    ) -> Result<Vec<OtherWidths>, Error> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT pages.hash, COALESCE(pages.file, books.path), pages.format, pages.length,
                    pages.offset, books.original, books.original_ext, MIN(pages.number) AS first, v.formats, v.widths, {WANTED_WIDTHS}
             {} AND books.path = ?3 GROUP BY pages.hash ORDER BY first",
            other_widths()
        ))?;
        let rows = stmt.query_map(params![version, min_width, path], |r| {
            Ok((
                hash_from_row(r, 0)?,
                PageLocation {
                    book_path: r.get(1)?,
                    format: r.get(2)?,
                    length: r.get::<_, i64>(3)? as u64,
                    offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                    original: original_from_row(r, 5)?,
                },
                r.get(8)?,
                r.get(9)?,
                r.get::<_, Option<u8>>(10)?
                    .unwrap_or(crate::variants::ALL_WIDTHS),
            ))
        })?;
        rows.collect()
    }

    /// Removes a page's variants `width` wide (in every format), keeping
    /// the others. Their blobs are the caller's to remove.
    pub fn remove_width(&mut self, hash: &blake3::Hash, width: u32) -> Result<(), Error> {
        self.conn.execute(
            "DELETE FROM variants WHERE hash = ?1 AND width = ?2",
            params![hash.as_bytes(), width],
        )?;
        Ok(())
    }

    /// Records the widths a page's variants are made for now.
    pub fn set_widths(&mut self, hash: &blake3::Hash, widths: u8) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE variant_pages SET widths = ?2 WHERE hash = ?1",
            params![hash.as_bytes(), widths],
        )?;
        Ok(())
    }

    /// The widths a page's variants were made for (bits of
    /// `variants::width_bit`), if they were made.
    pub fn made_widths(&self, hash: &blake3::Hash) -> Result<Option<u8>, Error> {
        self.conn
            .prepare_cached("SELECT widths FROM variant_pages WHERE hash = ?1")?
            .query_row([hash.as_bytes()], |r| r.get(0))
            .optional()
    }

    /// Records that a page's variants were tried in the formats `bits` too.
    pub fn add_formats(&mut self, hash: &blake3::Hash, bits: u8) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE variant_pages SET formats = formats | ?2 WHERE hash = ?1",
            params![hash.as_bytes(), bits],
        )?;
        Ok(())
    }

    /// The pages of the present book at `path` that lack variants made with
    /// `version` and may need some (see [`Catalog::queue_missing_variants`]),
    /// each page content once, in reading order.
    pub fn pages_lacking_variants(
        &self,
        path: &str,
        version: i64,
        min_width: u32,
    ) -> Result<Vec<(blake3::Hash, PageLocation)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT pages.hash, COALESCE(pages.file, books.path), pages.format, pages.length,
                    pages.offset, books.original, books.original_ext, MIN(pages.number) AS first
             FROM books JOIN pages ON pages.book_id = books.id
             LEFT JOIN variant_pages v ON v.hash = pages.hash AND v.version = ?2
             WHERE books.path = ?1 AND books.gone IS NULL AND v.hash IS NULL
               AND (pages.width IS NULL OR pages.width > ?3)
             GROUP BY pages.hash ORDER BY first",
        )?;
        let rows = stmt.query_map(params![path, version, min_width], |r| {
            Ok((
                hash_from_row(r, 0)?,
                PageLocation {
                    book_path: r.get(1)?,
                    format: r.get(2)?,
                    length: r.get::<_, i64>(3)? as u64,
                    offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                    original: original_from_row(r, 5)?,
                },
            ))
        })?;
        rows.collect()
    }

    /// What the blob store keeps for the books the catalogue knows, in the
    /// library or the trash: `(own, made)`. `own`: hashes whose blob itself
    /// is needed (originals, EPUB chapters, pages read from the blob store
    /// rather than from inside their book's file). `made`: every page's
    /// hash, whose variants (`<hash>.<width>.v<n>.<format>`) are needed.
    pub fn used_hashes(&self) -> Result<(Hashes, Hashes), Error> {
        let set = |sql: &str| -> Result<Hashes, Error> {
            let mut stmt = self.conn.prepare(sql)?;
            let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
            let mut out = Hashes::new();
            for h in rows {
                if let Ok(h) = <[u8; 32]>::try_from(h?.as_slice()) {
                    out.insert(h);
                }
            }
            Ok(out)
        };
        Ok((
            set("SELECT original FROM books WHERE original IS NOT NULL
                 UNION SELECT hash FROM pages WHERE offset IS NULL OR file IS NOT NULL
                 UNION SELECT hash FROM videos WHERE offset IS NULL OR file IS NOT NULL
                 UNION SELECT hash FROM chapters
                 UNION SELECT original FROM kept_originals
                 UNION SELECT hash FROM kept_pages WHERE offset IS NULL OR file IS NOT NULL
                 UNION SELECT hash FROM convert_pages WHERE hash IS NOT NULL")?,
            set("SELECT hash FROM pages")?,
        ))
    }

    /// The hashes whose blob the catalogue says is in the store now (for
    /// `koma scrub`): as [`Catalog::used_hashes`]' `own`, less the pages
    /// and videos of a photo folder still read from their file.
    pub fn stored_hashes(&self) -> Result<Hashes, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT original FROM books WHERE original IS NOT NULL
             UNION SELECT hash FROM pages WHERE offset IS NULL
             UNION SELECT hash FROM videos WHERE offset IS NULL
             UNION SELECT hash FROM chapters
             UNION SELECT original FROM kept_originals
             UNION SELECT hash FROM kept_pages WHERE offset IS NULL
             UNION SELECT hash FROM convert_pages WHERE hash IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Hashes::new();
        for h in rows {
            if let Ok(h) = <[u8; 32]>::try_from(h?.as_slice()) {
                out.insert(h);
            }
        }
        Ok(out)
    }

    /// The books whose bytes include the blob `hash`, in the library or the
    /// trash: as their original (now or kept from before a conversion), a
    /// page, a video or a chapter. `(id, path)` each, by id.
    pub fn books_using(&self, hash: &[u8; 32]) -> Result<Vec<(i64, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path FROM books WHERE id IN (
                 SELECT id FROM books WHERE original = ?1
                 UNION SELECT book_id FROM pages WHERE hash = ?1
                 UNION SELECT book_id FROM videos WHERE hash = ?1
                 UNION SELECT book_id FROM chapters WHERE hash = ?1
                 UNION SELECT book_id FROM kept_originals WHERE original = ?1
                 UNION SELECT book_id FROM kept_pages WHERE hash = ?1
                 UNION SELECT book_id FROM convert_pages WHERE hash = ?1)
             ORDER BY id",
        )?;
        stmt.query_map([&hash[..]], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    /// Forgets the variants of pages no book has any more (their files go
    /// with [`crate::blobs::free_unused`]).
    pub fn forget_unused_variants(&self) -> Result<(), Error> {
        self.conn.execute_batch(
            "DELETE FROM variants WHERE hash NOT IN (SELECT hash FROM pages);
             DELETE FROM variant_pages WHERE hash NOT IN (SELECT hash FROM pages);
             DELETE FROM variant_failures WHERE hash NOT IN (SELECT hash FROM pages);",
        )
    }

    /// A book's original in the blob store, `<hash>.<ext>`, if stored.
    pub fn original(&self, book: i64) -> Result<Option<(blake3::Hash, String)>, Error> {
        self.conn
            .query_row(
                "SELECT original, original_ext FROM books WHERE id = ?1",
                [book],
                |r| original_from_row(r, 0),
            )
            .optional()
            .map(Option::flatten)
    }

    /// Records that a book's file is in the blob store, as `<hash>.<ext>`,
    /// with its CRC-32.
    pub fn set_original(
        &self,
        book: i64,
        hash: &blake3::Hash,
        ext: &str,
        crc: u32,
    ) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE books SET original = ?2, original_ext = ?3, original_crc = ?4 WHERE id = ?1",
            params![book, hash.as_bytes(), ext, crc],
        )?;
        Ok(())
    }

    /// A book's original's CRC-32, if known.
    pub fn original_crc(&self, book: i64) -> Result<Option<u32>, Error> {
        self.conn
            .query_row(
                "SELECT original_crc FROM books WHERE id = ?1",
                [book],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
    }

    /// Books stored before their CRC-32 was kept: `(id, hash, ext)`.
    pub fn originals_lacking_crc(&self) -> Result<Vec<(i64, blake3::Hash, String)>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, original, original_ext FROM books
             WHERE original IS NOT NULL AND original_crc IS NULL ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, original_from_row(r, 1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            if let (id, Some((hash, ext))) = row? {
                out.push((id, hash, ext));
            }
        }
        Ok(out)
    }

    /// Records a stored original's CRC-32.
    pub fn set_original_crc(&self, book: i64, crc: u32) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE books SET original_crc = ?2 WHERE id = ?1",
            params![book, crc],
        )?;
        Ok(())
    }

    /// Records that a photo folder's page is in the blob store, as its own
    /// blob (`<hash>.<format>`), no longer read from its image file. `file`
    /// stays: it names the image (a download, a takeout).
    pub fn set_page_stored(&self, book: i64, number: i64) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE pages SET offset = NULL WHERE book_id = ?1 AND number = ?2",
            params![book, number],
        )?;
        Ok(())
    }

    /// Present books that may not all be in the blob store yet: those with
    /// no original (an archive not stored yet, or a photo folder, which has
    /// none: the caller tells them apart on disk), and photo folders with a
    /// page still read from its image. `(id, path)` each.
    pub fn books_lacking_blobs(&self) -> Result<Vec<(i64, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path FROM books b WHERE gone IS NULL AND trash IS NULL AND (
                 original IS NULL
                 OR EXISTS (SELECT 1 FROM pages p WHERE p.book_id = b.id
                            AND p.file IS NOT NULL AND p.offset IS NOT NULL))
             ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// A photo folder's pages still read from their image files: `(number,
    /// hash, format, file)` each.
    pub fn pages_in_files(
        &self,
        book: i64,
    ) -> Result<Vec<(i64, blake3::Hash, String, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT number, hash, format, file FROM pages
             WHERE book_id = ?1 AND file IS NOT NULL AND offset IS NOT NULL ORDER BY number",
        )?;
        let rows = stmt.query_map([book], |r| {
            Ok((r.get(0)?, hash_from_row(r, 1)?, r.get(2)?, r.get(3)?))
        })?;
        rows.collect()
    }

    /// The series in the private libraries of the account `owner` (by id),
    /// with a present book outside the trash: their ids, how many libraries
    /// they are in, and their books' bytes.
    pub fn owned_series(&self, owner: i64) -> Result<(Vec<i64>, usize, u64), Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, s.library, SUM(b.size) FROM series s
             JOIN books b ON b.series_id = s.id AND b.gone IS NULL AND b.trash IS NULL
             WHERE s.library IN (SELECT folder FROM libraries WHERE owner = ?1)
             GROUP BY s.id ORDER BY s.library, s.id",
        )?;
        let rows: Vec<(i64, String, i64)> = stmt
            .query_map([owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut libraries: Vec<&str> = rows.iter().map(|(_, l, _)| l.as_str()).collect();
        libraries.dedup();
        Ok((
            rows.iter().map(|(id, ..)| *id).collect(),
            libraries.len(),
            rows.iter().map(|(.., size)| *size.max(&0) as u64).sum(),
        ))
    }

    /// A page's pixels (width times height), if its size is known: what
    /// decoding it will take (`variants::run_job`).
    pub fn page_pixels(&self, hash: &blake3::Hash) -> Result<Option<u64>, Error> {
        self.conn
            .prepare_cached("SELECT MAX(width * height) FROM pages WHERE hash = ?1")?
            .query_row([hash.as_bytes()], |r| r.get::<_, Option<i64>>(0))
            .map(|p| p.map(|p| p.max(0) as u64))
    }

    /// Records a page's variants (`(width, height, format, length)`; their
    /// blobs already written), made with `version` in `formats` (bits of
    /// `variants::Format::bit`) for `widths` (bits of `variants::width_bit`),
    /// replacing any it had. `error` says why a page has none.
    pub fn store_variants(
        &mut self,
        hash: &blake3::Hash,
        version: i64,
        (formats, widths): (u8, u8),
        variants: &[(u32, u32, &str, u64)],
        error: Option<&str>,
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM variants WHERE hash = ?1", [hash.as_bytes()])?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO variants (hash, width, format, height, length)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for &(width, height, format, length) in variants {
                insert.execute(params![
                    hash.as_bytes(),
                    width,
                    format,
                    height,
                    length as i64
                ])?;
            }
        }
        tx.execute(
            "INSERT INTO variant_pages (hash, version, error, formats, widths)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (hash) DO UPDATE SET version = excluded.version, error = excluded.error,
                                              formats = excluded.formats, widths = excluded.widths",
            params![hash.as_bytes(), version, error, formats, widths],
        )?;
        // A failure is counted, to be tried again later
        // ([`Catalog::retry_failed_pages`]); a format not decoded is not.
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

    /// Forgets the failures of pages whose copies are to be tried again,
    /// so the next look for pages lacking copies takes them: each failure
    /// after 1, 2, 4 and 8 days, then no more; failures from before they
    /// were counted at once; every failure if `all` (the admin asked). Not
    /// pages of a format Koma-1 does not decode. Returns how many.
    pub fn retry_failed_pages(&self, now: i64, all: bool) -> Result<usize, Error> {
        self.conn.execute(
            &format!(
                "DELETE FROM variant_pages WHERE error IS NOT NULL AND error NOT LIKE '{UNSUPPORTED}%'
                   AND (?2 OR hash NOT IN (SELECT hash FROM variant_failures)
                        OR hash IN (SELECT hash FROM variant_failures
                                    WHERE tries < 5 AND at + 86400 * (1 << (tries - 1)) <= ?1))"
            ),
            params![now, all],
        )
    }

    /// Where the page copies of present books stand ([`CopyStatus`]).
    pub fn copy_status(&self, version: i64, min_width: u32) -> Result<CopyStatus, Error> {
        let (pages, made, waiting, failed, unsupported, narrow) = self.conn.query_row(
            &format!(
                "SELECT count(*), COALESCE(SUM(v.hash IS NOT NULL AND v.error IS NULL), 0),
                   COALESCE(SUM(v.hash IS NULL AND (p.width IS NULL OR p.width > ?2)), 0),
                   COALESCE(SUM(v.error IS NOT NULL AND v.error NOT LIKE '{UNSUPPORTED}%'), 0),
                   COALESCE(SUM(v.error LIKE '{UNSUPPORTED}%'), 0),
                   COALESCE(SUM(v.hash IS NULL AND p.width <= ?2), 0)
                 FROM (SELECT DISTINCT pages.hash, pages.width FROM pages
                       JOIN books ON books.id = pages.book_id WHERE books.gone IS NULL) p
                 LEFT JOIN variant_pages v ON v.hash = p.hash AND v.version = ?1"
            ),
            params![version, min_width],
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
            "SELECT v.error, count(*) FROM variant_pages v
             WHERE v.error IS NOT NULL AND v.version = ?1 AND v.hash IN
               (SELECT pages.hash FROM pages JOIN books ON books.id = pages.book_id
                WHERE books.gone IS NULL)
             GROUP BY v.error ORDER BY count(*) DESC LIMIT 8",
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

    /// The version a page's variants were made with, if they were.
    pub fn variants_version(&self, hash: &blake3::Hash) -> Result<Option<i64>, Error> {
        self.conn
            .query_row(
                "SELECT version FROM variant_pages WHERE hash = ?1",
                [hash.as_bytes()],
                |r| r.get(0),
            )
            .optional()
    }

    /// How many page contents have their variants made with `version`.
    pub fn variant_page_count(&self, version: i64) -> Result<i64, Error> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM variant_pages WHERE version = ?1",
            [version],
            |r| r.get(0),
        )
    }

    /// One page of a book by its 0-based number.
    pub fn page(&self, book_id: i64, number: i64) -> Result<Option<Page>, Error> {
        self.conn
            .prepare_cached(
                "SELECT number, hash, format, length, offset, file, width, height FROM pages
                 WHERE book_id = ?1 AND number = ?2",
            )?
            .query_row(params![book_id, number], |r| {
                Ok(Page {
                    number: r.get(0)?,
                    hash: hash_from_row(r, 1)?,
                    format: r.get(2)?,
                    length: r.get::<_, i64>(3)? as u64,
                    offset: r.get::<_, Option<i64>>(4)?.map(|o| o as u64),
                    file: r.get(5)?,
                    size: match (r.get::<_, Option<u32>>(6)?, r.get::<_, Option<u32>>(7)?) {
                        (Some(width), Some(height)) => Some(Size { width, height }),
                        _ => None,
                    },
                })
            })
            .optional()
    }

    /// One page's variants made with `version`, as `(width, format)`.
    pub fn page_variants(
        &self,
        hash: &blake3::Hash,
        version: i64,
    ) -> Result<Vec<(u32, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT variants.width, variants.format FROM variants
             JOIN variant_pages vp ON vp.hash = variants.hash AND vp.version = ?2
             WHERE variants.hash = ?1 ORDER BY variants.width, variants.format",
        )?;
        let rows = stmt.query_map(params![hash.as_bytes(), version], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        rows.collect()
    }

    /// A book's own reading direction (`"rtl"`, `"ltr"`), if its metadata
    /// gives one.
    pub fn book_direction(&self, book_id: i64) -> Result<Option<String>, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT direction FROM books WHERE id = ?1")?
            .query_row([book_id], |r| r.get(0))
            .optional()?
            .flatten())
    }

    /// A book's language as its metadata gives it (`''` if it does not).
    pub fn book_language(&self, book_id: i64) -> Result<String, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT language FROM books WHERE id = ?1")?
            .query_row([book_id], |r| r.get(0))
            .optional()?
            .unwrap_or_default())
    }

    /// The variants of every page of a book made with `version`, as
    /// `(page number, width, format)`, by page then width.
    pub fn book_variants(
        &self,
        book_id: i64,
        version: i64,
    ) -> Result<Vec<(i64, u32, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT pages.number, variants.width, variants.format FROM pages
             JOIN variants ON variants.hash = pages.hash
             JOIN variant_pages vp ON vp.hash = pages.hash AND vp.version = ?2
             WHERE pages.book_id = ?1
             ORDER BY pages.number, variants.width, variants.format",
        )?;
        let rows = stmt.query_map(params![book_id, version], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect()
    }

    /// The variants of a page, as `(width, height, format)`, narrowest first.
    pub fn variants_of(&self, hash: &blake3::Hash) -> Result<Vec<(u32, u32, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT width, height, format FROM variants WHERE hash = ?1 ORDER BY width, format",
        )?;
        let rows = stmt.query_map([hash.as_bytes()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    }

    /// Whether a page of a present book has this variant, made with `version`.
    pub fn has_variant(
        &self,
        hash: &blake3::Hash,
        width: u32,
        version: i64,
        format: &str,
    ) -> Result<bool, Error> {
        self.conn
            .prepare_cached(
                "SELECT 1 FROM variants
                 JOIN variant_pages v ON v.hash = variants.hash AND v.version = ?3
                 WHERE variants.hash = ?1 AND variants.width = ?2 AND variants.format = ?4
                   AND EXISTS (SELECT 1 FROM pages JOIN books ON books.id = pages.book_id
                               WHERE pages.hash = ?1 AND books.gone IS NULL)",
            )?
            .query_row(params![hash.as_bytes(), width, version, format], |_| Ok(()))
            .optional()
            .map(|r| r.is_some())
    }
}

/// What a job does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    /// Index a book file: hash and locate its pages.
    Index,
    /// Make the variants of a book's pages that lack them.
    Variants,
}

impl JobKind {
    fn as_str(self) -> &'static str {
        match self {
            JobKind::Index => "index",
            JobKind::Variants => "variants",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "index" => Some(JobKind::Index),
            "variants" => Some(JobKind::Variants),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: i64,
    pub kind: JobKind,
    pub path: String,
    /// How many times it has been claimed, this time included.
    pub attempts: i64,
}

/// The id of the series at `path`, made if needed. `moving` is the book
/// being placed and the series it was in: if no other present book is left
/// there, that series moves to `path` with its id (a series folder renamed or
/// moved outside Koma-1), unless `path` already has a series.
pub(crate) fn place_in_series(
    tx: &rusqlite::Transaction<'_>,
    path: &str,
    name: &str,
    moving: Option<(i64, i64)>,
) -> Result<i64, Error> {
    let existing: Option<i64> = tx
        .query_row("SELECT id FROM series WHERE path = ?1", [path], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(id) = existing {
        let old: String =
            tx.query_row("SELECT name FROM series WHERE id = ?1", [id], |r| r.get(0))?;
        tx.execute(
            "UPDATE series SET name = ?2 WHERE id = ?1",
            params![id, series_name(&old, name)],
        )?;
        return Ok(id);
    }
    if let Some((book, series)) = moving {
        let others: i64 = tx.query_row(
            "SELECT COUNT(*) FROM books WHERE series_id = ?1 AND id != ?2 AND gone IS NULL",
            params![series, book],
            |r| r.get(0),
        )?;
        if others == 0 {
            tx.execute(
                "UPDATE series SET path = ?2, name = ?3 WHERE id = ?1",
                params![series, path, name],
            )?;
            return Ok(series);
        }
    }
    tx.execute(
        "INSERT INTO series (path, name) VALUES (?1, ?2)",
        params![path, name],
    )?;
    Ok(tx.last_insert_rowid())
}

/// The name a series shows when its books name it differently: books loose
/// in the root group by their name without case (`starfall academy v03.cbz`
/// joins `Starfall Academy - Ch. 01.cbz`). The best-capitalised spelling wins,
/// then the first in order, so the name doesn't depend on scan order.
fn series_name<'a>(a: &'a str, b: &'a str) -> &'a str {
    let capitals = |s: &str| s.chars().filter(|c| c.is_uppercase()).count();
    match capitals(a).cmp(&capitals(b)).then_with(|| b.cmp(a)) {
        std::cmp::Ordering::Less => b,
        _ => a,
    }
}

pub(crate) fn prune_series(tx: &rusqlite::Transaction<'_>) -> Result<(), Error> {
    tx.execute(
        "DELETE FROM series WHERE id NOT IN (SELECT series_id FROM books)",
        [],
    )?;
    Ok(())
}

pub(crate) fn hash_from_row(r: &rusqlite::Row<'_>, i: usize) -> Result<blake3::Hash, Error> {
    let bytes: [u8; 32] = r.get(i)?;
    Ok(blake3::Hash::from_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::series_name;

    #[test]
    fn temporary_tables_stay_in_memory() {
        // The image has no /tmp: a temporary file would fail.
        let dir = std::env::temp_dir().join(format!("koma-temp-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("koma.db");
        for c in [
            super::Catalog::open(&db).unwrap(),
            super::Catalog::open_read_only(&db).unwrap(),
        ] {
            let store: i64 = c
                .conn
                .pragma_query_value(None, "temp_store", |r| r.get(0))
                .unwrap();
            assert_eq!(store, 2, "MEMORY");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn series_name_does_not_depend_on_order() {
        for (a, b) in [
            ("starfall academy", "Starfall Academy"),
            ("Starfall academy", "starfall Academy"),
            ("Starfall", "Starfall"),
        ] {
            assert_eq!(series_name(a, b), series_name(b, a), "{a} / {b}");
        }
        assert_eq!(
            series_name("starfall academy", "Starfall Academy"),
            "Starfall Academy"
        );
    }
}
