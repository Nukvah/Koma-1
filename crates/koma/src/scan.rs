//! The library scan: finds book files, queues them for indexing, and the
//! jobs that index each one and record every page's hash and location in the
//! catalogue.
//!
//! - A series is a folder; each CBZ, ZIP or CB7 in it is a book, and so is
//!   each photo folder.
//! - Stored pages are located in place (file, offset, length) and never copied.
//! - Compressed pages (deflated ZIP members, every 7z page) are decompressed
//!   once, here, into the blob store, so serving never decompresses anything.
//!
//! The scan is incremental. A folder whose modification time is unchanged
//! since it was last read is not read again: only its known subfolders are
//! looked at. A [`Check::Files`] scan also looks at each known book in those
//! folders, which catches a file overwritten in place (that does not change
//! its folder's time). Books whose size and modification time are unchanged
//! are never read again.
//!
//! Finding work and doing it are separate: the scan only queues an index job
//! per changed book, in the catalogue, and [`run_jobs`] works through the
//! queue. Each job is one transaction, so a worker killed in the middle of
//! one leaves the catalogue as it was, and the job runs again on restart.
//!
//! A file or folder that can't be read is recorded with its reason and
//! skipped; it never stops the scan, and is retried once it changes.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::archive::page::{PageError, PageLimits, copy_page};
use crate::archive::size::read_size;
use crate::archive::zip::{self, Limits, Method};
use crate::archive::{self};
use crate::blobs::BlobStore;
use crate::catalog::{
    self, Catalog, Chapter, Details, JobKind, MAX_ATTEMPTS, NewBook, Page, Place, Stamp, TocRow,
    Video,
};
use crate::epub;
use crate::log;
use crate::names;
use crate::variants;

/// A folder modified less than this long before it is read is read again
/// next time: file systems with coarse times (FAT, some network shares) could
/// otherwise hide a change made in the same second.
const SETTLE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Books read and stored.
    pub indexed: usize,
    /// Books looked at and found unchanged (not counting those in folders
    /// that were not read in a [`Check::Folders`] scan).
    pub unchanged: usize,
    /// Books that could not be read this time.
    pub failed: usize,
    /// Books gone from the library because their file vanished (remembered
    /// for a while, in case they come back).
    pub removed: usize,
    /// Books found again, moved, renamed or back after a while away, and
    /// relinked to their id without being read again.
    pub moved: usize,
    /// Folders read because they are new or changed.
    pub folders_read: usize,
    /// Why the last book indexed could not be put in the blob store, if
    /// it could not (it is then read from where it is until a later scan).
    pub unstored: Option<String>,
    /// Folders not read because their modification time is unchanged.
    pub folders_skipped: usize,
    /// Pages whose copies were made (or found impossible to make).
    pub variant_pages: usize,
}

/// How closely a scan looks at folders that have not changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// Only their modification time: the cheap periodic rescan.
    Folders,
    /// Also the size and time of every known book in them.
    Files,
}

#[derive(Debug)]
pub enum ScanError {
    Catalog(catalog::Error),
    Io(PathBuf, io::Error),
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::Catalog(e) => write!(f, "catalogue: {e}"),
            ScanError::Io(path, e) => write!(f, "{}: {e}", path.display()),
        }
    }
}

impl std::error::Error for ScanError {}

impl From<catalog::Error> for ScanError {
    fn from(e: catalog::Error) -> Self {
        ScanError::Catalog(e)
    }
}

/// Takes `library` into `catalog` with a [`Check::Files`] scan, if it was
/// not taken in yet ([`intake`]), and runs every queued job, writing
/// inflated pages under `data`.
pub fn scan(library: &Path, data: &Path, catalog: &mut Catalog) -> Result<ScanReport, ScanError> {
    let started = (Instant::now(), cpu_time());
    let mut report = intake(library, data, catalog, Check::Files)?;
    run_jobs(library, data, catalog, &mut report, &|| false)?;
    log_report(&report, started);
    Ok(report)
}

/// The intake's walk of `library`, whatever the catalogue says of it, and
/// every queued job: what an intake cut short by a stop does again (a
/// folder whose time has not changed is not read twice), and how tests
/// follow a folder they change.
pub fn walk(library: &Path, data: &Path, catalog: &mut Catalog) -> Result<ScanReport, ScanError> {
    let started = (Instant::now(), cpu_time());
    let mut report = discover(library, catalog, Check::Files)?;
    store_missing_blobs(library, data, catalog)?;
    run_jobs(library, data, catalog, &mut report, &|| false)?;
    log_report(&report, started);
    Ok(report)
}

/// The library folder's one-time intake (M9, wave 2d): its books found and
/// queued (their index jobs kept through a stop), and the catalogue told
/// it is done. After that the catalogue is the library and the folder is
/// not read again, whatever is put in it: books come by upload or import.
/// No folder, nothing to take in.
pub fn intake(
    library: &Path,
    data: &Path,
    catalog: &mut Catalog,
    check: Check,
) -> Result<ScanReport, ScanError> {
    if catalog.intake_done()? {
        return Ok(ScanReport::default());
    }
    let report = match fs::metadata(library) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => ScanReport::default(),
        _ => discover(library, catalog, check)?,
    };
    store_missing_blobs(library, data, catalog)?;
    catalog.set_intake_done()?;
    log::info(
        "scan: library folder taken in",
        &[("library", &library.to_string_lossy())],
    );
    Ok(report)
}

/// The CPU time the process has used so far, all its threads together.
pub fn cpu_time() -> std::time::Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    std::time::Duration::new(
        t.tv_sec.max(0) as u64,
        t.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

/// Logs a finished scan, started at `started`: the time, and the process's
/// CPU time then ([`cpu_time`]). `cpu_ms` over `ms` is how many CPUs the
/// scan kept busy on average.
pub fn log_report(report: &ScanReport, (started, cpu_started): (Instant, std::time::Duration)) {
    log::info(
        "scan: done",
        &[
            ("indexed", &report.indexed.to_string()),
            ("unchanged", &report.unchanged.to_string()),
            ("failed", &report.failed.to_string()),
            ("removed", &report.removed.to_string()),
            ("moved", &report.moved.to_string()),
            ("folders_read", &report.folders_read.to_string()),
            ("folders_skipped", &report.folders_skipped.to_string()),
            ("variant_pages", &report.variant_pages.to_string()),
            ("ms", &started.elapsed().as_millis().to_string()),
            (
                "cpu_ms",
                &cpu_time()
                    .saturating_sub(cpu_started)
                    .as_millis()
                    .to_string(),
            ),
        ],
    );
}

/// Walks the library and queues an index job for every new or changed book.
/// Books and folders that are gone are forgotten at once: Koma-1 keeps the
/// library and nothing else writes there, so a book that vanished is not
/// coming back from a drive mounted late or a move made outside.
pub fn discover(
    library: &Path,
    catalog: &mut Catalog,
    check: Check,
) -> Result<ScanReport, ScanError> {
    // If the library itself can't be read (not mounted, say), stop here
    // rather than forget every book.
    let meta = fs::metadata(library).map_err(|e| ScanError::Io(library.into(), e))?;
    if !meta.is_dir() {
        return Err(ScanError::Io(
            library.into(),
            io::Error::new(io::ErrorKind::NotADirectory, "not a folder"),
        ));
    }
    let now = unix_now();
    let mut walker = Walker {
        library,
        catalog,
        check,
        report: ScanReport::default(),
        now,
    };
    walker.visit("", None, &meta)?;
    walker.catalog.purge_gone(now + 1)?;
    Ok(walker.report)
}

struct Walker<'a> {
    library: &'a Path,
    catalog: &'a mut Catalog,
    check: Check,
    report: ScanReport,
    now: i64,
}

