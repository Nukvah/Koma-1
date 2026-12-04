//! `koma scrub` (M11, wave 6) on the made-up library: a clean data folder
//! passes; a page blob and an original changed in place, an original
//! deleted and an orphan page copy are each found, and the orphan freed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use koma::blobs::BlobStore;
use koma::catalog::{Book, Catalog};

fn root(name: &str) -> PathBuf {
    let r = std::env::temp_dir().join(format!("koma-scrub-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&r);
    r
}

/// The made-up library, scanned into `<root>/data` (the library inside it,
/// as `koma` keeps it).
fn scanned(r: &Path) -> (PathBuf, Catalog, Vec<Book>) {
    let data = r.join("data");
    let library = data.join("library");
    koma_fixtures::library::write(&library).unwrap();
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    let report = koma::scan::scan(&library, &data, &mut c).unwrap();
    assert_eq!(report.failed, 0, "{report:?}");
    let books = c
        .series()
        .unwrap()
        .into_iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .collect();
    (data, c, books)
}

fn flip(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x5a;
    // In place: an imported book is a hard link to its blob.
    fs::write(path, bytes).unwrap();
}

#[test]
fn finds_changed_missing_and_orphans() {
    let r = root("finds");
    let (data, c, books) = scanned(&r);
    let blobs = BlobStore::new(&data);

    let clean = koma::scrub::scrub(&data, &c).unwrap();
    assert!(clean.clean(), "{clean:?}");
    assert!(clean.blobs > books.len(), "{clean:?}");
    assert!(clean.bytes > 0);
    assert_eq!(clean.unfinished, 0);

    let book = |end: &str| books.iter().find(|b| b.path.ends_with(end)).unwrap();
    let original = |b: &Book| {
        let (h, ext) = c.original(b.id).unwrap().unwrap();
        blobs.path(&h, &ext)
    };
    // A deflated page, inflated once into the blob store.
    let v02 = book("Starfall v02.cbz");
    let page = c
        .pages(v02.id)
        .unwrap()
        .into_iter()
        .find(|p| p.offset.is_none())
        .expect("a page of v02 in the blob store");
    let page_blob = blobs.path(&page.hash, &page.format);
    flip(&page_blob);
    let v01 = original(book("Starfall v01.cbz"));
    flip(&v01);
    let v10 = book("Starfall v10.cbz");
    let (v10_hash, _) = c.original(v10.id).unwrap().unwrap();
    fs::remove_file(original(v10)).unwrap();
    // A copy of a page no book has, and a blob nothing needs.
    let stray = blake3::hash(b"a page no longer in the library");
    let orphan_copy = blobs.variant_path(&stray, 720, 1, "webp");
    fs::create_dir_all(orphan_copy.parent().unwrap()).unwrap();
    fs::write(&orphan_copy, b"copy").unwrap();
    let orphan = blobs.path(&blake3::hash(b"nothing"), "png");
    fs::create_dir_all(orphan.parent().unwrap()).unwrap();
    fs::write(&orphan, b"nothing").unwrap();

    let found = koma::scrub::scrub(&data, &c).unwrap();
    assert!(!found.clean());
    let mut changed = vec![page_blob.clone(), v01.clone()];
    changed.sort();
    assert_eq!(found.changed, changed, "{found:?}");
    assert_eq!(found.missing, vec![v10_hash], "{found:?}");
    assert!(found.unreadable.is_empty(), "{found:?}");
    assert!(!orphan_copy.exists(), "the orphan copy is freed");
    assert!(!orphan.exists(), "the orphan blob is freed");
    // Nothing is changed: the blobs found are left as they are.
    assert!(page_blob.exists() && v01.exists());

    // Each blob is named with its books.
    let using = c.books_using(page.hash.as_bytes()).unwrap();
    assert_eq!(using, vec![(v02.id, v02.path.clone())]);
    assert_eq!(
        c.books_using(v10_hash.as_bytes()).unwrap(),
        vec![(v10.id, v10.path.clone())]
    );
    drop(c);
    let _ = fs::remove_dir_all(&r);
}

#[test]
fn the_command_exits_by_what_it_found_and_waits_for_the_worker() {
    let r = root("command");
    let (data, c, books) = scanned(&r);
    let blobs = BlobStore::new(&data);
    drop(c);
    let scrub = || {
        Command::new(env!("CARGO_BIN_EXE_koma"))
            .args(["scrub", "--data"])
            .arg(&data)
            .output()
            .unwrap()
    };

    let out = scrub();
    let log = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{log}");
    assert!(log.contains(r#""msg":"scrub: done""#), "{log}");

    // A worker (or a scan) holds the lock: scrub does not run.
    let lock = fs::File::options()
        .write(true)
        .open(data.join("worker.lock"))
        .unwrap();
    lock.lock().unwrap();
    let out = scrub();
    assert_eq!(out.status.code(), Some(1));
    drop(lock);

    let c = Catalog::open(&data.join("koma.db")).unwrap();
    let (hash, ext) = c.original(books[0].id).unwrap().unwrap();
    drop(c);
    flip(&blobs.path(&hash, &ext));
    let out = scrub();
    let log = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{log}");
    assert!(log.contains("scrub: a blob's bytes changed"), "{log}");
    assert!(log.contains(&books[0].path), "the book is named: {log}");

    // No catalogue there: nothing stored, so nothing wrong.
    let out = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(["scrub", "--data"])
        .arg(r.join("elsewhere"))
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{log}");
    assert!(log.contains("scrub: nothing stored yet"), "{log}");
    assert!(!r.join("elsewhere").exists(), "not made");
    let _ = fs::remove_dir_all(&r);
}
