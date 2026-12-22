//! Page copies end to end: the worker makes them after indexing, once per
//! page content, picks up where it stopped (or was killed), follows the
//! libraries' screen copy setting, and `koma serve` serves them at their
//! immutable URLs.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use koma::blobs::BlobStore;
use koma::catalog::{Catalog, JobKind};
use koma::copies::{self, CopyRef, Kind, Screen, VERSION};
use koma::scan::{Check, discover, run_jobs, walk as scan};
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn temp_root(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "koma-copies-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    root
}

/// A gray page of `width` x `height`, different for every `seed`: grain
/// over a gradient, as a scan has, so that its copies are smaller than it.
fn grain(width: u32, height: u32, seed: u32) -> Vec<u8> {
    png::gray(width, height, |x, y| {
        let mut h = x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b) ^ seed;
        h ^= h >> 15;
        h = h.wrapping_mul(0x2c1b_3c6d);
        h ^= h >> 12;
        ((x + y) / 16 % 192) as u8 + (h % 48) as u8
    })
}

/// A page big enough for a thumbnail and a cover, no screen copy.
fn big_page(seed: u32) -> Vec<u8> {
    grain(1200, 1700, seed)
}

/// A colour JPEG page.
fn colour_jpeg(w: u16, h: u16) -> Vec<u8> {
    let mut rgb = Vec::new();
    for y in 0..u32::from(h) {
        for x in 0..u32::from(w) {
            rgb.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 90]);
        }
    }
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 90)
        .encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb)
        .unwrap();
    out
}

fn cbz(path: &Path, pages: &[Vec<u8>], compression: Compression) {
    let mut z = ZipWriter::new();
    for (n, p) in pages.iter().enumerate() {
        let ext = if p.starts_with(b"\x89PNG") {
            "png"
        } else if p.get(4..12) == Some(b"ftypavif") {
            "avif"
        } else {
            "jpg"
        };
        z.add(&format!("{:03}.{ext}", n + 1), p, compression);
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// Starfall v01 (stored): pages 1 and 2 big, page 3 small.
/// Starfall v02 (deflated, so its pages are blobs): page 2 of v01 again
/// (its cover), and a colour JPEG.
/// Mirelle Set (photo folder): a big page.
/// Five page contents; covers: v01's page 1, the shared page, Mirelle's.
fn library(root: &Path) -> PathBuf {
    let lib = root.join("library");
    let shared = big_page(2);
    cbz(
        &lib.join("Starfall/Starfall v01.cbz"),
        &[big_page(1), shared.clone(), png::page(60, 90, 3)],
        Compression::Stored,
    );
    cbz(
        &lib.join("Starfall/Starfall v02.cbz"),
        &[shared, colour_jpeg(1000, 1500)],
        Compression::Deflated,
    );
    fs::create_dir_all(lib.join("Mirelle Set")).unwrap();
    fs::write(lib.join("Mirelle Set/cover.png"), big_page(4)).unwrap();
    lib
}

/// Every page of every present book: `(book path, page)`.
fn all_pages(catalog: &Catalog) -> Vec<(String, koma::catalog::Page)> {
    let mut out = Vec::new();
    for series in catalog.series().unwrap() {
        for book in catalog.books(series.id).unwrap() {
            for page in catalog.pages(book.id).unwrap() {
                out.push((book.path.clone(), page));
            }
        }
    }
    out
}

/// Every page content once.
fn contents(catalog: &Catalog) -> Vec<koma::catalog::Page> {
    let mut pages: Vec<_> = all_pages(catalog).into_iter().map(|(_, p)| p).collect();
    pages.sort_by_key(|p| *p.hash.as_bytes());
    pages.dedup_by_key(|p| p.hash);
    pages
}

/// An image's size from its header.
fn size_of(bytes: &[u8]) -> (u32, u32) {
    let s = koma::archive::size::read_size(bytes, 0, bytes.len() as u64).unwrap();
    (s.width, s.height)
}

fn db(data: &Path) -> PathBuf {
    data.join("koma.db")
}

/// Page contents whose copies are done, read through a second connection
/// as another process would.
fn copy_pages_done(db: &Path) -> i64 {
    Catalog::open_read_only(db)
        .and_then(|c| c.copy_page_count(VERSION))
        .unwrap_or(0)
}

/// Books in the catalogue, through a second connection.
fn books_indexed(db: &Path) -> i64 {
    Catalog::open_read_only(db)
        .and_then(|c| c.series_with_counts())
        .map(|s| s.iter().map(|(_, n)| n).sum())
        .unwrap_or(0)
}

/// Every copy of a page is in its files (AVIF and JPEG for covers and
/// thumbnails, JPEG for screen copies), at its size, and its length is
/// theirs.
fn check_files(catalog: &Catalog, blobs: &BlobStore, hash: &blake3::Hash) {
    for (kind, w, h) in catalog.copies_of(hash).unwrap() {
        let formats = copies::formats(kind, VERSION);
        let want: &[&str] = if kind == Kind::Screen {
            &["jpg"]
        } else {
            &["avif", "jpg"]
        };
        assert_eq!(formats, want, "{}", kind.name());
        for format in formats {
            let bytes = fs::read(blobs.copy_path(hash, kind, w, format)).unwrap();
            assert_eq!(size_of(&bytes), (w, h), "{} {format}", kind.name());
            match *format {
                "jpg" => assert!(bytes.starts_with(&[0xff, 0xd8, 0xff]), "{}", kind.name()),
                _ => assert_eq!(&bytes[4..12], b"ftypavif", "{}", kind.name()),
            }
        }
    }
}

/// A page's copies, in a fixed order.
fn sorted(mut c: Vec<(Kind, u32, u32)>) -> Vec<(Kind, u32, u32)> {
    c.sort_by_key(|(k, w, _)| (k.name(), *w));
    c
}

#[test]
fn every_page_gets_its_copies_once() {
    let root = temp_root("once");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();

    let report = scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(report.indexed, 3);
    // Five page contents, the shared one once; the small one has none, but
    // is done too.
    assert_eq!(report.variant_pages, 5);
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), 5);
    assert_eq!(catalog.job_count().unwrap(), 0);

    let blobs = BlobStore::new(&data);
    for (path, page) in all_pages(&catalog) {
        let size = page.size.unwrap();
        let got = sorted(catalog.copies_of(&page.hash).unwrap());
        // The covers fill 600 x 900, the thumbnails 240 x 360; nothing is
        // over 3000, so no screen copy. Every 1200 wide page is a cover.
        let want = match size.width {
            60 => vec![],
            1000 => vec![(Kind::Thumb, 240, 360)],
            1200 => vec![(Kind::Cover, 635, 900), (Kind::Thumb, 254, 360)],
            _ => unreachable!("{path} {}", page.number),
        };
        assert_eq!(got, want, "{path} page {}", page.number);
        check_files(&catalog, &blobs, &page.hash);
    }

    // Nothing left to do.
    let again = scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(again.variant_pages, 0);
    let _ = fs::remove_dir_all(&root);
}