impl Walker<'_> {
    fn abs(&self, rel: &str) -> PathBuf {
        if rel.is_empty() {
            self.library.to_path_buf()
        } else {
            self.library.join(rel)
        }
    }

    /// Visits the folder `rel`. Returns whether it and everything under it
    /// was read; if not, its parent is read again next time.
    fn visit(
        &mut self,
        rel: &str,
        parent: Option<&str>,
        meta: &Metadata,
    ) -> Result<bool, ScanError> {
        let mtime = mtime_ns(meta);
        if self.catalog.folder_mtime(rel)? == Some(Some(mtime)) {
            self.report.folders_skipped += 1;
            if self.check == Check::Files {
                self.check_known_files(rel)?;
            }
            let mut complete = true;
            for child in self.catalog.subfolders(rel)? {
                match fs::symlink_metadata(self.abs(&child)) {
                    Ok(m) if m.is_dir() => complete &= self.visit(&child, Some(rel), &m)?,
                    _ => self.report.removed += self.catalog.remove_tree(&child, self.now)?,
                }
            }
            return Ok(complete);
        }

        self.report.folders_read += 1;
        let listing = match list_folder(self.library, rel) {
            Ok(found) => found,
            Err(e) => {
                let e = e.to_string();
                log::error("scan: skipped a folder", &[("path", rel), ("error", &e)]);
                self.catalog
                    .record_error(rel, parent.unwrap_or(""), None, &e)?;
                return Ok(false);
            }
        };
        if !rel.is_empty() {
            self.catalog.remove_error(rel)?;
        }

        // The books here: each archive, or the folder itself if it is a
        // photo folder.
        let books: Vec<(String, Stamp)> = match listing.photo_stamp(meta) {
            Some(stamp) if !rel.is_empty() => vec![(rel.to_owned(), stamp)],
            _ => listing
                .archives
                .iter()
                .map(|(path, m)| (path.clone(), (m.len(), mtime_ns(m))))
                .collect(),
        };
        let mut present = HashSet::new();
        for (path, stamp) in &books {
            present.insert(path.as_str());
            if self.catalog.book_stamp(path)? == Some(*stamp)
                || self.catalog.error_stamp(path)? == Some(*stamp)
            {
                self.report.unchanged += 1;
            } else {
                self.catalog.enqueue(JobKind::Index, path)?;
            }
        }
        for (path, _, _) in self.catalog.books_in(rel)? {
            if !present.contains(path.as_str()) && self.catalog.vanish_book(&path, self.now)? {
                self.report.removed += 1;
            }
        }
        let dirs = &listing.dirs;
        let dir_names: HashSet<&str> = dirs.iter().map(|(d, _)| d.as_str()).collect();
        for (path, _) in self.catalog.errors_in(rel)? {
            if !present.contains(path.as_str()) && !dir_names.contains(path.as_str()) {
                self.catalog.remove_error(&path)?;
            }
        }
        for child in self.catalog.subfolders(rel)? {
            if !dir_names.contains(child.as_str()) {
                self.report.removed += self.catalog.remove_tree(&child, self.now)?;
            }
        }

        let mut complete = true;
        for (child, meta) in dirs {
            complete &= self.visit(child, Some(rel), meta)?;
        }
        // Recorded last: if the scan stops before this, the folder is read
        // again next time, so nothing below it can be missed.
        let settled = complete && !recently_modified(meta);
        self.catalog
            .set_folder(rel, parent, settled.then_some(mtime))?;
        Ok(complete)
    }

    /// Re-checks the books of a folder that was not read, by size and time.
    /// A photo folder's own images are listed for this.
    fn check_known_files(&mut self, rel: &str) -> Result<(), ScanError> {
        for (path, size, mtime) in self.catalog.books_in(rel)? {
            match self.current_stamp(&path) {
                Some(stamp) if stamp == (size, mtime) => self.report.unchanged += 1,
                Some(_) => {
                    self.catalog.enqueue(JobKind::Index, &path)?;
                }
                None => {
                    if self.catalog.vanish_book(&path, self.now)? {
                        self.report.removed += 1;
                    }
                }
            }
        }
        for (path, stamp) in self.catalog.errors_in(rel)? {
            let Some(stamp) = stamp else { continue };
            match self.current_stamp(&path) {
                Some(now) if now == stamp => {}
                Some(_) => {
                    self.catalog.enqueue(JobKind::Index, &path)?;
                }
                None => self.catalog.remove_error(&path)?,
            }
        }
        Ok(())
    }

    /// The stamp a book has now: an archive's, or a photo folder's. `None`
    /// if it is gone or no longer a book.
    fn current_stamp(&self, rel: &str) -> Option<Stamp> {
        let meta = fs::symlink_metadata(self.abs(rel)).ok()?;
        if meta.is_file() {
            Some((meta.len(), mtime_ns(&meta)))
        } else if meta.is_dir() {
            list_folder(self.library, rel).ok()?.photo_stamp(&meta)
        } else {
            None
        }
    }
}

/// Entries found in a folder: paths relative to the library, with metadata.
pub(crate) type Found = Vec<(String, Metadata)>;

/// What is directly in a folder that matters to the scan (and to an import,
/// [`crate::import`], which finds books by the same rules).
pub(crate) struct Listing {
    pub(crate) dirs: Found,
    /// Book archives: CBZ and ZIP.
    pub(crate) archives: Found,
    /// Page images.
    pub(crate) images: Found,
    /// Videos (a photo set's, M10).
    pub(crate) videos: Found,
    /// Metadata files (`ComicInfo.xml`, `metadata.json`).
    pub(crate) meta: Found,
}

impl Listing {
    /// A photo folder holds images or videos and nothing else that is read
    /// (no archives, no subfolders): it is one book, each image a page, its
    /// videos between them. A series folder with a `cover.jpg` next to its
    /// volumes is not one.
    ///
    /// Its stamp is the total size of its images, videos and metadata files
    /// and the latest time of the folder and those files, so adding,
    /// removing or overwriting one changes it.
    pub(crate) fn photo_stamp(&self, folder: &Metadata) -> Option<Stamp> {
        if (self.images.is_empty() && self.videos.is_empty())
            || !self.archives.is_empty()
            || !self.dirs.is_empty()
        {
            return None;
        }
        let files = || self.images.iter().chain(&self.videos).chain(&self.meta);
        let size = files().map(|(_, m)| m.len()).sum();
        let mtime = files()
            .map(|(_, m)| mtime_ns(m))
            .fold(mtime_ns(folder), i64::max);
        Some((size, mtime))
    }
}

