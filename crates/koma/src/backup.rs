//! Backups of what cannot be made again: the catalogue (`koma.db`: every
//! book's name, folder and series) and the accounts (`accounts.db`). The
//! books' own bytes are the files in `blobs/`, never changed once written,
//! so any tool can copy those.
//!
//! - [`take`] (`koma backup`) copies both, whole, while Koma-1 runs, into a
//!   new folder named by the time.
//! - [`before_upgrade`] copies a database before its schema is upgraded; the
//!   last [`KEEP_UPGRADES`] of each are kept.
//! - [`restore`] (`koma restore`) puts a backup back, after copying what it
//!   replaces.
//!
//! A copy is made with SQLite's own backup, so it is one consistent state
//! with what the write-ahead log holds, in a single file.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};

use crate::accounts::Accounts;
use crate::catalog::Catalog;

/// The databases, in the order they are copied: the catalogue first, so that
/// it is never ahead of the changes queued in the accounts.
const DATABASES: [&str; 2] = [KOMA, ACCOUNTS];
const KOMA: &str = "koma.db";
const ACCOUNTS: &str = "accounts.db";

/// Copies made before upgrades kept, of each database.
const KEEP_UPGRADES: usize = 3;

/// The folder backups go in unless another is given.
pub fn folder(data: &Path) -> PathBuf {
    data.join("backups")
}