/// Covers and thumbnails are made whatever their bytes: a page whose own
/// file is tiny (a flat page) still gets them, so grids never decode whole
/// pages. Only a screen copy has to be smaller (`copies::from_pixels`).
#[test]
fn covers_and_thumbnails_are_made_even_for_tiny_files() {
    let root = temp_root("tiny");
    let lib = root.join("library");
    let flat = koma_fixtures::png::gray(1200, 1800, |_, _| 255);
    cbz(
        &lib.join("Starfall/Starfall v01.cbz"),
        std::slice::from_ref(&flat),
        Compression::Stored,
    );
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    scan(&lib, &data, &mut catalog).unwrap();
    let blobs = BlobStore::new(&data);
    let (_, page) = all_pages(&catalog).into_iter().next().unwrap();
    assert_eq!(page.length, flat.len() as u64);
    assert_eq!(
        sorted(catalog.copies_of(&page.hash).unwrap()),
        [(Kind::Cover, 600, 900), (Kind::Thumb, 240, 360)]
    );
    check_files(&catalog, &blobs, &page.hash);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_new_version_makes_every_page_again_and_removes_the_old_files() {
    let root = temp_root("version");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    scan(&lib, &data, &mut catalog).unwrap();

    // As if made by the version before (1: JPEGs only): the JPEGs under its
    // name, no AVIF.
    let (old, blobs) = (1, BlobStore::new(&data));
    let mut files = 0;
    for page in contents(&catalog) {
        for (kind, w, _) in catalog.copies_of(&page.hash).unwrap() {
            let now = blobs.copy_path(&page.hash, kind, w, "jpg");
            fs::rename(&now, blobs.copy_path_of(&page.hash, kind, w, old, "jpg")).unwrap();
            fs::remove_file(blobs.copy_path(&page.hash, kind, w, "avif")).unwrap();
            files += 1;
        }
    }
    assert_eq!(files, 7);
    rusqlite::Connection::open(db(&data))
        .unwrap()
        .execute("UPDATE copy_pages SET version = ?1", [old])
        .unwrap();
    let count = |version: i64| -> usize {
        let suffix = format!(".c{version}.jpg");
        walk(&data.join("blobs"))
            .iter()
            .filter(|p| p.to_string_lossy().ends_with(&suffix))
            .count()
    };
    assert_eq!(count(old), files);

    // Meanwhile pages show the copies they have, under the old version.
    for page in contents(&catalog) {
        if let Some(t) = catalog
            .copies_of(&page.hash)
            .unwrap()
            .iter()
            .find(|c| c.0 == Kind::Thumb)
        {
            let src = copies::Src::of(&page.hash, Kind::Thumb, t.1, old);
            assert!(src.avif.is_none() && src.url.ends_with(&format!(".c{old}.jpg")));
        }
    }
    // The sweep keeps them while they are served.
    koma::blobs::free_unused(&data, &catalog);
    assert_eq!(count(old), files);

    // The next pass makes each page again under this version, and leaves
    // no file of the old one.
    let report = scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(report.variant_pages, 5);
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), 5);
    assert_eq!(count(old), 0);
    assert_eq!(count(VERSION), files);
    for page in contents(&catalog) {
        check_files(&catalog, &blobs, &page.hash);
    }
    let _ = fs::remove_dir_all(&root);
}

