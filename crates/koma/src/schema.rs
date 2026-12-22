//! Databases another version of Koma-1 made: which way they differ, said the
//! same way in the log, on the pages and at `/healthz`.

use std::fmt;
use std::path::Path;

use rusqlite::{Connection, Error, OpenFlags};

/// A database whose schema is not this build's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mismatch {
    pub file: &'static str,
    pub have: i64,
    pub ours: i64,
}

impl Mismatch {
    /// From a newer Koma-1, so of no use to this one; otherwise it waits for
    /// its upgrade.
    pub fn newer(&self) -> bool {
        self.have > self.ours
    }
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { file, have, ours } = self;
        if self.newer() {
            write!(
                f,
                "{file} is from a newer Koma-1 (version {have}; this one knows {ours}) and is \
                 left as it is: use that Koma-1 again, or restore the backup made before its upgrade"
            )
        } else {
            write!(
                f,
                "{file} is not upgraded yet (version {have}, to be {ours})"
            )
        }
    }
}

impl std::error::Error for Mismatch {}

impl From<Mismatch> for Error {
    fn from(m: Mismatch) -> Self {
        Error::ToSqlConversionFailure(Box::new(m))
    }
}

/// The mismatch `e` tells of, if that is what it is.
pub fn mismatch(e: &Error) -> Option<Mismatch> {
    match e {
        Error::ToSqlConversionFailure(e) => e.downcast_ref().copied(),
        _ => None,
    }
}

pub fn version(conn: &Connection) -> Result<i64, Error> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
}

/// Fails unless `conn` has the schema `ours`.
pub fn same(conn: &Connection, file: &'static str, ours: i64) -> Result<(), Error> {
    match version(conn)? {
        have if have == ours => Ok(()),
        have => Err(Mismatch { file, have, ours }.into()),
    }
}

/// Fails if `conn` is from a newer Koma-1; otherwise its version.
pub fn not_newer(conn: &Connection, file: &'static str, ours: i64) -> Result<i64, Error> {
    match version(conn)? {
        have if have > ours => Err(Mismatch { file, have, ours }.into()),
        have => Ok(have),
    }
}

/// Fails if either database in `data` is from a newer Koma-1. Asked before
/// anything is opened for writing, so that neither is changed.
pub fn none_newer(data: &Path) -> Result<(), Error> {
    use crate::{accounts::Accounts, catalog::Catalog};
    for (file, ours) in [
        ("koma.db", Catalog::SCHEMA),
        ("accounts.db", Accounts::SCHEMA),
    ] {
        let path = data.join(file);
        if !path.is_file() {
            continue;
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        not_newer(&conn, file, ours)?;
    }
    Ok(())
}
