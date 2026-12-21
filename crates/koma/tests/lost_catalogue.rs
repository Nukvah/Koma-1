//! Stored books outlive their catalogue: with koma.db lost, or an older one
//! put back, `koma scan` and `koma scrub` keep every book's file, and say so.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use koma::accounts::{Accounts, Role};
use koma::blobs::BlobStore;
use koma::catalog::Catalog;
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

/// A data folder with two books in its library folder.
fn data(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("koma-lost-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    for n in 1..=2 {
        book(&d.join("library/manga"), n);
    }
    d
}

fn book(library: &Path, n: u32) {
    let mut z = ZipWriter::new();
    z.add("001.png", &png::page(40, 60, n), Compression::Stored);
    let dir = library.join("Starfall");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("Starfall v0{n}.cbz")), z.finish()).unwrap();
}

fn koma(command: &str, data: &Path) -> (Output, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args([command, "--data"])
        .arg(data)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    (out, log)
}

/// The books' files in the blob store.
fn stored(data: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(data.join("blobs"))
        .unwrap()
        .flatten()
        .filter(|d| d.path().is_dir())
        .flat_map(|d| fs::read_dir(d.path()).unwrap().flatten())
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "cbz"))
        .collect();
    found.sort();
    found
}

fn remove_catalogue(data: &Path) {
    for f in ["koma.db", "koma.db-wal", "koma.db-shm"] {
        let _ = fs::remove_file(data.join(f));
    }
}

const KEPT: &str = "stored books the catalogue does not know, kept";

#[test]
fn a_lost_catalogue_deletes_no_book() {
    let d = data("gone");
    let (out, log) = koma("scan", &d);
    assert!(out.status.success(), "{log}");
    assert!(!log.contains(KEPT), "{log}");
    let books = stored(&d);
    assert_eq!(books.len(), 2);

    // The library folder may go once it is taken in; then koma.db is lost.
    fs::remove_dir_all(d.join("library")).unwrap();
    remove_catalogue(&d);
    for command in ["scan", "scrub"] {
        let (out, log) = koma(command, &d);
        assert!(out.status.success(), "{log}");
        assert!(
            log.contains(KEPT) && log.contains(r#""books":"2""#),
            "{log}"
        );
        assert_eq!(stored(&d), books, "after {command}");
    }
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn an_older_catalogue_keeps_the_books_added_since() {
    let d = data("older");
    assert!(koma("scan", &d).0.status.success());
    // Closed by its last connection, koma.db is whole without its log.
    fs::copy(d.join("koma.db"), d.join("older.db")).unwrap();

    // A third book comes in by an import.
    let accounts = Accounts::open(&d.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap();
    let library = d.join("library");
    let change = |c: &mut Catalog, kind: &str, payload: serde_json::Value| {
        let op = accounts
            .queue_op(admin.id, "mirelle", kind, &payload.to_string(), kind)
            .unwrap();
        assert!(koma::organise::run(&library, &d, c));
        let state = c.op_state(op).unwrap().unwrap();
        assert_eq!(state.state, "done", "{}", state.message);
    };
    book(&d.join("import"), 3);
    let mut c = Catalog::open(&d.join("koma.db")).unwrap();
    let source = d.join("import").canonicalize().unwrap();
    change(
        &mut c,
        "import",
        serde_json::json!({ "source": source.to_string_lossy(), "into": "manga" }),
    );
    drop(c);
    let books = stored(&d);
    assert_eq!(books.len(), 3);

    remove_catalogue(&d);
    fs::rename(d.join("older.db"), d.join("koma.db")).unwrap();
    let (out, log) = koma("scan", &d);
    assert!(out.status.success(), "{log}");
    assert!(
        log.contains(KEPT) && log.contains(r#""books":"1""#),
        "{log}"
    );
    assert_eq!(stored(&d), books);
    // The import is not made again, nor would an erase be.
    assert!(log.contains("which are not made again"), "{log}");
    assert!(!log.contains("import done"), "{log}");

    // A book it does know is still erased, bytes and all, when asked.
    let mut c = Catalog::open(&d.join("koma.db")).unwrap();
    let series = c.series().unwrap()[0].id;
    let known = c.books(series).unwrap()[0].id;
    let (hash, ext) = c.original(known).unwrap().unwrap();
    let file = BlobStore::new(&d).path(&hash, &ext);
    change(&mut c, "trash", serde_json::json!({ "books": [known] }));
    assert!(file.is_file(), "in the trash");
    change(&mut c, "empty", serde_json::json!({}));
    assert!(!file.exists(), "erased");
    assert_eq!(stored(&d).len(), 2);
    assert!(c.released().unwrap().is_empty());
    let _ = fs::remove_dir_all(&d);
}

/// Changes name books by id, and a new catalogue gives ids afresh: made
/// again there, an erase would take whatever book has the id now.
#[test]
fn changes_made_before_are_not_made_again_on_other_books() {
    let d = data("replay");
    let library = d.join("library");
    assert!(koma("scan", &d).0.status.success());
    let accounts = Accounts::open(&d.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap();
    let queue = |kind: &str, payload: serde_json::Value| {
        accounts
            .queue_op(admin.id, "mirelle", kind, &payload.to_string(), kind)
            .unwrap()
    };
    let mut c = Catalog::open(&d.join("koma.db")).unwrap();
    let first = c.books(c.series().unwrap()[0].id).unwrap()[0].id;
    queue("trash", serde_json::json!({ "books": [first] }));
    queue("empty", serde_json::json!({}));
    assert!(koma::organise::run(&library, &d, &mut c));
    assert_eq!(stored(&d).len(), 1, "erased");
    drop(c);

    // A new catalogue takes in other books, which get the same ids.
    remove_catalogue(&d);
    fs::remove_dir_all(&library).unwrap();
    for n in 4..=5 {
        book(&library.join("manga"), n);
    }
    let (out, log) = koma("scan", &d);
    assert!(out.status.success(), "{log}");
    let mut c = Catalog::open(&d.join("koma.db")).unwrap();
    koma::organise::run(&library, &d, &mut c);
    assert_eq!(stored(&d).len(), 3);
    assert!(c.trash_items().unwrap().is_empty());

    // A new change is carried out as ever.
    let id = c.books(c.series().unwrap()[0].id).unwrap()[0].id;
    let op = queue("trash", serde_json::json!({ "books": [id] }));
    assert!(koma::organise::run(&library, &d, &mut c));
    assert_eq!(c.op_state(op).unwrap().unwrap().state, "done");
    drop(c);

    // Both databases replaced: the new ones' changes are their own.
    remove_catalogue(&d);
    drop(accounts);
    for f in ["accounts.db", "accounts.db-wal", "accounts.db-shm"] {
        let _ = fs::remove_file(d.join(f));
    }
    let accounts = Accounts::open(&d.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap();
    let mut c = Catalog::open(&d.join("koma.db")).unwrap();
    let op = accounts
        .queue_op(admin.id, "mirelle", "empty", "{}", "empty")
        .unwrap();
    assert!(koma::organise::run(&library, &d, &mut c));
    assert_eq!(c.op_state(op).unwrap().unwrap().state, "done");
    let _ = fs::remove_dir_all(&d);
}