/// Every file under `dir`.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// A catalogue of schema 26, before page copies: the old chain's tables,
/// with a 720 JPEG copy of each of `pages` (its file written too), and no
/// tables of this one.
fn back_to_schema_26(data: &Path, pages: &[blake3::Hash]) {
    let conn = rusqlite::Connection::open(db(data)).unwrap();
    conn.execute_batch(
        "DROP TABLE copies;
         DROP TABLE copy_pages;
         DROP TABLE old_copies;
         CREATE TABLE variants (hash BLOB NOT NULL, width INTEGER NOT NULL,
             format TEXT NOT NULL, height INTEGER NOT NULL, length INTEGER NOT NULL,
             PRIMARY KEY (hash, width, format)) WITHOUT ROWID;
         CREATE TABLE variant_pages (hash BLOB PRIMARY KEY, version INTEGER NOT NULL,
             error TEXT, formats INTEGER NOT NULL DEFAULT 3,
             widths INTEGER NOT NULL DEFAULT 7) WITHOUT ROWID;
         INSERT INTO variant_failures (hash, tries, at) VALUES (x'00', 2, 0);
         PRAGMA user_version = 26;",
    )
    .unwrap();
    let blobs = BlobStore::new(data);
    for hash in pages {
        conn.execute(
            "INSERT INTO variants VALUES (?1, 720, 'jpg', 1020, 1000)",
            [hash.as_bytes()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO variant_pages (hash, version) VALUES (?1, 5)",
            [hash.as_bytes()],
        )
        .unwrap();
        fs::write(blobs.variant_path(hash, 720, 5, "jpg"), b"an old copy").unwrap();
    }
}

#[test]
fn covers_show_the_old_copies_until_the_new_ones_are_made() {
    let root = temp_root("schema-26");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    scan(&lib, &data, &mut catalog).unwrap();
    let series = catalog.series().unwrap();
    let mut books = Vec::new();
    for s in &series {
        books.extend(catalog.books(s.id).unwrap());
    }
    let covers: Vec<_> = books
        .iter()
        .map(|b| catalog.book_cover(b.id).unwrap().unwrap().hash)
        .collect();
    drop(catalog);
    back_to_schema_26(&data, &covers);

    // The upgrade lists the old copies, and covers show them meanwhile.
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), 0);
    for b in &books {
        let cover = catalog.book_cover(b.id).unwrap().unwrap();
        assert_eq!(
            cover.copy,
            Some(CopyRef::Old {
                width: 720,
                version: 5,
                format: "jpg".into()
            })
        );
        assert_eq!(
            copies::cover_src(&cover),
            copies::Src::only(format!("/p/{}.720.v5.jpg", cover.hash.to_hex()))
        );
    }

    // Every page gets its new copies, and covers show theirs.
    let report = scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(report.variant_pages, 5);
    for b in &books {
        let cover = catalog.book_cover(b.id).unwrap().unwrap();
        assert_eq!(
            cover.copy,
            Some(CopyRef::New {
                kind: Kind::Cover,
                width: 635,
                version: VERSION
            })
        );
    }
    let _ = fs::remove_dir_all(&root);
}

/// The covers of every present book, and the catalogue taken back to
/// schema 26 with an old 720 JPEG copy of each, then upgraded.
fn upgraded_from_26(lib: &Path, data: &Path) -> (Catalog, Vec<blake3::Hash>) {
    let mut catalog = Catalog::open(&db(data)).unwrap();
    scan(lib, data, &mut catalog).unwrap();
    let mut covers = Vec::new();
    for s in catalog.series().unwrap() {
        for b in catalog.books(s.id).unwrap() {
            covers.push(catalog.book_cover(b.id).unwrap().unwrap().hash);
        }
    }
    covers.sort_by_key(|h| *h.as_bytes());
    covers.dedup();
    drop(catalog);
    back_to_schema_26(data, &covers);
    (Catalog::open(&db(data)).unwrap(), covers)
}