/// `2026-01-31-174502`, UTC.
fn stamp(unix: i64) -> String {
    let secs = unix.rem_euclid(86_400);
    format!(
        "{}-{:02}{:02}{:02}",
        crate::html::date(unix),
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

fn open(path: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| {
            c.busy_timeout(Duration::from_secs(10))?;
            // The catalogue's indexes are checked in its own order.
            c.create_collation("natsort", crate::natsort::compare_paths)?;
            Ok(c)
        })
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
}

/// The state `from` sees, whole and in one step, into the database `to`.
fn copy(from: &Connection, to: &mut Connection) -> rusqlite::Result<()> {
    Backup::new(from, to)?.run_to_completion(i32::MAX, Duration::from_millis(50), None)
}

/// `from` into a new file at `to`: one file, with no log beside it.
fn copy_to_file(from: &Connection, to: &Path) -> rusqlite::Result<()> {
    let mut out = Connection::open(to)?;
    copy(from, &mut out)?;
    out.pragma_update(None, "journal_mode", "DELETE")
}

/// A folder of this name in `parent` that is not there yet.
fn free_name(parent: &Path, name: &str) -> PathBuf {
    let mut at = parent.join(name);
    let mut n = 2;
    while at.exists() {
        at = parent.join(format!("{name}-{n}"));
        n += 1;
    }
    at
}

/// Fills a new folder `name` in `parent` with `write`: it has its name only
/// once it is whole.
fn whole(
    parent: &Path,
    name: &str,
    write: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let at = free_name(parent, name);
    let part = at.with_extension("part");
    let _ = fs::remove_dir_all(&part);
    let done = fs::create_dir_all(&part)
        .map_err(|e| format!("{}: {e}", part.display()))
        .and_then(|()| write(&part))
        .and_then(|()| fs::rename(&part, &at).map_err(|e| format!("{}: {e}", at.display())));
    if done.is_err() {
        let _ = fs::remove_dir_all(&part);
    }
    done.map(|()| at)
}

/// Copies the databases of `data` into a new folder in `into`, as they are
/// at one moment, while `koma serve` and `koma worker` go on. Returns the
/// folder.
pub fn take(data: &Path, into: &Path) -> Result<PathBuf, String> {
    named(data, into, "koma-backup")
}

fn named(data: &Path, into: &Path, name: &str) -> Result<PathBuf, String> {
    let there: Vec<&str> = DATABASES
        .into_iter()
        .filter(|f| data.join(f).is_file())
        .collect();
    if there.is_empty() {
        return Err(format!("{} has no {KOMA} to back up", data.display()));
    }
    let mut open_ones = Vec::new();
    for f in there {
        let conn = open(&data.join(f))?;
        // A read begun now is what the copy sees, however long it takes.
        conn.execute_batch("BEGIN; SELECT count(*) FROM sqlite_master;")
            .map_err(|e| format!("{f}: {e}"))?;
        open_ones.push((f, conn));
    }
    let name = format!("{name}-{}", stamp(crate::accounts::now()));
    whole(into, &name, |dir| {
        for (f, conn) in &open_ones {
            copy_to_file(conn, &dir.join(f)).map_err(|e| format!("{f}: {e}"))?;
        }
        Ok(())
    })
}

/// Copies the database at `path`, open as `conn`, before its schema goes on
/// from `from`. An upgrade whose copy fails is not made.
pub fn before_upgrade(path: &Path, conn: &Connection, from: i64) -> rusqlite::Result<()> {
    let (Some(data), Some(file)) = (path.parent(), path.file_name().and_then(|f| f.to_str()))
    else {
        return Ok(());
    };
    let parent = folder(data);
    let prefix = format!("before-upgrade-{}-", file.trim_end_matches(".db"));
    let name = format!("{prefix}{}-from-{from}", stamp(crate::accounts::now()));
    let at = whole(&parent, &name, |dir| {
        copy_to_file(conn, &dir.join(file)).map_err(|e| e.to_string())
    })
    .map_err(|e| format!("{file} is not upgraded: it cannot be copied first: {e}"))
    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
    crate::log::info(
        "backup: copied before its upgrade",
        &[("database", file), ("copy", &at.to_string_lossy())],
    );
    // The names sort by time.
    let mut old: Vec<PathBuf> = fs::read_dir(&parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| e.path())
        .filter(|p| *p != at)
        .collect();
    old.sort();
    let more = (old.len() + 1).saturating_sub(KEEP_UPGRADES);
    for dir in old.into_iter().take(more) {
        let _ = fs::remove_dir_all(dir);
    }
    Ok(())
}

/// What a restore did.
#[derive(Debug)]
pub struct Restored {
    /// The databases put back.
    pub files: Vec<&'static str>,
    /// What they replaced, copied here first.
    pub before: Option<PathBuf>,
    /// Books the restored catalogue has whose file is not in `blobs/`.
    pub missing: usize,
}

/// Puts the backup in the folder `from` back into `data`, whose worker's
/// lock the caller holds: each database it has, after copying what is there
/// now. Nothing is changed unless every one of them can be read whole and
/// is not from a newer Koma-1.
pub fn restore(data: &Path, from: &Path) -> Result<Restored, String> {
    let mut sources = Vec::new();
    for f in DATABASES {
        let path = from.join(f);
        if !path.is_file() {
            continue;
        }
        let conn = open(&path)?;
        let bad = |e: rusqlite::Error| format!("{}: {e}", path.display());
        let check: String = conn
            .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
            .map_err(bad)?;
        if check != "ok" {
            return Err(format!("{} is damaged: {check}", path.display()));
        }
        let (have, ours) = (version(&conn).map_err(bad)?, ours(f));
        if have > ours {
            return Err(format!(
                "{} is from a newer Koma-1 (version {have}; this one knows {ours}): \
                 restore it with that one",
                path.display()
            ));
        }
        if have == 0 {
            return Err(format!("{} is not a Koma-1 database", path.display()));
        }
        sources.push((f, conn));
    }
    if sources.is_empty() {
        return Err(format!("{} has no {KOMA} or {ACCOUNTS}", from.display()));
    }
    let before = save_current(data)?;
    for (f, conn) in &sources {
        put(conn, &data.join(f)).map_err(|e| format!("{f}: {e}"))?;
    }
    let files: Vec<&'static str> = sources.iter().map(|(f, _)| *f).collect();
    let missing = settle(data, &files).map_err(|e| e.to_string())?;
    Ok(Restored {
        files,
        before,
        missing,
    })
}

/// Makes the two databases agree once `files` are put back. Returns how many
/// of the catalogue's books miss a file.
fn settle(data: &Path, files: &[&str]) -> Result<usize, crate::catalog::Error> {
    if !data.join(KOMA).is_file() {
        return Ok(0);
    }
    let c = Catalog::open(&data.join(KOMA))?;
    if files.contains(&KOMA) {
        // A file this catalogue had let go of may be a book's again since.
        c.forget_all_released()?;
    }
    if files.contains(&ACCOUNTS) {
        let accounts = Accounts::open(&data.join(ACCOUNTS))?;
        if files.contains(&KOMA) {
            // Both are of one moment: the changes after the catalogue's last
            // are still to be made, whatever was made since.
            crate::organise::restart_changes(data, &c)?;
        }
        // Older accounts would give a new change the number of one already
        // made, and it would be passed over.
        accounts.number_ops_after(c.last_op()?.max(crate::organise::taken_up(data)))?;
    }
    let mut missing = std::collections::HashSet::new();
    let present = crate::scrub::content_blobs(&data.join("blobs")).unwrap_or_default();
    let present: crate::catalog::Hashes = present.iter().map(|(_, h)| *h.as_bytes()).collect();
    for hash in c.stored_hashes()? {
        if !present.contains(&hash) {
            missing.extend(c.books_using(&hash)?.into_iter().map(|(id, _)| id));
        }
    }
    Ok(missing.len())
}

fn ours(file: &str) -> i64 {
    if file == KOMA {
        Catalog::SCHEMA
    } else {
        Accounts::SCHEMA
    }
}

/// Copies the databases there now into `backups/before-restore-…`. One too
/// damaged to copy is moved there as it is, with its log.
fn save_current(data: &Path) -> Result<Option<PathBuf>, String> {
    if !DATABASES.iter().any(|f| data.join(f).is_file()) {
        return Ok(None);
    }
    if let Ok(at) = named(data, &folder(data), "before-restore") {
        return Ok(Some(at));
    }
    let name = format!("before-restore-{}", stamp(crate::accounts::now()));
    whole(&folder(data), &name, |dir| {
        for f in DATABASES {
            for f in [f.to_owned(), format!("{f}-wal"), format!("{f}-shm")] {
                let at = data.join(&f);
                if at.exists() {
                    fs::rename(&at, dir.join(&f)).map_err(|e| format!("{f}: {e}"))?;
                }
            }
        }
        Ok(())
    })
    .map(Some)
}

/// `from` over the database at `to`, in one transaction.
fn put(from: &Connection, to: &Path) -> rusqlite::Result<()> {
    let mut out = Connection::open(to)?;
    out.busy_timeout(Duration::from_secs(10))?;
    out.pragma_update(None, "journal_mode", "WAL")?;
    copy(from, &mut out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn stamps_sort_by_time() {
        assert_eq!(super::stamp(0), "1970-01-01-000000");
        assert_eq!(super::stamp(86_399), "1970-01-01-235959");
        assert!(super::stamp(1_000_000_000) < super::stamp(1_000_000_001));
    }
}