/// Lists a folder. Paths are relative to the library; hidden entries and
/// symbolic links are skipped.
pub(crate) fn list_folder(library: &Path, rel: &str) -> io::Result<Listing> {
    let mut listing = Listing {
        dirs: Vec::new(),
        archives: Vec::new(),
        images: Vec::new(),
        videos: Vec::new(),
        meta: Vec::new(),
    };
    let dir = if rel.is_empty() {
        library.to_path_buf()
    } else {
        library.join(rel)
    };
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            let lossy = entry.path().to_string_lossy().into_owned();
            log::error(
                "scan: skipped a name that is not UTF-8",
                &[("path", &lossy)],
            );
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let meta = entry.metadata()?; // does not follow symlinks
        let child = if rel.is_empty() {
            name.to_owned()
        } else {
            format!("{rel}/{name}")
        };
        if meta.is_dir() {
            listing.dirs.push((child, meta));
        } else if meta.is_file() && is_archive(name) {
            listing.archives.push((child, meta));
        } else if meta.is_file() && archive::is_page_name(name) {
            listing.images.push((child, meta));
        } else if meta.is_file() && crate::video::is_video_name(name) {
            listing.videos.push((child, meta));
        } else if meta.is_file() && crate::meta::layer_of(name).is_some() {
            listing.meta.push((child, meta));
        }
    }
    Ok(listing)
}

fn recently_modified(meta: &Metadata) -> bool {
    match meta.modified() {
        Ok(t) => SystemTime::now()
            .duration_since(t)
            .map_or(true, |age| age < SETTLE),
        Err(_) => true,
    }
}

/// Works through the job queue until it is empty or `should_stop` says so
/// (checked between jobs). Counts go into `report`.
pub fn run_jobs(
    library: &Path,
    data: &Path,
    catalog: &mut Catalog,
    report: &mut ScanReport,
    should_stop: &dyn Fn() -> bool,
) -> Result<(), ScanError> {
    let blobs = BlobStore::new(data);
    blobs
        .clean_temp()
        .map_err(|e| ScanError::Io(data.join("blobs"), e))?;
    // Once the queue is empty, pages still needing copies are looked for
    // once: new books, new covers, changed settings, older versions.
    let mut looked_for_variants = false;
    while !should_stop() {
        let Some(job) = catalog.claim_job()? else {
            if !looked_for_variants {
                looked_for_variants = true;
                // Indexing is done: bring search up to date before the
                // (long) copies work starts.
                if report.indexed + report.removed + report.moved > 0
                    || catalog.search_needs_filling()?
                {
                    catalog.rebuild_search()?;
                }
                crate::copies::retry_failed(data, catalog)?;
                if catalog.queue_copies(crate::copies::VERSION)? > 0 {
                    continue;
                }
            }
            // Every page has its copies: the covers' colours, for those
            // that have none yet (new books, and every cover the first time
            // after schema 22).
            crate::colour::fill(library, &blobs, catalog, should_stop)?;
            // The old chain's copies of pages that have their new ones
            // (catalogue schema 27), in batches.
            crate::copies::remove_old(&blobs, catalog, should_stop)?;
            // Then books waiting to be converted, one at a time: each one's
            // page copies are made before the next.
            match crate::convert::step(library, data, catalog, should_stop)? {
                crate::convert::Step::Did => continue,
                crate::convert::Step::Nothing | crate::convert::Step::Stopped => break,
            }
        };
        if job.attempts > MAX_ATTEMPTS && job.kind == JobKind::Variants {
            crate::copies::give_up_page(catalog, &job.path)?;
            catalog.finish_job(job.id)?;
            catalog.enqueue(JobKind::Variants, &job.path)?;
            continue;
        }
        if job.attempts > MAX_ATTEMPTS {
            let e = format!(
                "gave up after {MAX_ATTEMPTS} attempts: the worker stopped while reading it each time"
            );
            log::error(
                "scan: skipped a book",
                &[("path", &job.path), ("error", &e)],
            );
            catalog.record_error(&job.path, folder_of(&job.path), None, &e)?;
            catalog.vanish_book(&job.path, unix_now())?;
            catalog.finish_job(job.id)?;
            report.failed += 1;
            continue;
        }
        // Whether the job was stopped between pages, or why it failed.
        let ran: Result<bool, ScanError> = match job.kind {
            JobKind::Index => {
                index_job(library, &blobs, catalog, &job.path, report).map(|()| false)
            }
            JobKind::Variants => {
                // A job the worker died on runs one page at a time, so that
                // the page that kills it is found (`copies::give_up_page`).
                let one_at_a_time = job.attempts > 1;
                crate::copies::run_job(
                    library,
                    &blobs,
                    catalog,
                    &job.path,
                    should_stop,
                    one_at_a_time,
                )
                .map(|(end, pages)| {
                    report.variant_pages += pages;
                    end == variants::JobEnd::Stopped
                })
            }
        };
        match ran {
            Ok(false) => {}
            Ok(true) => {
                catalog.release_job(job.id)?;
                break;
            }
            // A disk or catalogue error: the job goes back in the queue,
            // not counted as an attempt (the worker did not die on it), and
            // the worker tries the queue again a little later.
            Err(e) => {
                let _ = catalog.release_job(job.id);
                return Err(e);
            }
        }
        catalog.finish_job(job.id)?;
    }
    Ok(())
}

/// Indexes one book (an archive or a photo folder) and stores it, or
/// records why it can't be read.
fn index_job(
    library: &Path,
    blobs: &BlobStore,
    catalog: &mut Catalog,
    rel: &str,
    report: &mut ScanReport,
) -> Result<(), ScanError> {
    index_from(library, rel, rel, blobs, catalog, report)
}