#[test]
fn old_copies_go_once_their_pages_have_new_ones() {
    let root = temp_root("old-gone");
    let lib = library(&root);
    let data = root.join("data");
    let (mut catalog, covers) = upgraded_from_26(&lib, &data);
    assert_eq!(covers.len(), 3);
    let blobs = BlobStore::new(&data);
    let old = |hash: &blake3::Hash| blobs.variant_path(hash, 720, 5, "jpg");
    // Listed with their lengths, for the Storage page.
    assert_eq!(catalog.old_copies_left().unwrap(), (3, 3000));

    // One page could not be made (as if its decoder failed): it keeps its
    // old copy, still shown in its place. The others' go.
    let failed = covers[0];
    catalog
        .store_copies(
            &failed,
            VERSION,
            (Screen::default(), true),
            &[],
            Some("cannot decode"),
        )
        .unwrap();
    let report = scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(report.variant_pages, 4);
    assert_eq!(catalog.old_copies_left().unwrap(), (1, 1000));
    assert!(old(&failed).exists());
    assert!(catalog.has_old_copy(&failed, 720, 5, "jpg").unwrap());
    for hash in &covers[1..] {
        assert!(!old(hash).exists());
        assert!(!catalog.has_old_copy(hash, 720, 5, "jpg").unwrap());
        // Their new cover and thumbnail are there.
        let kinds: Vec<Kind> = sorted(catalog.copies_of(hash).unwrap())
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(kinds, [Kind::Cover, Kind::Thumb]);
        check_files(&catalog, &blobs, hash);
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_sweep_keeps_only_the_copies_still_wanted() {
    let root = temp_root("sweep");
    let lib = library(&root);
    let data = root.join("data");
    let (mut catalog, covers) = upgraded_from_26(&lib, &data);
    scan(&lib, &data, &mut catalog).unwrap();
    let blobs = BlobStore::new(&data);
    let page = covers[0];

    // Left by a kill, or by an older Koma-1: a copy of another version, an
    // old-style copy no longer listed, and one listed again.
    let other_version = blobs.copy_path_of(&page, Kind::Thumb, 254, VERSION - 1, "jpg");
    let unlisted = blobs.variant_path(&page, 1080, 5, "webp");
    let listed = blobs.variant_path(&covers[1], 720, 5, "jpg");
    for f in [&other_version, &unlisted, &listed] {
        fs::write(f, b"left over").unwrap();
    }
    rusqlite::Connection::open(db(&data))
        .unwrap()
        .execute(
            "INSERT INTO old_copies (hash, width, version, format) VALUES (?1, 720, 5, 'jpg')",
            [covers[1].as_bytes()],
        )
        .unwrap();

    koma::blobs::free_unused(&data, &catalog);
    assert!(!other_version.exists());
    assert!(!unlisted.exists());
    assert!(listed.exists());
    // The copies wanted stay.
    for hash in &covers {
        check_files(&catalog, &blobs, hash);
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn schema_27_gets_old_copies_lengths_and_forgets_estimate_samples() {
    let root = temp_root("schema-27");
    let data = root.join("data");
    let catalog = Catalog::open(&db(&data)).unwrap();
    drop(catalog);
    let conn = rusqlite::Connection::open(db(&data)).unwrap();
    conn.execute_batch(
        "DROP TABLE old_copies;
         CREATE TABLE old_copies (hash BLOB NOT NULL, width INTEGER NOT NULL,
             version INTEGER NOT NULL, format TEXT NOT NULL,
             PRIMARY KEY (hash, width, format)) WITHOUT ROWID;
         INSERT INTO old_copies VALUES (x'00', 720, 5, 'jpg');
         CREATE TABLE convert_samples (hash BLOB NOT NULL, preset TEXT NOT NULL,
             after BLOB, format TEXT, length INTEGER NOT NULL, ms INTEGER NOT NULL,
             at INTEGER NOT NULL, PRIMARY KEY (hash, preset)) WITHOUT ROWID;
         INSERT INTO convert_samples VALUES (x'00', 'default', NULL, NULL, 10, 900, 0);
         INSERT INTO convert_samples VALUES (x'00', 'lossless', NULL, NULL, 10, 30, 0);
         PRAGMA user_version = 27;",
    )
    .unwrap();
    drop(conn);

    // Listed before lengths were kept: counted, of unknown size.
    let catalog = Catalog::open(&db(&data)).unwrap();
    assert_eq!(catalog.old_copies_left().unwrap(), (1, 0));
    drop(catalog);
    let version: i64 = rusqlite::Connection::open(db(&data))
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 33);
    // Estimate samples gave way to bits per pixel and a preview: forgotten.
    assert!(!has_table(&data, "convert_samples"));
    let _ = fs::remove_dir_all(&root);
}

fn has_table(data: &Path, name: &str) -> bool {
    rusqlite::Connection::open(db(data))
        .unwrap()
        .query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |r| r.get(0),
        )
        .unwrap()
}

/// A colour AVIF page, as a converter or a shop would make it.
fn colour_avif(w: usize, h: usize) -> Vec<u8> {
    let mut px = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[(x % 256) as u8, 30, (y % 256) as u8]);
        }
    }
    koma_avif::encode(&px, w as u32, h as u32, false, 100, 10).unwrap()
}

/// The colour taken for the cover page `hash`: none if not tried, `Some(None)`
/// if it could not be.
fn cover_colour(db: &Path, hash: &blake3::Hash) -> Option<Option<String>> {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.query_row(
        "SELECT colour FROM cover_colours WHERE hash = ?1",
        [hash.as_bytes()],
        |r| r.get(0),
    )
    .ok()
}

