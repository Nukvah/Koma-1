//! Content-addressed blob store under the data directory, named by BLAKE3
//! hash: every book's bytes (M9, wave 2d), an archive's file as its original
//! `<hash>.<ext>` and a photo folder's images as their pages, hard-linked
//! from the library (no more space); pages that were compressed, inflated
//! once; chapters of EPUBs; and page copies.
//!
//! `blobs/ab/abcdef….png`: two-character fan-out keeps directories small.
//! A page's copies sit next to it, named by kind, width and the
//! `copies::VERSION` they were made with: `blobs/ab/abcdef….cover.600.c1.jpg`.
//! Copies of the chain before (`variants`) are named by width and version:
//! `blobs/ab/abcdef….720.v2.webp`, until the worker removes them.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("blobs"),
        }
    }

    pub fn path(&self, hash: &blake3::Hash, format: &str) -> PathBuf {
        let hex = hash.to_hex();
        self.root.join(&hex[..2]).join(format!("{hex}.{format}"))
    }

    /// Where a page's variant is kept.
    pub fn variant_path(
        &self,
        hash: &blake3::Hash,
        width: u32,
        version: i64,
        format: &str,
    ) -> PathBuf {
        self.path(hash, &variant_suffix(width, version, format))
    }

    /// Where a page's copy's file in `format` is kept.
    pub fn copy_path(
        &self,
        hash: &blake3::Hash,
        kind: crate::copies::Kind,
        width: u32,
        format: &str,
    ) -> PathBuf {
        self.copy_path_of(hash, kind, width, crate::copies::VERSION, format)
    }

    /// Where a page's copy made with `version`, in `format`, is kept.
    pub fn copy_path_of(
        &self,
        hash: &blake3::Hash,
        kind: crate::copies::Kind,
        width: u32,
        version: i64,
        format: &str,
    ) -> PathBuf {
        self.path(hash, &copy_suffix(kind, width, version, format))
    }

    /// A temporary file in the store, renamed into place by [`BlobStore::commit`].
    pub fn temp(&self) -> io::Result<(PathBuf, File)> {
        let dir = self.root.join("tmp");
        fs::create_dir_all(&dir)?;
        // Each name once: on Windows one just removed may not be free yet.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("{}-{n}", std::process::id()));
            match File::options().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((path, file)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Stores the file at `from` (a book's original) by its BLAKE3 hash, as
    /// `<hash>.<format>`, and returns the hash. A hard link where it can be
    /// (the library and the blob store are in one data folder, so the book
    /// takes no more space), a copy otherwise; nothing to do if that blob is
    /// there already.
    pub fn store_file(&self, from: &Path, format: &str) -> io::Result<blake3::Hash> {
        Ok(self.store_original(from, format)?.0)
    }

    /// As [`BlobStore::store_file`], also giving the file's CRC-32 (for a
    /// book's original: what a ZIP of books needs).
    pub fn store_original(&self, from: &Path, format: &str) -> io::Result<(blake3::Hash, u32)> {
        let (hash, crc) = sums_of(from)?;
        self.store_file_as(from, &hash, format)?;
        Ok((hash, crc))
    }

    /// As [`BlobStore::store_file`], for a file whose hash is known (a photo
    /// folder's image: its page hash). The caller vouches for the hash.
    pub fn store_file_as(&self, from: &Path, hash: &blake3::Hash, format: &str) -> io::Result<()> {
        let path = self.path(hash, format);
        if path.exists() {
            return Ok(());
        }
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        match fs::hard_link(from, &path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(_) => {
                let (temp, mut file) = self.temp()?;
                let copied =
                    io::copy(&mut fs::File::open(from)?, &mut file).and_then(|_| file.sync_all());
                if let Err(e) = copied {
                    let _ = crate::system::remove_file(&temp);
                    return Err(e);
                }
                self.commit(&temp, hash, format).map(drop)
            }
        }
    }

    /// Moves a finished temp file to its content address. If the blob is
    /// already there (same bytes), the temp file is dropped instead.
    pub fn commit(&self, temp: &Path, hash: &blake3::Hash, format: &str) -> io::Result<PathBuf> {
        let path = self.path(hash, format);
        if path.exists() {
            crate::system::remove_file(temp)?;
        } else {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            crate::system::rename(temp, &path)?;
        }
        Ok(path)
    }

    /// Stores `bytes` under their hash (and `format`), unless already
    /// there; returns the hash.
    pub fn put(&self, bytes: &[u8], format: &str) -> io::Result<blake3::Hash> {
        let hash = blake3::hash(bytes);
        if !self.path(&hash, format).exists() {
            let (temp, mut file) = self.temp()?;
            let written = io::Write::write_all(&mut file, bytes).and_then(|_| file.sync_all());
            if let Err(e) = written {
                let _ = crate::system::remove_file(&temp);
                return Err(e);
            }
            self.commit(&temp, &hash, format)?;
        }
        Ok(hash)
    }

    /// Removes leftovers of an interrupted scan.
    pub fn clean_temp(&self) -> io::Result<()> {
        match fs::remove_dir_all(self.root.join("tmp")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Whether a blob with this extension is a book's file: what nothing else
/// can make again, unlike a page, a chapter or a page copy.
fn is_book(ext: &str) -> bool {
    crate::drops::BOOK_EXTENSIONS
        .iter()
        .any(|b| b.eq_ignore_ascii_case(ext))
}

/// What a sweep did ([`BlobStore::sweep`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// Files deleted, and their bytes.
    pub files: usize,
    pub bytes: u64,
    /// Books' files the catalogue does not know, left where they are.
    pub unknown: usize,
}

impl BlobStore {
    /// Removes every blob not needed: a blob itself (`<hash>.<ext>`) unless
    /// its hash is in `own`, and a book's file only if it is in `released`
    /// too, so that a book the catalogue never knew (koma.db lost, or an
    /// older one put back) is kept and counted; a page copy
    /// (`<hash>.<kind>.<width>.c<n>.<format>`) unless its page's hash is in
    /// `made` and it is of this [`crate::copies::VERSION`], or of an older
    /// one for a page in `older` (still served until it is made again); a copy of the chain before schema 27
    /// (`<hash>.<width>.v<n>.<format>`) unless its page's hash is in `old`,
    /// the pages whose old copies are still listed. The temporary folder,
    /// and names that are not a hash, are left.
    pub fn sweep(
        &self,
        own: &HashSet<[u8; 32]>,
        released: &HashSet<[u8; 32]>,
        made: &HashSet<[u8; 32]>,
        older: &HashSet<[u8; 32]>,
        old: &HashSet<[u8; 32]>,
    ) -> io::Result<Swept> {
        let current = format!("c{}", crate::copies::VERSION);
        let mut swept = Swept::default();
        let dirs = match fs::read_dir(&self.root) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(swept),
            Err(e) => return Err(e),
        };
        for dir in dirs.flatten() {
            let name = dir.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.len() != 2 || !dir.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            for f in fs::read_dir(dir.path())?.flatten() {
                let file = f.file_name();
                let Some((hash, rest)) = file
                    .to_str()
                    .and_then(|n| n.split_once('.'))
                    .and_then(|(hex, rest)| Some((blake3::Hash::from_hex(hex).ok()?, rest)))
                else {
                    continue;
                };
                let parts: Vec<&str> = rest.split('.').collect();
                let keep = match parts.as_slice() {
                    [_] if own.contains(hash.as_bytes()) => true,
                    [ext] if is_book(ext) && !released.contains(hash.as_bytes()) => {
                        swept.unknown += 1;
                        true
                    }
                    [_] => false,
                    [_, _, v, _] if v.starts_with('c') => {
                        made.contains(hash.as_bytes())
                            && (*v == current || older.contains(hash.as_bytes()))
                    }
                    [_, v, _] if v.starts_with('v') => old.contains(hash.as_bytes()),
                    _ => made.contains(hash.as_bytes()),
                };
                if keep {
                    continue;
                }
                let len = f.metadata().map_or(0, |m| m.len());
                match crate::system::remove_file(f.path()) {
                    Ok(()) => {
                        swept.files += 1;
                        swept.bytes += len;
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(swept)
    }
}

/// BLAKE3 and CRC-32 of the bytes written through it.
#[derive(Default)]
struct Sums {
    hash: blake3::Hasher,
    crc: crate::archive::crc32::Crc32,
}

impl io::Write for Sums {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.hash.update(buf);
        self.crc.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The BLAKE3 hash and CRC-32 of a file: what [`BlobStore::store_original`]
/// stores it under, worked out apart (the scan does it while it reads the
/// book's pages). Read in large pieces, which BLAKE3 hashes many at once.
pub fn sums_of(path: &Path) -> io::Result<(blake3::Hash, u32)> {
    let mut sums = Sums::default();
    let mut file = fs::File::open(path)?;
    let mut buf = vec![0; 256 * 1024];
    loop {
        match io::Read::read(&mut file, &mut buf) {
            Ok(0) => break,
            Ok(n) => io::Write::write_all(&mut sums, &buf[..n])?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok((sums.hash.finalize(), sums.crc.finish()))
}

/// The CRC-32 of a file.
pub fn crc_of(path: &Path) -> io::Result<u32> {
    let mut sums = Sums::default();
    io::copy(&mut fs::File::open(path)?, &mut sums)?;
    Ok(sums.crc.finish())
}

/// Gives the originals stored before their CRC-32 was kept theirs (the
/// worker, once at start; nothing to do after). Errors are logged.
pub fn fill_crcs(data: &Path, catalog: &crate::catalog::Catalog) {
    let blobs = BlobStore::new(data);
    let Ok(todo) = catalog.originals_lacking_crc() else {
        return;
    };
    for (id, hash, ext) in todo {
        match crc_of(&blobs.path(&hash, &ext))
            .map_err(|e| e.to_string())
            .and_then(|crc| catalog.set_original_crc(id, crc).map_err(|e| e.to_string()))
        {
            Ok(()) => {}
            Err(e) => crate::log::error(
                "blobs: cannot take a book's CRC-32",
                &[("book", &id.to_string()), ("error", &e)],
            ),
        }
    }
}

/// Frees the blobs nothing in the catalogue needs any more (M9, wave 2d):
/// those of books erased from the trash, forgotten, or read again with
/// other pages, and a photo folder's images once packed into one archive
/// (their variants stay). The books of a takeout that can still be
/// downloaded are kept (7 days). A blob two books share stays while either is kept, the
/// trash's books included. A book's file the catalogue never knew is not
/// deleted but logged: koma.db may have been lost, or an older one put back,
/// and the file may be the only copy of the book. Returns how many of those
/// there are. Only the worker (or `koma scan`) calls it, never
/// while it is storing: what it stores is in the catalogue by the time it
/// calls this. Errors are logged.
pub fn free_unused(data: &Path, catalog: &crate::catalog::Catalog) -> usize {
    let swept = catalog
        .forget_unused_copies()
        .map_err(|e| e.to_string())
        .and_then(|()| catalog.used_hashes().map_err(|e| e.to_string()))
        .and_then(|(own, made)| {
            let old = catalog.pages_with_old_copies().map_err(|e| e.to_string())?;
            let older = catalog
                .pages_with_copies_before(crate::copies::VERSION)
                .map_err(|e| e.to_string())?;
            let released = catalog.released().map_err(|e| e.to_string())?;
            Ok((own, made, older, old, released))
        })
        .and_then(|(mut own, made, older, old, released)| {
            let mut held = HashSet::new();
            // A takeout that can still be downloaded keeps its books' bytes,
            // even if they were erased since.
            if let Ok(Some(a)) =
                crate::accounts::Accounts::open_read_only(&data.join("accounts.db"))
                && let Ok(live) = a.live_takeouts(crate::accounts::now())
            {
                for t in live {
                    if let Some(plan) = crate::takeout::Plan::from_json(&t.plan) {
                        held.extend(plan.hashes().map(|h| *h.as_bytes()));
                    }
                }
            }
            own.extend(&held);
            let swept = BlobStore::new(data)
                .sweep(&own, &released, &made, &older, &old)
                .map_err(|e| e.to_string())?;
            // Freed now, or a book's again; those held go later.
            catalog
                .forget_released(released.difference(&held))
                .map_err(|e| e.to_string())?;
            Ok(swept)
        });
    match swept {
        Ok(s) => {
            if s.files > 0 {
                crate::log::info(
                    "blobs: freed",
                    &[
                        ("files", &s.files.to_string()),
                        ("bytes", &s.bytes.to_string()),
                    ],
                );
            }
            if s.unknown > 0 {
                crate::log::error(
                    "blobs: stored books the catalogue does not know, kept: was koma.db lost, \
                     or an older one put back?",
                    &[("books", &s.unknown.to_string())],
                );
            }
            s.unknown
        }
        Err(e) => {
            crate::log::error("blobs: cannot free", &[("error", &e)]);
            0
        }
    }
}

/// `720.v1.webp`: the part of a variant's name after the page hash, as in
/// its URL.
pub fn variant_suffix(width: u32, version: i64, format: &str) -> String {
    format!("{width}.v{version}.{format}")
}

/// `cover.600.c2.avif`: the part of a copy's name after the page hash, as
/// in its URL.
pub fn copy_suffix(kind: crate::copies::Kind, width: u32, version: i64, format: &str) -> String {
    format!("{}.{width}.c{version}.{format}", kind.name())
}