/// Indexes the book at `src_root/src_rel` (an archive, or a photo folder)
/// as the book at `rel` in the library: its bytes are read from where they
/// are (the library's intake, a staged upload, a folder imported) and kept
/// in the blob store; its name and place are `rel`'s, in the catalogue
/// alone (M9, wave 2d).
fn index_from(
    src_root: &Path,
    src_rel: &str,
    rel: &str,
    blobs: &BlobStore,
    catalog: &mut Catalog,
    report: &mut ScanReport,
) -> Result<(), ScanError> {
    let path = src_root.join(src_rel);
    // The stamp is taken before reading: if the book changes meanwhile, the
    // next scan sees a different one and reads it again.
    let meta = fs::symlink_metadata(&path).ok();
    let found = match &meta {
        Some(m) if m.is_file() => Some(((m.len(), mtime_ns(m)), Source::Archive)),
        Some(m) if m.is_dir() => list_folder(src_root, src_rel)
            .ok()
            .and_then(|l| Some((l.photo_stamp(m)?, Source::Photos(l)))),
        _ => None,
    };
    let Some((stamp, source)) = found else {
        // Gone (or no longer a book) since it was queued.
        if catalog.vanish_book(rel, unix_now())? {
            report.removed += 1;
        }
        catalog.remove_error(rel)?;
        return Ok(());
    };
    let (folder, name, (series_path, series_name)) = match source {
        Source::Archive => (folder_of(rel), stem(rel), series_of(rel)),
        // A photo folder is its own folder, and is named as it is, dots and all.
        Source::Photos(_) => (rel, last_part(rel), series_of_folder(rel)),
    };
    let place = Place {
        path: rel,
        folder,
        name,
        series_path: &series_path,
        series_name: &series_name,
    };
    // A book already known at its path, unchanged, is not read again. A file
    // at a new path is a new book: Koma-1 moves books itself, through the
    // journal, so it has nothing to guess.
    let known = match catalog.book_at(rel)? {
        Some((id, old, gone)) if old == stamp => Some((id, gone)),
        _ => None,
    };
    if let Some((id, gone)) = known {
        catalog.relink(id, &place)?;
        if gone {
            report.moved += 1;
        } else {
            report.unchanged += 1;
        }
        return Ok(());
    }
    let plain = |r: Result<Indexed, String>| r.map(|(p, v, m)| (p, v, m, Epub::default()));
    // An archive's own hash and CRC-32 (to store it under) are worked out
    // while its pages are read, on a thread of their own: both are mostly
    // hashing, and the book's copies wait for them.
    let (read, sums) = std::thread::scope(|scope| {
        let sums =
            matches!(source, Source::Archive).then(|| scope.spawn(|| crate::blobs::sums_of(&path)));
        let read = match &source {
            Source::Archive if is_epub(rel) => {
                index_epub(&path, blobs).map(|(p, m, e)| (p, Vec::new(), m, e))
            }
            Source::Archive if let Some(format) = sandboxed(rel) => {
                plain(index_sandboxed(&path, format, blobs))
            }
            Source::Archive => plain(index_book(&path, blobs)),
            Source::Photos(listing) => {
                plain(index_photos(src_root, listing)).map(|(mut p, mut v, m, e)| {
                    // Its files are named under `rel`, where it is in the library.
                    let under = |f: &mut Option<String>| {
                        if let Some(rest) = f.as_deref().and_then(|f| f.strip_prefix(src_rel)) {
                            *f = Some(format!("{rel}{rest}"));
                        }
                    };
                    p.iter_mut().for_each(|page| under(&mut page.file));
                    v.iter_mut().for_each(|video| under(&mut video.file));
                    (p, v, m, e)
                })
            }
        };
        let sums = sums.and_then(|t| {
            t.join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p))
                .ok()
        });
        (read, sums)
    });
    match read {
        Ok((pages, videos, mut meta_files, epub)) => {
            // Written next to an archive by Koma-1: over what is inside it.
            if matches!(source, Source::Archive)
                && let Some(side) = sidecar_meta(src_root, src_rel)
            {
                meta_files.push(side);
            }
            // An EPUB's own metadata is the weakest layer.
            let meta = crate::meta::merge(epub.meta, crate::meta::read(&meta_files));
            let details = details(name, &meta);
            let book = catalog.replace_book(
                &NewBook {
                    series_path: &series_path,
                    series_name: &series_name,
                    details: &details,
                    path: rel,
                    folder,
                    name,
                    size: stamp.0,
                    mtime: stamp.1,
                    pages: &pages,
                    videos: &videos,
                    chapters: &epub.chapters,
                    toc: &epub.toc,
                },
                unix_now(),
            )?;
            // Its bytes in the blob store, where pages are read from.
            report.unstored = store_blobs(src_root, src_rel, blobs, catalog, book, sums).err();
            report.indexed += 1;
        }
        Err(e) => {
            log::error("scan: skipped a book", &[("path", rel), ("error", &e)]);
            catalog.record_error(rel, folder, Some(stamp), &e)?;
            catalog.vanish_book(rel, unix_now())?;
            report.failed += 1;
        }
    }
    Ok(())
}