#[test]
fn avif_pages_get_copies_and_their_cover_a_colour() {
    let root = temp_root("avif-pages");
    let lib = root.join("library");
    cbz(
        &lib.join("Moonforge/Moonforge v01.cbz"),
        &[colour_avif(1000, 1500), colour_avif(900, 1350)],
        Compression::Stored,
    );
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    let report = scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(report.variant_pages, 2);
    let blobs = BlobStore::new(&data);
    let pages = all_pages(&catalog);
    let first = sorted(catalog.copies_of(&pages[0].1.hash).unwrap());
    assert_eq!(
        first,
        [(Kind::Cover, 600, 900), (Kind::Thumb, 240, 360)],
        "the cover's"
    );
    let second = catalog.copies_of(&pages[1].1.hash).unwrap();
    assert_eq!(second, [(Kind::Thumb, 240, 360)]);
    for (_, page) in &pages {
        check_files(&catalog, &blobs, &page.hash);
    }
    let cover = &pages[0].1.hash;
    let colour = cover_colour(&db(&data), cover).unwrap().unwrap();
    assert!(colour.starts_with('#') && colour.len() == 7, "{colour}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn copies_wait_for_indexing() {
    let root = temp_root("order");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    scan(&lib, &data, &mut catalog).unwrap();

    // A copies job already waiting, then a new book: the book is indexed first.
    catalog
        .enqueue(JobKind::Variants, "Starfall/Starfall v01.cbz")
        .unwrap();
    cbz(
        &lib.join("Starfall/Starfall v03.cbz"),
        &[big_page(9)],
        Compression::Stored,
    );
    discover(&lib, &mut catalog, Check::Files).unwrap();
    assert_eq!(catalog.claim_job().unwrap().unwrap().kind, JobKind::Index);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_next_book_is_taken_on_only_when_it_is_next_and_fresh() {
    let root = temp_root("next");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let catalog = Catalog::open(&db(&data)).unwrap();
    // Nothing queued: nothing to take on.
    assert_eq!(catalog.claim_next_copies_job().unwrap(), None);

    // An index job waiting comes first, even behind the book being made.
    catalog
        .enqueue(JobKind::Variants, "Starfall/a.cbz")
        .unwrap();
    catalog.enqueue(JobKind::Index, "Moonforge/b.cbz").unwrap();
    assert_eq!(catalog.claim_next_copies_job().unwrap(), None);
    assert_eq!(catalog.claim_job().unwrap().unwrap().kind, JobKind::Index);

    // A fresh copies job next: taken on, and claimed (not handed out again).
    let (id, path) = catalog.claim_next_copies_job().unwrap().unwrap();
    assert_eq!(path, "Starfall/a.cbz");
    assert_eq!(catalog.claim_next_copies_job().unwrap(), None);

    // One the worker died on (tried before) is made alone, page by page.
    catalog.release_job(id).unwrap();
    let job = catalog.claim_job().unwrap().unwrap();
    catalog.requeue_running().unwrap();
    assert_eq!(job.attempts, 1);
    assert_eq!(catalog.claim_next_copies_job().unwrap(), None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_stop_between_pages_keeps_what_is_done() {
    let root = temp_root("stop");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();

    // Index only, then queue v01's copies alone (three pages) and stop
    // once one is done: the order books are found in depends on the file
    // system, so the test picks the book itself. Pages are made several at
    // once, so others may be under way by then: they are finished, and
    // kept, before the job stops.
    let mut report = discover(&lib, &mut catalog, Check::Files).unwrap();
    let db_path = db(&data);
    run_jobs(&lib, &data, &mut catalog, &mut report, &|| {
        books_indexed(&db_path) == 3
    })
    .unwrap();
    assert_eq!(report.indexed, 3);
    catalog
        .enqueue(JobKind::Variants, "Starfall/Starfall v01.cbz")
        .unwrap();
    let mut report = discover(&lib, &mut catalog, Check::Files).unwrap();
    run_jobs(&lib, &data, &mut catalog, &mut report, &|| {
        copy_pages_done(&db_path) >= 1
    })
    .unwrap();
    let first = report.variant_pages;
    assert!((1..=3).contains(&first), "{first}");
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), first as i64);
    if first < 3 {
        // v01's job is back in the queue, its attempt not counted.
        assert_eq!(catalog.job_count().unwrap(), 1);
        let job = catalog.claim_job().unwrap().unwrap();
        assert_eq!(job.kind, JobKind::Variants);
        assert_eq!(job.path, "Starfall/Starfall v01.cbz");
        assert_eq!(job.attempts, 1);
        catalog.requeue_running().unwrap();
    }

    let mut rest = discover(&lib, &mut catalog, Check::Files).unwrap();
    run_jobs(&lib, &data, &mut catalog, &mut rest, &|| false).unwrap();
    // What v01 had left, then Mirelle Set's page and v02's JPEG; the page
    // v02 shares with v01 is done by then. Nothing is made twice.
    assert_eq!(first + rest.variant_pages, 5);
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), 5);
    assert_eq!(catalog.job_count().unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_page_that_kills_the_worker_each_time_is_given_up_alone() {
    let root = temp_root("give-up");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();

    // Index only: stop once the three books are in.
    let mut report = discover(&lib, &mut catalog, Check::Files).unwrap();
    let db_path = db(&data);
    run_jobs(&lib, &data, &mut catalog, &mut report, &|| {
        books_indexed(&db_path) == 3
    })
    .unwrap();
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), 0);

    // The worker died on v01's copies as many times as it may: only its
    // job is queued, as if Mirelle Set were done.
    catalog
        .enqueue(JobKind::Variants, "Starfall/Starfall v01.cbz")
        .unwrap();
    for _ in 0..koma::catalog::MAX_ATTEMPTS {
        let job = catalog.claim_job().unwrap().unwrap();
        assert_eq!(job.path, "Starfall/Starfall v01.cbz");
        catalog.requeue_running().unwrap();
    }
    let mut report = discover(&lib, &mut catalog, Check::Files).unwrap();
    run_jobs(&lib, &data, &mut catalog, &mut report, &|| false).unwrap();

    // Its first page is given up; its second, and every other book, done.
    let pages: Vec<_> = all_pages(&catalog)
        .into_iter()
        .filter(|(p, _)| p.ends_with("v01.cbz"))
        .map(|(_, p)| p)
        .collect();
    assert!(catalog.copies_of(&pages[0].hash).unwrap().is_empty());
    assert_eq!(
        sorted(catalog.copies_of(&pages[1].hash).unwrap()),
        [(Kind::Cover, 635, 900), (Kind::Thumb, 254, 360)]
    );
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), 5);
    assert_eq!(catalog.job_count().unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}

