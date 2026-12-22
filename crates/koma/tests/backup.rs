//! `koma backup` and `koma restore`: the databases come back as they were,
//! books and accounts, and what a restore replaces is kept.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use koma::accounts::{Accounts, Role};
use koma::catalog::Catalog;
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("koma-backup-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn book(dir: &Path, series: &str, n: u32) {
    let mut z = ZipWriter::new();
    z.add("001.png", &png::page(40, 60, n), Compression::Stored);
    let dir = dir.join(series);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{series} v0{n}.cbz")), z.finish()).unwrap();
}

/// Runs koma on `data`: whether it did well, its output and its log.
fn koma(args: &[&str], data: &Path) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(args)
        .arg("--data")
        .arg(data)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn backup(data: &Path) -> PathBuf {
    let (ok, out, err) = koma(&["backup"], data);
    assert!(ok, "{err}");
    PathBuf::from(out.trim())
}

fn restore(data: &Path, from: &Path) -> String {
    let (ok, out, err) = koma(&["restore", from.to_str().unwrap()], data);
    assert!(ok, "{err}");
    out
}

fn catalogue(data: &Path) -> Catalog {
    Catalog::open(&data.join("koma.db")).unwrap()
}

fn accounts(data: &Path) -> Accounts {
    Accounts::open(&data.join("accounts.db")).unwrap()
}

/// The names of the books in the library.
fn books(c: &Catalog) -> Vec<String> {
    let mut found: Vec<String> = c
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .map(|b| b.path)
        .collect();
    found.sort();
    found
}

/// Queues a change and carries it out.
fn change(data: &Path, c: &mut Catalog, a: &Accounts, kind: &str, payload: serde_json::Value) {
    let by = a.by_name("mirelle").unwrap().unwrap();
    let op = a
        .queue_op(by.id, "mirelle", kind, &payload.to_string(), kind)
        .unwrap();
    assert!(koma::organise::run(&data.join("library"), data, c));
    let state = c.op_state(op).unwrap().unwrap();
    assert_eq!(state.state, "done", "{}", state.message);
}

/// A data folder with two books and the account `mirelle`.
fn library(name: &str) -> PathBuf {
    let d = folder(name);
    for n in 1..=2 {
        book(&d.join("library/manga"), "Starfall", n);
    }
    let (ok, _, err) = koma(&["scan"], &d);
    assert!(ok, "{err}");
    accounts(&d).create("mirelle", Role::Admin, None).unwrap();
    d
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let at = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &at);
        } else {
            fs::copy(e.path(), at).unwrap();
        }
    }
}