/// Puts a book's bytes in the blob store (M9, wave 2d), where serving and the
/// worker read them: an archive's file as its original (`<hash>.<ext>`), a
/// photo folder's images each as its page's blob. A hard link where it can
/// be, so the book takes no more space. A failure is logged: the book is
/// read from the library meanwhile, and stored at the next scan.
/// `sums`: an archive's hash and CRC-32 ([`crate::blobs::sums_of`]), if
/// they were worked out already.
pub fn store_blobs(
    src_root: &Path,
    rel: &str,
    blobs: &BlobStore,
    catalog: &Catalog,
    book: i64,
    sums: Option<(blake3::Hash, u32)>,
) -> Result<(), String> {
    let stored = (|| -> Result<(), String> {
        let path = src_root.join(rel);
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.is_file() {
            let ext = rel.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase();
            let (hash, crc) = match sums {
                Some(sums) => blobs.store_file_as(&path, &sums.0, &ext).map(|()| sums),
                None => blobs.store_original(&path, &ext),
            }
            .map_err(|e| e.to_string())?;
            catalog
                .set_original(book, &hash, &ext, crc)
                .map_err(|e| e.to_string())?;
        } else if meta.is_dir() {
            for (number, hash, format, file) in
                catalog.pages_in_files(book).map_err(|e| e.to_string())?
            {
                // Named under its place in the library; read from where it is.
                let name = file.rsplit('/').next().unwrap_or(&file);
                let image = path.join(name);
                let got = blobs
                    .store_file(&image, &format)
                    .map_err(|e| e.to_string())?;
                // An image changed since it was indexed is read again, not stored.
                if got != hash {
                    return Err(format!("{file} changed since it was read"));
                }
                catalog
                    .set_page_stored(book, number)
                    .map_err(|e| e.to_string())?;
            }
            for (number, hash, format, file) in
                catalog.videos_in_files(book).map_err(|e| e.to_string())?
            {
                let name = file.rsplit('/').next().unwrap_or(&file);
                let got = blobs
                    .store_file(&path.join(name), &format)
                    .map_err(|e| e.to_string())?;
                if got != hash {
                    return Err(format!("{file} changed since it was read"));
                }
                catalog
                    .set_video_stored(book, number)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })();
    if let Err(e) = &stored {
        log::error(
            "scan: a book's bytes are not in the blob store yet",
            &[("path", rel), ("error", e)],
        );
    }
    stored
}

/// Stores the bytes of every present book not in the blob store yet (those
/// indexed before wave 2d, or whose storing failed): once a scan, after it.
pub fn store_missing_blobs(
    library: &Path,
    data: &Path,
    catalog: &Catalog,
) -> Result<usize, ScanError> {
    let blobs = BlobStore::new(data);
    let mut n = 0;
    for (book, rel) in catalog.books_lacking_blobs()? {
        // A photo folder has no original: only its pages still in files count.
        let photos = fs::symlink_metadata(library.join(&rel)).is_ok_and(|m| m.is_dir());
        if photos
            && catalog.pages_in_files(book)?.is_empty()
            && catalog.videos_in_files(book)?.is_empty()
        {
            continue;
        }
        let _ = store_blobs(library, &rel, &blobs, catalog, book, None);
        n += 1;
    }
    Ok(n)
}

/// Indexes the one book at `src_root/src_rel` at once as the book at `rel`
/// (an upload just filed, a book imported), without a scan; its page
/// variants follow as soon as the change that placed it is done.
/// Returns its id, or why it could not be read.
pub fn index_now(
    src_root: &Path,
    src_rel: &str,
    data: &Path,
    catalog: &mut Catalog,
    rel: &str,
) -> Result<i64, String> {
    let blobs = BlobStore::new(data);
    let mut report = ScanReport::default();
    index_from(src_root, src_rel, rel, &blobs, catalog, &mut report).map_err(|e| e.to_string())?;
    if report.failed > 0 {
        let why = catalog
            .errors()
            .ok()
            .and_then(|all| all.into_iter().find(|(p, _)| p == rel).map(|(_, e)| e))
            .unwrap_or_else(|| "it could not be read".into());
        return Err(why);
    }
    let id = match catalog.book_at(rel).map_err(|e| e.to_string())? {
        Some((id, _, _)) => id,
        None => return Err("it could not be read".into()),
    };
    // Its bytes are kept nowhere else once the change is done: not stored,
    // it is not in the library.
    if let Some(why) = report.unstored {
        catalog
            .vanish_book(rel, unix_now())
            .map_err(|e| e.to_string())?;
        return Err(format!("it could not be stored: {why}"));
    }
    Ok(id)
}

/// Finds a set's videos again in its book's file, once that file was written
/// anew (converted, or its original had back): each video by its name and
/// length, at its new offset. A video not found there stays where it was.
pub fn relocate_videos(
    blobs: &BlobStore,
    catalog: &mut Catalog,
    book: i64,
) -> Result<(), ScanError> {
    let mut videos = catalog.videos_of(book)?;
    if videos.is_empty() {
        return Ok(());
    }
    let Some((hash, ext)) = catalog.original(book)? else {
        return Ok(());
    };
    let path = blobs.path(&hash, &ext);
    let Ok(entries) = zip::read_file_index(&path, &Limits::default()) else {
        return Ok(());
    };
    let found = archive::videos(&entries);
    for v in &mut videos {
        if let Some(e) = found.iter().find(|e| {
            last_part(&e.name) == v.name
                && e.uncompressed_size == v.length
                && e.method == Method::Stored
        }) {
            v.offset = Some(e.data_offset);
            v.file = None;
        }
    }
    catalog.set_videos(book, &videos)?;
    Ok(())
}

/// Where a book at `rel` belongs, as the scan would place it: its folder,
/// name, and series `(key, name)`. `photos`: a photo folder.
pub(crate) fn place_of(rel: &str, photos: bool) -> (String, String, (String, String)) {
    if photos {
        (
            rel.to_owned(),
            last_part(rel).to_owned(),
            series_of_folder(rel),
        )
    } else {
        (
            folder_of(rel).to_owned(),
            stem(rel).to_owned(),
            series_of(rel),
        )
    }
}

/// The `metadata.json` Koma-1 writes for a book, relative to the library:
/// next to an archive (`Starfall v07.metadata.json`), inside a photo folder.
pub fn sidecar_of(rel: &str, photos: bool) -> String {
    if photos {
        format!("{rel}/metadata.json")
    } else {
        match folder_of(rel) {
            "" => format!("{}.metadata.json", stem(rel)),
            dir => format!("{dir}/{}.metadata.json", stem(rel)),
        }
    }
}

/// An archive's `metadata.json` next to it, as the strongest layer.
fn sidecar_meta(library: &Path, rel: &str) -> Option<(usize, Vec<u8>)> {
    let path = library.join(sidecar_of(rel, false));
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > crate::meta::MAX_META_BYTES {
        return None;
    }
    let layer = crate::meta::layer_of("metadata.json")?;
    Some((layer, fs::read(path).ok()?))
}

/// What only an EPUB has: its chapters, contents and package metadata.
#[derive(Default)]
struct Epub {
    chapters: Vec<Chapter>,
    toc: Vec<TocRow>,
    meta: crate::meta::Meta,
}

enum Source {
    Archive,
    /// A photo folder, with its images and metadata files.
    Photos(Listing),
}

/// The folder a file is in, relative to the library; `""` for the root.
pub(crate) fn folder_of_path(rel: &str) -> &str {
    folder_of(rel)
}

/// The folder a file is in, relative to the library; `""` for the root.
fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Book files: `.cbz`, `.zip` (photo sets are often kept as plain zips),
/// 7z (`.cb7`, `.7z`), RAR (`.cbr`, `.rar`), PDF and EPUB.
fn is_archive(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && ["cbz", "zip", "cb7", "7z", "cbr", "rar", "pdf", "epub"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
    })
}

/// An EPUB book (`.epub`).
pub fn is_epub(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("epub"))
}

