//! `koma scrub` (M11, wave 6): checks the stored data against itself.
//!
//! Run with the worker stopped (it takes the worker's lock): first the
//! blobs nothing needs are freed, as the worker does
//! ([`crate::blobs::free_unused`]; books' files the catalogue does not know
//! are kept and counted): those of books gone for good, page
//! copies of pages no longer in the library or of another
//! `copies::VERSION`, and copies of the chain before schema 27 no longer
//! listed in `old_copies`. Then every content blob
//! (`blobs/ab/<hash>.<ext>`) is read again and its BLAKE3 checked against
//! its name; page copies (`<hash>.<kind>.<width>.c<n>.jpg`, and
//! `<hash>.<width>.v<n>.<format>` from before schema 27) are named after
//! their page, not their bytes, and are skipped. A blob whose bytes differ
//! is a book changed in place (an imported file is a hard link to its blob)
//! or a bad disk: it is logged with the books it touches and left as it is.
//! Every blob the catalogue says is stored but is not on disk is logged as
//! missing. Changes of the journal left running or paused are counted: the
//! worker takes them up when it starts. The library folder is not checked:
//! it is taken in once and may be deleted after, so the blobs are the truth.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use crate::catalog::{Catalog, Hashes};
use crate::log;

/// What a scrub found.
#[derive(Debug, Default)]
pub struct Report {
    /// Content blobs read again.
    pub blobs: usize,
    /// Their bytes.
    pub bytes: u64,
    /// Blobs whose bytes no longer have the hash they are named by.
    pub changed: Vec<PathBuf>,
    /// Blobs that could not be read, and why.
    pub unreadable: Vec<(PathBuf, String)>,
    /// Hashes the catalogue says are stored, with no blob on disk.
    pub missing: Vec<blake3::Hash>,
    /// Books' files the catalogue does not know, kept (not an error: the
    /// catalogue's own books are all right).
    pub unknown: usize,
    /// Changes of the journal left running or paused.
    pub unfinished: usize,
}

impl Report {
    /// Nothing changed, unreadable or missing.
    pub fn clean(&self) -> bool {
        self.changed.is_empty() && self.unreadable.is_empty() && self.missing.is_empty()
    }
}

/// Scrubs the data folder `data`, whose catalogue is `catalog`; the caller
/// holds the worker's lock. Each finding is logged, then one summary line.
pub fn scrub(data: &Path, catalog: &Catalog) -> Result<Report, String> {
    let started = Instant::now();
    let unknown = crate::blobs::free_unused(data, catalog);

    let blobs = content_blobs(&data.join("blobs")).map_err(|e| e.to_string())?;
    let mut report = Report {
        blobs: blobs.len(),
        unknown,
        ..Report::default()
    };
    let present: Hashes = blobs.iter().map(|(_, h)| *h.as_bytes()).collect();
    for (path, outcome) in check_all(&blobs) {
        match outcome {
            Ok((bytes, true)) => report.bytes += bytes,
            Ok((bytes, false)) => {
                report.bytes += bytes;
                report.changed.push(path);
            }
            Err(e) => report.unreadable.push((path, e.to_string())),
        }
    }
    report.changed.sort();
    report.unreadable.sort();

    let mut missing: Vec<[u8; 32]> = catalog
        .stored_hashes()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|h| !present.contains(h))
        .collect();
    missing.sort_unstable();
    report.missing = missing.into_iter().map(blake3::Hash::from_bytes).collect();
    report.unfinished = catalog.unfinished_ops().map_err(|e| e.to_string())?.len();

    let named = |path: &Path| {
        path.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.split_once('.'))
            .and_then(|(hex, _)| blake3::Hash::from_hex(hex).ok())
    };
    for path in &report.changed {
        let books = named(path).map_or_else(String::new, |h| books(catalog, &h));
        log::error(
            "scrub: a blob's bytes changed",
            &[("path", &path.to_string_lossy()), ("books", &books)],
        );
    }
    for (path, e) in &report.unreadable {
        let books = named(path).map_or_else(String::new, |h| books(catalog, &h));
        log::error(
            "scrub: cannot read a blob",
            &[
                ("path", &path.to_string_lossy()),
                ("error", e),
                ("books", &books),
            ],
        );
    }
    for hash in &report.missing {
        log::error(
            "scrub: a blob is missing",
            &[("hash", &hash.to_hex()), ("books", &books(catalog, hash))],
        );
    }
    if report.unfinished > 0 {
        log::info(
            "scrub: changes not finished, taken up when the worker starts",
            &[("changes", &report.unfinished.to_string())],
        );
    }
    log::info(
        "scrub: done",
        &[
            ("blobs", &report.blobs.to_string()),
            ("bytes", &report.bytes.to_string()),
            ("changed", &report.changed.len().to_string()),
            ("unreadable", &report.unreadable.len().to_string()),
            ("missing", &report.missing.len().to_string()),
            ("unknown", &report.unknown.to_string()),
            ("unfinished", &report.unfinished.to_string()),
            ("ms", &started.elapsed().as_millis().to_string()),
        ],
    );
    Ok(report)
}

/// The books using `hash`, for a log line: `12 Starfall/v1.cbz, 14 …`.
fn books(catalog: &Catalog, hash: &blake3::Hash) -> String {
    match catalog.books_using(hash.as_bytes()) {
        Ok(books) => books
            .iter()
            .map(|(id, path)| format!("{id} {path}"))
            .collect::<Vec<_>>()
            .join(", "),
        Err(e) => format!("(cannot tell: {e})"),
    }
}

/// Every content blob under `root` (`ab/<hash>.<ext>`, one dot) with the
/// hash it is named by. Page copies, the temporary folder and names that
/// are not a hash are left out.
pub(crate) fn content_blobs(root: &Path) -> io::Result<Vec<(PathBuf, blake3::Hash)>> {
    let mut out = Vec::new();
    let dirs = match fs::read_dir(root) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for dir in dirs {
        let dir = dir?;
        let name = dir.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.len() != 2 || !dir.file_type()?.is_dir() {
            continue;
        }
        for f in fs::read_dir(dir.path())? {
            let f = f?;
            let file = f.file_name();
            let Some((hex, rest)) = file.to_str().and_then(|n| n.split_once('.')) else {
                continue;
            };
            if rest.contains('.') || !f.file_type()?.is_file() {
                continue;
            }
            if let Ok(hash) = blake3::Hash::from_hex(hex) {
                out.push((f.path(), hash));
            }
        }
    }
    Ok(out)
}

type Checked = (PathBuf, io::Result<(u64, bool)>);

/// Hashes every blob, on as many threads as there are CPUs: each one's
/// length and whether its bytes still have its hash.
fn check_all(blobs: &[(PathBuf, blake3::Hash)]) -> Vec<Checked> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(blobs.len().max(1));
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::with_capacity(blobs.len()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((path, hash)) = blobs.get(i) else {
                        break;
                    };
                    let got = hash_file(path, &mut buf).map(|(len, h)| (len, h == *hash));
                    out.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((path.clone(), got));
                }
            });
        }
    });
    out.into_inner().unwrap_or_else(|e| e.into_inner())
}

fn hash_file(path: &Path, buf: &mut [u8]) -> io::Result<(u64, blake3::Hash)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut len = 0u64;
    loop {
        match file.read(buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
                len += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok((len, hasher.finalize()))
}