/// The M2 exit check: kill `koma worker` (SIGKILL, no chance to tidy up)
/// in the middle of making copies, start it again, and it finishes, with
/// nothing redone but the pages it was on.
#[test]
fn killing_the_worker_mid_job_then_restarting_finishes_cleanly() {
    let root = temp_root("kill");
    // The library in the data folder, where koma looks.
    let lib = root.join("data/library");
    let pages: Vec<Vec<u8>> = (0..12).map(|n| grain(780, 1100, 100 + n)).collect();
    cbz(
        &lib.join("Starfall/Starfall v01.cbz"),
        &pages,
        Compression::Deflated,
    );
    let data = root.join("data");
    let db_path = db(&data);
    let koma = env!("CARGO_BIN_EXE_koma");
    let args = |cmd: &str| {
        let mut c = Command::new(koma);
        c.arg(cmd).arg("--data").arg(&data);
        c.stdout(Stdio::null()).stderr(Stdio::piped());
        c
    };

    let mut worker = args("worker").spawn().unwrap();
    let started = Instant::now();
    let done_at_kill = loop {
        let done = copy_pages_done(&db_path);
        if done >= 2 {
            break done;
        }
        // The worker runs at nice 19: while the other tests here keep every
        // CPU busy, it gets little time, as it should.
        assert!(
            started.elapsed() < Duration::from_secs(600),
            "no copies made"
        );
        assert!(worker.try_wait().unwrap().is_none(), "worker exited early");
        std::thread::sleep(Duration::from_millis(5));
    };
    worker.kill().unwrap();
    worker.wait().unwrap();
    assert!(
        done_at_kill < 12,
        "the worker finished before it was killed"
    );
    // What was killed may have left a temp file, never a half-made page.
    let done_after_kill = copy_pages_done(&db_path);

    let out = args("scan").output().unwrap();
    assert!(out.status.success());
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains("resuming interrupted jobs"), "{log}");
    let done_line = log.lines().find(|l| l.contains("\"scan: done\"")).unwrap();
    let redone = 12 - done_after_kill;
    assert!(
        done_line.contains(&format!("\"variant_pages\":\"{redone}\"")),
        "{done_line}"
    );

    let catalog = Catalog::open_read_only(&db_path).unwrap();
    assert_eq!(catalog.copy_page_count(VERSION).unwrap(), 12);
    assert_eq!(catalog.job_count().unwrap(), 0);
    assert!(
        !data.join("blobs/tmp").exists()
            || fs::read_dir(data.join("blobs/tmp"))
                .unwrap()
                .next()
                .is_none()
    );
    let blobs = BlobStore::new(&data);
    for (_, page) in all_pages(&catalog) {
        assert!(!catalog.copies_of(&page.hash).unwrap().is_empty());
        check_files(&catalog, &blobs, &page.hash);
    }
    let _ = fs::remove_dir_all(&root);
}