/// The sandboxed decoder a book is read with, by its extension: 7z
/// (`.cb7`, `.7z`), RAR (`.cbr`, `.rar`) and PDF.
pub fn sandboxed(name: &str) -> Option<crate::sandbox::Format> {
    let (_, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    match ext.as_str() {
        "cb7" | "7z" => Some(crate::sandbox::Format::SevenZ),
        "cbr" | "rar" => Some(crate::sandbox::Format::Rar),
        "pdf" => Some(crate::sandbox::Format::Pdf),
        _ => None,
    }
}

/// What a sandboxed read of the book at `path` may take.
pub fn limits_for(format: crate::sandbox::Format, path: &Path) -> crate::sandbox::Limits {
    match format {
        crate::sandbox::Format::Pdf | crate::sandbox::Format::PdfCheck => {
            crate::sandbox::Limits::pdf(fs::metadata(path).map_or(0, |m| m.len()))
        }
        _ => crate::sandbox::Limits::default(),
    }
}

/// Books in a series named "Unsorted": loose files in the library root whose
/// name is only a number (`Ch. 12.cbz`).
pub const UNSORTED: &str = "Unsorted";

/// The series a book file belongs to, as `(key, name)`: its folder. A book
/// loose in the library root goes in the series its file name names
/// (`Starfall - Ch. 03.cbz` → Starfall), so loose chapters of one series
/// group together; the key of such a series starts with a NUL, which no
/// folder name has.
fn series_of(rel: &str) -> (String, String) {
    match rel.rsplit_once('/') {
        Some((dir, _)) => (dir.to_owned(), last_part(dir).to_owned()),
        None => {
            let parsed = names::book_name(stem(rel));
            let name = match parsed.series {
                Some(series) => series,
                None if parsed.number.is_some() => UNSORTED.to_owned(),
                None => stem(rel).to_owned(),
            };
            (format!("\0{}", name.to_lowercase()), name)
        }
    }
}

/// The series a photo folder belongs to: the folder above it, or the photo
/// folder itself in the root.
fn series_of_folder(rel: &str) -> (String, String) {
    match rel.rsplit_once('/') {
        Some((dir, _)) => (dir.to_owned(), last_part(dir).to_owned()),
        None => (rel.to_owned(), rel.to_owned()),
    }
}

fn last_part(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn stem(rel: &str) -> &str {
    let file = last_part(rel);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// Most pages a photo folder may have.
const MAX_PHOTO_PAGES: usize = 10_000;

/// Indexes a photo folder: each image is a page, read in place from its own
/// file. `cover.*` comes first, then natural order.
fn index_photos(library: &Path, listing: &Listing) -> Result<Indexed, String> {
    let images = &listing.images;
    if images.len() > MAX_PHOTO_PAGES {
        return Err(format!("too many pages: over {MAX_PHOTO_PAGES}"));
    }
    let limits = PageLimits::default();
    let mut order: Vec<&(String, Metadata)> = images.iter().collect();
    order.sort_by(|(a, _), (b, _)| {
        is_cover(b)
            .cmp(&is_cover(a))
            .then_with(|| crate::natsort::compare_paths(a, b))
    });
    let pages = order
        .into_iter()
        .enumerate()
        .map(|(number, (rel, meta))| {
            if meta.len() > limits.max_bytes {
                return Err(format!("{}: page over limit: too large", last_part(rel)));
            }
            let mut file = File::open(library.join(rel)).map_err(|e| e.to_string())?;
            let mut hasher = blake3::Hasher::new();
            let read = io::copy(&mut (&mut file).take(limits.max_bytes + 1), &mut hasher)
                .map_err(|e| format!("{}: read error: {e}", last_part(rel)))?;
            if read != meta.len() {
                return Err(format!("{}: changed while being read", last_part(rel)));
            }
            let size = read_size(&file, 0, read);
            Ok(Page {
                number: number as i64,
                hash: hasher.finalize(),
                format: format_of(rel),
                length: read,
                offset: Some(0),
                file: Some(rel.clone()),
                size,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let names: Vec<&str> = {
        let mut o: Vec<&(String, Metadata)> = images.iter().collect();
        o.sort_by(|(a, _), (b, _)| {
            is_cover(b)
                .cmp(&is_cover(a))
                .then_with(|| crate::natsort::compare_paths(a, b))
        });
        o.into_iter().map(|(n, _)| n.as_str()).collect()
    };
    let mut found = listing.videos.iter().collect::<Vec<_>>();
    found.sort_by(|(a, _), (b, _)| crate::natsort::compare_paths(a, b));
    let videos = found
        .into_iter()
        .enumerate()
        .map(|(number, (rel, meta))| {
            if meta.len() > crate::video::MAX_VIDEO_BYTES {
                return Err(format!("{}: video over limit: too large", last_part(rel)));
            }
            let mut file = File::open(library.join(rel)).map_err(|e| e.to_string())?;
            let mut hasher = blake3::Hasher::new();
            let read = io::copy(&mut (&mut file).take(meta.len() + 1), &mut hasher)
                .map_err(|e| format!("{}: read error: {e}", last_part(rel)))?;
            if read != meta.len() {
                return Err(format!("{}: changed while being read", last_part(rel)));
            }
            let probe = crate::video::probe(&file, 0, read);
            Ok(Video {
                number: number as i64,
                at: photos_before(&names, rel),
                name: last_part(rel).to_owned(),
                hash: hasher.finalize(),
                format: format_of(rel),
                length: read,
                offset: Some(0),
                file: Some(rel.clone()),
                duration_ms: probe.duration_ms,
                size: probe.size,
                thumb: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let meta_files = listing
        .meta
        .iter()
        .filter(|(_, m)| m.len() <= crate::meta::MAX_META_BYTES)
        .filter_map(|(rel, _)| {
            let layer = crate::meta::layer_of(rel)?;
            Some((layer, fs::read(library.join(rel)).ok()?))
        })
        .collect();
    Ok((pages, videos, meta_files))
}

/// A book's pages, videos and metadata files, as read.
type Indexed = (Vec<Page>, Vec<Video>, MetaFiles);

/// How many of the photos (their names in reading order) come before the
/// video `name`: the cover always, then natural order.
fn photos_before(photos: &[&str], name: &str) -> i64 {
    photos
        .iter()
        .enumerate()
        .take_while(|(i, p)| {
            (*i == 0 && is_cover(p))
                || crate::natsort::compare_paths(p, name) == std::cmp::Ordering::Less
        })
        .count() as i64
}

/// `cover.jpg`, `Cover.PNG`… (any page extension).
fn is_cover(rel: &str) -> bool {
    stem(rel).eq_ignore_ascii_case("cover")
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn mtime_ns(meta: &Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i64)
}

/// Indexes one CBZ: every page hashed, stored pages located, compressed
/// pages inflated into the blob store.
fn index_book(path: &Path, blobs: &BlobStore) -> Result<Indexed, String> {
    let entries = zip::read_file_index(path, &Limits::default()).map_err(|e| e.to_string())?;
    let pages = archive::pages(&entries);
    let videos = archive::videos(&entries);
    if pages.is_empty() && videos.is_empty() {
        return Err("no pages".into());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    let meta_files = archive_meta_files(&file, &entries);
    let limits = PageLimits::default();
    let pages = pages_of(&file, &pages, &limits, blobs).map_err(|e| e.to_string())?;
    let names: Vec<&str> = archive::pages(&entries)
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    let videos = videos
        .iter()
        .enumerate()
        .map(|(number, entry)| video_of(&file, entry, number as i64, &names, blobs))
        .collect::<Result<Vec<_>, PageError>>()
        .map_err(|e| e.to_string())?;
    Ok((pages, videos, meta_files))
}

/// A zip's pages, read (hashed and checked, inflated into the blob store if
/// compressed) on the worker's threads, as many at once as it makes copies
/// ([`variants::workers`]): reading a book is mostly hashing, and the copies
/// of the book wait for it. The first error, in page order, is the book's.
fn pages_of(
    file: &File,
    entries: &[&zip::Entry],
    limits: &PageLimits,
    blobs: &BlobStore,
) -> Result<Vec<Page>, PageError> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let threads = variants::workers().clamp(1, entries.len().max(1));
    if threads == 1 {
        return entries
            .iter()
            .enumerate()
            .map(|(number, entry)| page_of(file, entry, number as i64, limits, blobs))
            .collect();
    }
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let mut read: Vec<(usize, Result<Page, PageError>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut got = Vec::new();
                    while !failed.load(Ordering::Relaxed) {
                        let number = next.fetch_add(1, Ordering::Relaxed);
                        let Some(entry) = entries.get(number) else {
                            break;
                        };
                        let page = page_of(file, entry, number as i64, limits, blobs);
                        if page.is_err() {
                            failed.store(true, Ordering::Relaxed);
                        }
                        got.push((number, page));
                    }
                    got
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    // Every page claimed was read, so the numbers have no gaps up to the
    // first error.
    read.sort_by_key(|(number, _)| *number);
    read.into_iter().map(|(_, page)| page).collect()
}

/// One video of a zip set: read in place if stored (as Koma-1 packs sets),
/// else inflated into the blob store. `pages`: the page names in order.
pub(crate) fn video_of(
    file: &File,
    entry: &zip::Entry,
    number: i64,
    pages: &[&str],
    blobs: &BlobStore,
) -> Result<Video, PageError> {
    let limits = PageLimits {
        max_bytes: crate::video::MAX_VIDEO_BYTES,
        ..PageLimits::default()
    };
    let format = format_of(&entry.name);
    let length = entry.uncompressed_size;
    let (hash, offset, probe) = match entry.method {
        Method::Stored => {
            let mut hasher = blake3::Hasher::new();
            copy_page(file, entry, &limits, &mut hasher)?;
            let probe = crate::video::probe(file, entry.data_offset, length);
            (hasher.finalize(), Some(entry.data_offset), probe)
        }
        _ => {
            let hash = inflate_to_blob(file, entry, &limits, blobs, &format)?;
            let blob = File::open(blobs.path(&hash, &format))?;
            (hash, None, crate::video::probe(&blob, 0, length))
        }
    };
    Ok(Video {
        number,
        at: pages
            .iter()
            .filter(|p| crate::natsort::compare_paths(p, &entry.name) == std::cmp::Ordering::Less)
            .count() as i64,
        name: last_part(&entry.name).to_owned(),
        hash,
        format,
        length,
        offset,
        file: None,
        duration_ms: probe.duration_ms,
        size: probe.size,
        thumb: None,
    })
}

/// One page of a zip book: hashed in place if stored, else inflated into
/// the blob store.
fn page_of(
    file: &File,
    entry: &zip::Entry,
    number: i64,
    limits: &PageLimits,
    blobs: &BlobStore,
) -> Result<Page, PageError> {
    let format = format_of(&entry.name);
    let length = entry.uncompressed_size;
    let (hash, offset, size) = match entry.method {
        Method::Stored => {
            let mut hasher = blake3::Hasher::new();
            copy_page(file, entry, limits, &mut hasher)?;
            let size = read_size(file, entry.data_offset, length);
            (hasher.finalize(), Some(entry.data_offset), size)
        }
        _ => {
            let hash = inflate_to_blob(file, entry, limits, blobs, &format)?;
            let blob = File::open(blobs.path(&hash, &format))?;
            (hash, None, read_size(&blob, 0, length))
        }
    };
    Ok(Page {
        number,
        hash,
        format,
        length,
        offset,
        file: None,
        size,
    })
}

/// Indexes one EPUB: its package, its pictures as pages (the cover first),
/// its chapters cleaned into the blob store, and its contents. See
/// [`crate::epub`].
fn index_epub(path: &Path, blobs: &BlobStore) -> Result<(Vec<Page>, MetaFiles, Epub), String> {
    let entries = zip::read_file_index(path, &Limits::default()).map_err(|e| e.to_string())?;
    let file = File::open(path).map_err(|e| e.to_string())?;
    let find = |name: &str| {
        entries
            .iter()
            .find(|e| e.name == name && !e.is_dir() && !e.encrypted)
    };
    let xml_limits = PageLimits {
        max_bytes: epub::MAX_XML_BYTES,
        ..PageLimits::default()
    };
    let read = |name: &str| -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        copy_page(&file, find(name)?, &xml_limits, &mut bytes).ok()?;
        Some(bytes)
    };
    let package_path = read("META-INF/container.xml")
        .and_then(|c| epub::rootfile(&c))
        .ok_or("not an EPUB: META-INF/container.xml names no package")?;
    let package = epub::package(
        &package_path,
        &read(&package_path).ok_or("EPUB package missing or unreadable")?,
    );
    if package.spine.is_empty() {
        return Err("EPUB with no chapters".into());
    }
    // Every page one picture (a comic, fixed-layout or not; M11): a book of
    // pages, read like a CBZ. Anything else is read as text, a fixed-layout
    // book with text too.
    let limits = PageLimits::default();
    let only: Option<Vec<String>> = package
        .spine
        .iter()
        .map(|chapter| epub::only_picture(chapter, &read(chapter)?))
        .collect();
    if let Some(mut pictures) = only {
        if let Some(cover) = &package.cover
            && !pictures.contains(cover)
            && find(cover).is_some()
        {
            pictures.insert(0, cover.clone());
        }
        pictures.dedup();
        let mut pages = Vec::new();
        for name in &pictures {
            let entry = find(name).ok_or_else(|| format!("its page {name} is missing"))?;
            if !archive::is_page_name(name) {
                return Err(format!("its page {name} is not a picture Koma-1 reads"));
            }
            let page = page_of(&file, entry, pages.len() as i64, &limits, blobs)
                .map_err(|e| format!("{name}: {e}"))?;
            pages.push(page);
        }
        let meta_files = archive_meta_files(&file, &entries);
        return Ok((
            pages,
            meta_files,
            Epub {
                chapters: Vec::new(),
                toc: Vec::new(),
                meta: package.meta,
            },
        ));
    }
    // Pictures are the book's pages: the cover first, so it is the cover.
    // A picture that cannot be read is left out, not the book.
    let mut pages = Vec::new();
    let mut pictures = HashMap::new();
    for name in package.images() {
        let Some(entry) = find(name) else { continue };
        let Ok(page) = page_of(&file, entry, pages.len() as i64, &limits, blobs) else {
            continue;
        };
        pictures.insert(
            name.to_owned(),
            epub::Picture {
                url: format!("/p/{}.{}", page.hash.to_hex(), page.format),
                width: page.size.map(|s| s.width),
                height: page.size.map(|s| s.height),
            },
        );
        pages.push(page);
    }
    let toc = package
        .nav
        .as_deref()
        .and_then(|p| Some(epub::nav(p, &read(p)?)))
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let p = package.ncx.as_deref()?;
            Some(epub::ncx(p, &read(p)?))
        })
        .unwrap_or_default();
    let numbers: HashMap<String, usize> = package
        .spine
        .iter()
        .enumerate()
        .map(|(i, p)| (p.clone(), i + 1))
        .collect();
    let mut chapters = Vec::new();
    for (i, chapter) in package.spine.iter().enumerate() {
        // A chapter that cannot be read stays, empty, so the numbers hold.
        let html = epub::clean(
            &read(chapter).unwrap_or_default(),
            &epub::Links {
                path: chapter,
                chapters: &numbers,
                pictures: &pictures,
            },
        );
        let hash = blobs
            .put(html.as_bytes(), "html")
            .map_err(|e| e.to_string())?;
        let title = toc
            .iter()
            .find(|t| &t.path == chapter)
            .map(|t| t.title.clone())
            .unwrap_or_default();
        chapters.push(Chapter {
            number: i as i64,
            hash,
            length: html.len() as u64,
            title,
        });
    }
    let toc = toc
        .into_iter()
        .filter_map(|t| {
            Some(TocRow {
                chapter: *numbers.get(&t.path)? as i64 - 1,
                level: t.level,
                title: t.title,
                anchor: t.anchor,
            })
        })
        .collect();
    let meta_files = archive_meta_files(&file, &entries);
    Ok((
        pages,
        meta_files,
        Epub {
            chapters,
            toc,
            meta: package.meta,
        },
    ))
}

/// A 7z, RAR or PDF book, decoded once in the sandbox (M11), front to back
/// (7z and RAR are often solid): every page and video goes to the blob
/// store, a PDF's pages as the pictures [`crate::pdf`] makes of them.
fn index_sandboxed(
    path: &Path,
    format: crate::sandbox::Format,
    blobs: &BlobStore,
) -> Result<Indexed, String> {
    let mut found: Vec<(String, blake3::Hash, u64)> = Vec::new();
    let mut meta_files = Vec::new();
    let mut temps = Vec::new();
    let read = crate::sandbox::read(
        format,
        path,
        true,
        &limits_for(format, path),
        |name, size, data| {
            if let Some(layer) = crate::meta::layer_of(name)
                && !archive::is_page_name(name)
            {
                let mut bytes = Vec::new();
                data.read_to_end(&mut bytes)?;
                meta_files.push((layer, bytes));
                return Ok(());
            }
            let (temp, out) = blobs.temp()?;
            temps.push(temp.clone());
            let mut tee = Tee {
                hasher: blake3::Hasher::new(),
                out: BufWriter::new(out),
            };
            let length = io::copy(data, &mut tee)?;
            tee.out.flush()?;
            if length != size {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "size differs from the archive's",
                ));
            }
            let format = format_of(name);
            let hash = tee.hasher.finalize();
            blobs.commit(&temp, &hash, &format)?;
            temps.pop();
            found.push((name.to_owned(), hash, length));
            Ok(())
        },
    );
    for temp in temps {
        let _ = fs::remove_file(temp);
    }
    read.map_err(|e| e.to_string())?;
    if found.is_empty() {
        return Err("no pages".into());
    }
    found.sort_by(|a, b| crate::natsort::compare_paths(&a.0, &b.0));
    let (moving, found): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|(name, ..)| crate::video::is_video_name(name));
    let names: Vec<&str> = found.iter().map(|(n, ..)| n.as_str()).collect();
    let videos = moving
        .iter()
        .enumerate()
        .map(|(number, (name, hash, length))| {
            let format = format_of(name);
            let probe = File::open(blobs.path(hash, &format))
                .map(|blob| crate::video::probe(&blob, 0, *length))
                .unwrap_or_default();
            Video {
                number: number as i64,
                at: names
                    .iter()
                    .filter(|p| crate::natsort::compare_paths(p, name) == std::cmp::Ordering::Less)
                    .count() as i64,
                name: last_part(name).to_owned(),
                hash: *hash,
                format,
                length: *length,
                offset: None,
                file: None,
                duration_ms: probe.duration_ms,
                size: probe.size,
                thumb: None,
            }
        })
        .collect();
    let pages = found
        .into_iter()
        .enumerate()
        .map(|(number, (name, hash, length))| {
            let format = format_of(&name);
            let size = File::open(blobs.path(&hash, &format))
                .ok()
                .and_then(|blob| read_size(&blob, 0, length));
            Page {
                number: number as i64,
                hash,
                format,
                length,
                offset: None,
                file: None,
                size,
            }
        })
        .collect();
    Ok((pages, videos, meta_files))
}

/// Metadata files found in a book, as `(layer, bytes)` for [`crate::meta::read`].
type MetaFiles = Vec<(usize, Vec<u8>)>;

/// The metadata files of an archive, in any of its folders. One that can't
/// be read (too big, corrupt) is left out: metadata never fails a book.
fn archive_meta_files(file: &File, entries: &[zip::Entry]) -> MetaFiles {
    let limits = PageLimits {
        max_bytes: crate::meta::MAX_META_BYTES,
        ..PageLimits::default()
    };
    entries
        .iter()
        .filter(|e| !e.is_dir() && !e.encrypted && !archive::is_hidden(&e.name))
        .filter_map(|e| {
            let layer = crate::meta::layer_of(&e.name)?;
            let mut bytes = Vec::new();
            copy_page(file, e, &limits, &mut bytes).ok()?;
            Some((layer, bytes))
        })
        .collect()
}

/// A book's details: its metadata, with gaps filled from its file name.
fn details(stem: &str, meta: &crate::meta::Meta) -> Details {
    let from_name = names::book_name(stem);
    let from_meta = |s: &str| s.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    // Metadata wins; the file name fills the gap.
    let (kind, number) = match (from_meta(&meta.number), from_meta(&meta.volume)) {
        // A number the name also gives keeps the name's chapter or volume.
        (Some(n), _) if from_name.number == Some(n) => (from_name.kind, Some(n)),
        (Some(n), _) => (Some(names::Kind::Chapter), Some(n)),
        (None, Some(n)) => (Some(names::Kind::Volume), Some(n)),
        (None, None) => (from_name.kind, from_name.number),
    };
    let or_name = |list: &Vec<String>, name: Option<String>| {
        if list.is_empty() {
            name.into_iter().collect()
        } else {
            list.clone()
        }
    };
    Details {
        title: meta.title.clone(),
        number,
        kind: kind.map(|k| k.as_str()),
        summary: meta.summary.clone(),
        year: meta.year,
        language: meta.language.clone(),
        direction: meta.direction.map(|d| d.as_str()),
        cover_page: meta.cover_page,
        authors: or_name(&meta.authors, from_name.author),
        publishers: or_name(&meta.publishers, from_name.publisher),
        genres: meta.genres.clone(),
        tags: meta.tags.clone(),
    }
}

fn inflate_to_blob(
    file: &File,
    entry: &zip::Entry,
    limits: &PageLimits,
    blobs: &BlobStore,
    format: &str,
) -> Result<blake3::Hash, PageError> {
    let (temp, out) = blobs.temp()?;
    let mut tee = Tee {
        hasher: blake3::Hasher::new(),
        out: BufWriter::new(out),
    };
    let written = copy_page(file, entry, limits, &mut tee).and_then(|_| Ok(tee.out.flush()?));
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    let hash = tee.hasher.finalize();
    blobs.commit(&temp, &hash, format)?;
    Ok(hash)
}

/// The page's file extension, lower case; `jpeg` becomes `jpg`.
fn format_of(name: &str) -> String {
    let ext = name
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    if ext == "jpeg" { "jpg".into() } else { ext }
}

/// Hashes everything written while writing it on.
struct Tee<W> {
    hasher: blake3::Hasher,
    out: W,
}

impl<W: Write> Write for Tee<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.out.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key: &str, name: &str) -> (String, String) {
        (key.to_owned(), name.to_owned())
    }

    #[test]
    fn series_is_the_folder() {
        assert_eq!(
            series_of("Starfall/Starfall v01.cbz"),
            pair("Starfall", "Starfall")
        );
        assert_eq!(
            series_of("Shelf/Starfall/v01.cbz"),
            pair("Shelf/Starfall", "Starfall")
        );
    }

    #[test]
    fn loose_books_group_by_the_series_their_name_names() {
        assert_eq!(
            series_of("Lone Comet.cbz"),
            pair("\0lone comet", "Lone Comet")
        );
        assert_eq!(
            series_of("[Moonforge (Mirelle)] Starfall Academy - Ch. 03.cbz"),
            pair("\0starfall academy", "Starfall Academy")
        );
        assert_eq!(
            series_of("Starfall Academy Vol. 2.cbz"),
            pair("\0starfall academy", "Starfall Academy")
        );
        assert_eq!(series_of("Ch. 12.cbz"), pair("\0unsorted", UNSORTED));
    }

    #[test]
    fn photo_folder_series() {
        assert_eq!(
            series_of_folder("Mirelle/Set 1.5"),
            pair("Mirelle", "Mirelle")
        );
        assert_eq!(series_of_folder("Set 1.5"), pair("Set 1.5", "Set 1.5"));
        assert!(is_cover("Set/Cover.JPG"));
        assert!(!is_cover("Set/cover 2.jpg"));
    }

    #[test]
    fn names() {
        assert!(is_archive("a.CBZ"));
        assert!(is_archive("a.zip"));
        assert!(!is_archive(".cbz"));
        assert!(is_archive("a.cbr"));
        assert_eq!(stem("x/Ch. 10.5.cbz"), "Ch. 10.5");
        assert_eq!(format_of("p/1.JPEG"), "jpg");
    }
}
