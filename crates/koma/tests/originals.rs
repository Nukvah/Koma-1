//! Books' bytes in the blob store (M9, wave 2d): an archive's file is its
//! original, `<hash>.<ext>`, a photo folder's images are their pages' blobs,
//! each a hard link to the library's file (no more space), and a catalogue
//! from before gets them at the next scan. Erased from the trash, a book's
//! bytes go, except those another book shares.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use koma::accounts::{Accounts, Role};
use koma::blobs::BlobStore;
use koma::catalog::Catalog;
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-originals-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data/library")).unwrap();
    root
}

fn cbz(path: &Path, seeds: &[u32], compression: Compression) {
    let mut z = ZipWriter::new();
    for (n, s) in seeds.iter().enumerate() {
        z.add(
            &format!("{:03}.png", n + 1),
            &png::page(40, 60, *s),
            compression,
        );
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// A library of a stored CBZ, a deflated one and a photo folder.
fn library(data: &Path) -> PathBuf {
    let lib = data.join("library");
    cbz(
        &lib.join("Starfall/Starfall v01.cbz"),
        &[1, 2],
        Compression::Stored,
    );
    cbz(
        &lib.join("Starfall/Starfall v02.cbz"),
        &[3],
        Compression::Deflated,
    );
    let set = lib.join("Mirelle/Moon Maid");
    fs::create_dir_all(&set).unwrap();
    fs::write(set.join("01.png"), png::page(60, 90, 4)).unwrap();
    fs::write(set.join("02.png"), png::page(60, 90, 5)).unwrap();
    lib
}

fn ino(p: &Path) -> u64 {
    fs::metadata(p).unwrap().ino()
}

/// `(book path, book id)` of every present book.
fn books(c: &Catalog) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = c
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .map(|b| (b.path, b.id))
        .collect();
    out.sort();
    out
}

/// Checks every book's bytes are in the blob store, hard-linked.
fn all_stored(lib: &Path, data: &Path, c: &Catalog) {
    let blobs = BlobStore::new(data);
    for (path, id) in books(c) {
        if path.ends_with(".cbz") {
            let (hash, ext) = c.original(id).unwrap().expect(&path);
            assert_eq!(ext, "cbz");
            assert_eq!(hash, blake3::hash(&fs::read(lib.join(&path)).unwrap()));
            assert_eq!(
                ino(&blobs.path(&hash, &ext)),
                ino(&lib.join(&path)),
                "{path}"
            );
        } else {
            assert_eq!(c.original(id).unwrap(), None, "{path}");
            for page in c.pages(id).unwrap() {
                let file = page.file.clone().unwrap();
                assert_eq!(page.offset, None, "{file}");
                let blob = blobs.path(&page.hash, &page.format);
                assert_eq!(ino(&blob), ino(&lib.join(&file)), "{file}");
            }
        }
    }
}

#[test]
fn every_book_is_in_the_blob_store_by_hard_links() {
    let root = temp_root("links");
    let data = root.join("data");
    let lib = library(&data);
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    assert_eq!(books(&c).len(), 3);
    all_stored(&lib, &data, &c);
    // Nothing left to store.
    assert_eq!(koma::scan::store_missing_blobs(&lib, &data, &c).unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_catalogue_from_before_gets_its_blobs_at_the_next_scan() {
    let root = temp_root("before");
    let data = root.join("data");
    let lib = library(&data);
    let db = data.join("koma.db");
    let mut c = Catalog::open(&db).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    drop(c);
    // As a catalogue made before wave 2d: no originals, photo pages read
    // from their files, and nothing in the blob store but what was inflated.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "UPDATE books SET original = NULL, original_ext = NULL;
         UPDATE pages SET offset = 0 WHERE file IS NOT NULL;",
    )
    .unwrap();
    drop(conn);
    for (path, id) in {
        let c = Catalog::open(&db).unwrap();
        books(&c)
    } {
        let c = Catalog::open(&db).unwrap();
        if path.ends_with(".cbz") {
            assert_eq!(c.original(id).unwrap(), None);
        }
    }
    let mut c = Catalog::open(&db).unwrap();
    assert_eq!(koma::scan::store_missing_blobs(&lib, &data, &c).unwrap(), 3);
    all_stored(&lib, &data, &c);
    // A scan does it too, and then finds nothing more.
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    assert_eq!(koma::scan::store_missing_blobs(&lib, &data, &c).unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_library_folder_is_taken_in_once() {
    let root = temp_root("intake");
    let data = root.join("data");
    let lib = library(&data);
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    assert!(!c.intake_done().unwrap());
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    assert!(c.intake_done().unwrap());
    assert_eq!(books(&c).len(), 3);
    // Put there afterwards, or the folder gone: nothing changes.
    cbz(
        &lib.join("Starfall/Starfall v03.cbz"),
        &[6],
        Compression::Stored,
    );
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    assert_eq!(books(&c).len(), 3);
    fs::remove_dir_all(&lib).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    assert_eq!(books(&c).len(), 3);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn erasing_frees_the_bytes_no_other_book_has() {
    let root = temp_root("free");
    let data = root.join("data");
    let lib = data.join("library");
    // Page 2 is in both books.
    cbz(
        &lib.join("Moonforge/Moonforge v01.cbz"),
        &[1, 2],
        Compression::Deflated,
    );
    cbz(
        &lib.join("Moonforge/Moonforge v02.cbz"),
        &[2, 3],
        Compression::Deflated,
    );
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    let blobs = BlobStore::new(&data);
    let [(_, v01), (_, v02)] = books(&c)[..] else {
        panic!("two books")
    };
    let original = |id| {
        let (h, e) = c.original(id).unwrap().unwrap();
        blobs.path(&h, &e)
    };
    let page = |id, n: usize| {
        let p = &c.pages(id).unwrap()[n];
        blobs.path(&p.hash, &p.format)
    };
    let (v01_file, v02_file) = (original(v01), original(v02));
    let (shared, only_v02) = (page(v02, 0), page(v02, 1));
    assert_eq!(shared, page(v01, 1));
    for f in [&v01_file, &v02_file, &shared, &only_v02] {
        assert!(f.is_file(), "{}", f.display());
    }

    let accounts = Accounts::open(&data.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap();
    let mut change = |kind: &str, payload: serde_json::Value| {
        let op = accounts
            .queue_op(admin.id, "mirelle", kind, &payload.to_string(), kind)
            .unwrap();
        assert!(koma::organise::run(&lib, &data, &mut c));
        let state = c.op_state(op).unwrap().unwrap();
        assert_eq!(state.state, "done", "{}", state.message);
    };
    // In the trash, its bytes are kept: it can come back.
    change("trash", serde_json::json!({ "books": [v02] }));
    assert!(v02_file.is_file() && only_v02.is_file());
    let item = {
        let c = Catalog::open(&data.join("koma.db")).unwrap();
        c.trash_items().unwrap()[0].id
    };
    // Erased: what only it had goes, what the other book has stays.
    change("erase", serde_json::json!({ "items": [item] }));
    assert!(!v02_file.exists() && !only_v02.exists());
    assert!(v01_file.is_file() && shared.is_file());
    // The library's own file is still there: only the store's link went.
    assert!(lib.join("Moonforge/Moonforge v02.cbz").is_file());
    let _ = fs::remove_dir_all(&root);
}