/// `(status, headers, body)` of a GET.
fn get(addr: SocketAddr, path: &str) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nRemote-User: mirelle\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = String::from_utf8(raw[..split].to_vec())
        .unwrap()
        .to_ascii_lowercase();
    (
        headers[9..12].parse().unwrap(),
        headers,
        raw[split + 4..].to_vec(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copies_are_served_at_their_own_immutable_urls() {
    let root = temp_root("serve");
    let paths = koma::cli::Paths {
        library: library(&root),
        data: root.join("data"),
    };
    let mut catalog = Catalog::open(&db(&paths.data)).unwrap();
    scan(&paths.library, &paths.data, &mut catalog).unwrap();
    let pages = all_pages(&catalog);
    // Mirelle Set's page: a cover and a thumbnail.
    let big = pages
        .iter()
        .find(|(p, _)| p.starts_with("Mirelle Set"))
        .unwrap()
        .1
        .hash;
    let small = pages
        .iter()
        .find(|(_, p)| p.size.unwrap().width == 60)
        .unwrap()
        .1
        .hash;
    drop(catalog);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(koma::serve::serve(
        listener,
        koma::serve::AppState::with_auth(
            &paths,
            koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.1")).unwrap(),
        ),
        async {
            let _ = stopped.await;
        },
    ));

    tokio::task::spawn_blocking(move || {
        let hex = big.to_hex();
        for (kind, width, format) in [
            (Kind::Cover, 635, "avif"),
            (Kind::Cover, 635, "jpg"),
            (Kind::Thumb, 254, "avif"),
            (Kind::Thumb, 254, "jpg"),
        ] {
            let url = copies::url(&big, kind, width, VERSION, format);
            let name = format!("{}.{width}.c{VERSION}.{format}", kind.name());
            assert_eq!(url, format!("/p/{hex}.{name}"));
            let (status, headers, body) = get(addr, &url);
            assert_eq!(status, 200, "{url}");
            let mime = if format == "jpg" { "jpeg" } else { "avif" };
            assert!(
                headers.contains(&format!("content-type: image/{mime}")),
                "{headers}"
            );
            assert!(
                headers.contains("cache-control: private, max-age=31536000, immutable"),
                "{headers}"
            );
            assert!(
                headers.contains(&format!("etag: \"{hex}.{name}\"")),
                "{headers}"
            );
            assert_eq!(size_of(&body).0, width);
        }
        // The page itself is still there as it was.
        assert_eq!(get(addr, &format!("/p/{hex}.png")).0, 200);
        let v = VERSION;
        for missing in [
            format!("/p/{hex}.thumb.240.c{v}.jpg"),       // not its width
            format!("/p/{hex}.screen.635.c{v}.jpg"),      // not made: the page is small enough
            format!("/p/{hex}.thumb.254.c{}.jpg", v + 1), // another version's URL
            format!("/p/{hex}.thumb.254.c0{v}.jpg"),      // one URL per copy
            format!("/p/{hex}.thumb.0254.c{v}.jpg"),
            format!("/p/{hex}.thumb.254.jpg"), // no version
            format!("/p/{hex}.thumb.254.{v}.jpg"),
            format!("/p/{hex}.thumb.254.c{v}.png"), // copies are AVIF and JPEG
            format!("/p/{hex}.thumb.254.c1.avif"),  // version 1 had no AVIF
            format!("/p/{hex}.thumb.254.c1.jpg"),   // nor is the page made with it
            format!("/p/{hex}.poster.254.c{v}.jpg"), // no such kind
            format!("/p/{hex}.thumb.-254.c{v}.jpg"),
            format!("/p/{hex}.thumb.254.c{v}.jpg.x"),
            format!("/p/{hex}.720.v5.jpg"), // no copy of the chain before
            copies::url(&small, Kind::Thumb, 60, v, "jpg"), // too small to have any
        ] {
            assert_eq!(get(addr, &missing).0, 404, "{missing}");
        }
    })
    .await
    .unwrap();

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}

/// The library's screen copy setting, as the worker applies it.
fn set_screen(catalog: &Catalog, id: i64, screen: Screen) {
    catalog
        .apply_setting(&koma::accounts::SettingChange {
            id,
            folder: String::new(),
            name: "Library".into(),
            kind: "manga".into(),
            direction: "rtl".into(),
            colour: "rose".into(),
            screen,
        })
        .unwrap();
}

/// The screen copy of a page, if it has one: `(width, height)`.
fn screen_copy(catalog: &Catalog, hash: &blake3::Hash) -> Option<(u32, u32)> {
    catalog
        .copies_of(hash)
        .unwrap()
        .into_iter()
        .find(|c| c.0 == Kind::Screen)
        .map(|(_, w, h)| (w, h))
}

#[test]
fn the_screen_setting_remakes_the_screen_copies_alone() {
    let root = temp_root("screen");
    let lib = root.join("library");
    // Over 3000, under 3700: a 2560 copy, or none at 3200. Over 3700: one
    // at either.
    cbz(
        &lib.join("Starfall/Starfall v01.cbz"),
        &[grain(2000, 3100, 1), grain(2600, 3900, 2)],
        Compression::Stored,
    );
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    scan(&lib, &data, &mut catalog).unwrap();
    let blobs = BlobStore::new(&data);
    let pages: Vec<_> = all_pages(&catalog).into_iter().map(|(_, p)| p).collect();
    let (mid, tall) = (pages[0].hash, pages[1].hash);
    assert_eq!(screen_copy(&catalog, &mid), Some((1652, 2560)));
    assert_eq!(screen_copy(&catalog, &tall), Some((1707, 2560)));
    let thumb = blobs.copy_path(&tall, Kind::Thumb, 240, "avif");
    let kept = fs::metadata(&thumb).unwrap().modified().unwrap();

    // 3200: the first page loses its copy, the second gets a bigger one;
    // the old files go.
    set_screen(&catalog, 1, Screen::Edge3200);
    scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(screen_copy(&catalog, &mid), None);
    assert_eq!(screen_copy(&catalog, &tall), Some((2133, 3200)));
    assert!(!blobs.copy_path(&mid, Kind::Screen, 1652, "jpg").exists());
    assert!(!blobs.copy_path(&tall, Kind::Screen, 1707, "jpg").exists());
    for page in &pages {
        check_files(&catalog, &blobs, &page.hash);
    }
    assert_eq!(scan(&lib, &data, &mut catalog).unwrap().variant_pages, 0);

    // 2560 again: both made again; the cover and thumbnails kept as they were.
    set_screen(&catalog, 2, Screen::Edge2560);
    scan(&lib, &data, &mut catalog).unwrap();
    assert_eq!(screen_copy(&catalog, &mid), Some((1652, 2560)));
    assert_eq!(screen_copy(&catalog, &tall), Some((1707, 2560)));
    assert!(!blobs.copy_path(&tall, Kind::Screen, 2133, "jpg").exists());
    for page in &pages {
        check_files(&catalog, &blobs, &page.hash);
    }
    assert_eq!(fs::metadata(&thumb).unwrap().modified().unwrap(), kept);
    assert_eq!(scan(&lib, &data, &mut catalog).unwrap().variant_pages, 0);
    let _ = fs::remove_dir_all(&root);
}

/// The worker does not rescan (Koma-1 keeps the library), so what a change
/// made in the UI calls for is made as soon as the idle worker applies it:
/// here, a library set to 3200 loses its page's 2560 screen copy, with no
/// restart.
#[test]
fn an_idle_worker_makes_what_a_change_calls_for_at_once() {
    let root = temp_root("idle");
    let data = root.join("data");
    cbz(
        &data.join("library/Starfall/Starfall v01.cbz"),
        &[grain(2000, 3100, 7)],
        Compression::Stored,
    );
    let accounts = koma::accounts::Accounts::open(&data.join("accounts.db")).unwrap();
    let admin = accounts
        .create("mirelle", koma::accounts::Role::Admin, None)
        .unwrap();
    let db_path = db(&data);
    let mut worker = Command::new(env!("CARGO_BIN_EXE_koma"))
        .arg("worker")
        .arg("--data")
        .arg(&data)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let kinds_of_the_page = || -> Vec<Kind> {
        let Ok(c) = Catalog::open_read_only(&db_path) else {
            return Vec::new();
        };
        let Some((_, page)) = all_pages(&c).into_iter().next() else {
            return Vec::new();
        };
        sorted(c.copies_of(&page.hash).unwrap())
            .into_iter()
            .map(|(k, _, _)| k)
            .collect()
    };
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !done() {
            assert!(
                started.elapsed() < Duration::from_secs(600),
                "{what} within 10 minutes"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    until("the page's copies", &|| {
        kinds_of_the_page() == [Kind::Cover, Kind::Screen, Kind::Thumb]
    });
    // Loose at the top, the series goes into a library of its own (there
    // is no default library), once the intake's jobs are done.
    until("the library Library", &|| {
        Catalog::open_read_only(&db_path)
            .ok()
            .and_then(|c| all_pages(&c).into_iter().next())
            .is_some_and(|(path, _)| path.starts_with("Library/"))
    });

    accounts
        .queue_change(
            &koma::accounts::SettingChange {
                id: 0,
                folder: "Library".into(),
                name: "Library".into(),
                kind: "manga".into(),
                direction: "rtl".into(),
                colour: "amber".into(),
                screen: Screen::Edge3200,
            },
            admin.id,
        )
        .unwrap();
    until("the screen copy removed", &|| {
        kinds_of_the_page() == [Kind::Cover, Kind::Thumb]
    });
    assert!(worker.try_wait().unwrap().is_none(), "worker exited");
    worker.kill().unwrap();
    worker.wait().unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_catalogue_of_the_optimize_redesign_before_page_copies_is_upgraded_from_26() {
    // That build said 28 after main's 26 (its tags and its samples
    // dropped), so it has none of the copies' tables.
    let root = temp_root("redesign-28");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&db(&data)).unwrap();
    scan(&lib, &data, &mut catalog).unwrap();
    let covers: Vec<_> = catalog
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| catalog.books(s.id).unwrap())
        .map(|b| catalog.book_cover(b.id).unwrap().unwrap().hash)
        .collect();
    drop(catalog);
    // 28, and 31 as the first build after the merge left it.
    for said in [28, 31] {
        upgrade_said(&data, &covers, said);
    }
    let _ = fs::remove_dir_all(&root);
}

fn upgrade_said(data: &Path, covers: &[blake3::Hash], said: i64) {
    back_to_schema_26(data, covers);
    rusqlite::Connection::open(db(data))
        .unwrap()
        .execute_batch(&format!("PRAGMA user_version = {said};"))
        .unwrap();

    let catalog = Catalog::open(&db(data)).unwrap();
    assert!(has_table(data, "copy_pages"), "said {said}");
    assert!(!has_table(data, "variant_pages"), "said {said}");
    assert_eq!(catalog.old_copies_left().unwrap().0, covers.len() as i64);
    drop(catalog);
    let version: i64 = rusqlite::Connection::open(db(data))
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 33);
}