#[test]
fn a_backup_and_the_books_files_make_the_library_again() {
    let d = library("whole");
    // Taken while both databases are open and in use.
    let (c, a) = (catalogue(&d), accounts(&d));
    let had = books(&c);
    assert_eq!(had.len(), 2);
    let kept = backup(&d);
    assert!(kept.starts_with(d.join("backups")));
    a.create("bram", Role::Guest, None).unwrap();
    drop((c, a));

    // Elsewhere: the backup, then the files.
    let e = folder("whole-again");
    let out = restore(&e, &kept);
    assert!(out.contains("Books with a file missing"), "{out}");
    copy_dir(&d.join("blobs"), &e.join("blobs"));
    let out = restore(&e, &kept);
    assert!(!out.contains("missing"), "{out}");
    let (ok, _, err) = koma(&["scrub"], &e);
    assert!(ok, "{err}");
    assert!(err.contains(r#""missing":"0""#), "{err}");
    let (ok, _, err) = koma(&["scan"], &e);
    assert!(ok, "{err}");
    assert_eq!(books(&catalogue(&e)), had);
    let a = accounts(&e);
    assert!(a.by_name("mirelle").unwrap().is_some());
    assert!(
        a.by_name("bram").unwrap().is_none(),
        "made after the backup"
    );
    let _ = fs::remove_dir_all(&d);
    let _ = fs::remove_dir_all(&e);
}

#[test]
fn a_restore_undoes_what_came_after_and_can_be_undone() {
    let d = library("back");
    let had = books(&catalogue(&d));
    // A change waiting at the time of the backup is made after the restore.
    let a = accounts(&d);
    let by = a.by_name("mirelle").unwrap().unwrap();
    let first = {
        let c = catalogue(&d);
        c.books(c.series().unwrap()[0].id).unwrap()[0].id
    };
    let waiting = a
        .queue_op(
            by.id,
            "mirelle",
            "trash",
            &serde_json::json!({ "books": [first] }).to_string(),
            "trash",
        )
        .unwrap();
    let kept = backup(&d);

    // It is carried out, and a third book comes in.
    let mut c = catalogue(&d);
    assert!(koma::organise::run(&d.join("library"), &d, &mut c));
    assert_eq!(books(&c).len(), 1);
    book(&d.join("import"), "Moonforge", 3);
    let source = d.join("import").canonicalize().unwrap();
    change(
        &d,
        &mut c,
        &a,
        "import",
        serde_json::json!({ "source": source.to_string_lossy(), "into": "manga" }),
    );
    assert_eq!(books(&c).len(), 2);
    let after = books(&c);
    drop((c, a));

    let out = restore(&d, &kept);
    let before = out
        .lines()
        .find_map(|l| l.strip_prefix("What was there before: "))
        .unwrap()
        .to_owned();
    let mut c = catalogue(&d);
    assert_eq!(books(&c), had);
    assert!(koma::organise::run(&d.join("library"), &d, &mut c));
    assert_eq!(c.op_state(waiting).unwrap().unwrap().state, "done");
    assert_eq!(books(&c).len(), 1);
    drop(c);

    restore(&d, Path::new(&before));
    assert_eq!(books(&catalogue(&d)), after);
    let _ = fs::remove_dir_all(&d);
}

/// Older accounts beside a newer catalogue: a new change is not taken for
/// one already made.
#[test]
fn changes_go_on_after_only_the_accounts_are_restored() {
    let d = library("accounts");
    let kept = backup(&d);
    fs::remove_file(kept.join("koma.db")).unwrap();
    let mut c = catalogue(&d);
    for _ in 0..3 {
        change(&d, &mut c, &accounts(&d), "empty", serde_json::json!({}));
    }
    drop(c);
    let out = restore(&d, &kept);
    assert!(out.contains("Restored accounts.db."), "{out}");
    let mut c = catalogue(&d);
    change(&d, &mut c, &accounts(&d), "empty", serde_json::json!({}));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_bad_backup_changes_nothing() {
    let d = library("bad");
    let had = books(&catalogue(&d));
    let refused = |from: &Path, why: &str| {
        let (ok, _, err) = koma(&["restore", from.to_str().unwrap()], &d);
        assert!(!ok && err.contains(why), "{err}");
        assert_eq!(books(&catalogue(&d)), had);
    };
    refused(&d.join("nowhere"), "has no koma.db or accounts.db");

    let newer = backup(&d);
    rusqlite::Connection::open(newer.join("accounts.db"))
        .unwrap()
        .pragma_update(None, "user_version", 999)
        .unwrap();
    refused(&newer, "is from a newer Koma-1");

    let cut = backup(&d);
    fs::write(
        cut.join("koma.db"),
        b"not a database, whatever its name says",
    )
    .unwrap();
    refused(&cut, "koma.db");

    // Nor with a worker running.
    let good = backup(&d);
    let lock = fs::File::options()
        .write(true)
        .open(d.join("worker.lock"))
        .unwrap();
    lock.lock().unwrap();
    refused(&good, "another koma worker");
    drop(lock);

    // A damaged koma.db does not stop a good backup, and is kept.
    for f in ["koma.db-wal", "koma.db-shm"] {
        let _ = fs::remove_file(d.join(f));
    }
    fs::write(d.join("koma.db"), b"this disk had a bad day").unwrap();
    let out = restore(&d, &good);
    assert!(out.contains("before-restore-"), "{out}");
    assert_eq!(books(&catalogue(&d)), had);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_database_is_copied_before_its_upgrade() {
    let d = library("upgrade");
    let had = books(&catalogue(&d));
    let copies = |of: &str| -> Vec<PathBuf> {
        let prefix = format!("before-upgrade-{of}-");
        let mut found: Vec<PathBuf> = fs::read_dir(d.join("backups"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(&prefix)
            })
            .collect();
        found.sort();
        found
    };
    assert!(copies("koma").is_empty() && copies("accounts").is_empty());

    // The steps of these versions change nothing twice.
    let old = |f: &str, version: i64, sql: &str| {
        let c = rusqlite::Connection::open(d.join(f)).unwrap();
        c.execute_batch(sql).unwrap();
        c.pragma_update(None, "user_version", version).unwrap();
    };
    for _ in 0..5 {
        old("koma.db", Catalog::SCHEMA - 1, "");
        catalogue(&d);
    }
    assert_eq!(copies("koma").len(), 3, "the last three are kept");
    let copy = rusqlite::Connection::open(copies("koma")[0].join("koma.db")).unwrap();
    let version: i64 = copy
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, Catalog::SCHEMA - 1);
    drop(copy);
    restore(&d, &copies("koma")[0].clone());
    assert_eq!(books(&catalogue(&d)), had);

    // No copy, no upgrade.
    old("koma.db", Catalog::SCHEMA - 1, "");
    fs::remove_dir_all(d.join("backups")).unwrap();
    fs::write(d.join("backups"), b"in the way").unwrap();
    let e = Catalog::open(&d.join("koma.db")).err().unwrap().to_string();
    assert!(e.contains("is not upgraded"), "{e}");
    let c = rusqlite::Connection::open(d.join("koma.db")).unwrap();
    let version: i64 = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, Catalog::SCHEMA - 1);
    let _ = fs::remove_dir_all(&d);
}
