//! Importing a folder of books once (DIRECTION.md, "Your books stay yours"): Koma-1
//! keeps the library and follows no folder, so books already on disk come
//! in this way. [`plan`] is the dry run (`koma import <folder>`); applied
//! (`--apply`), the import is a change the worker carries out like an
//! upload ([`crate::organise`]): each book read from the folder, its bytes
//! hard-linked into the blob store when the folder is on the data mount,
//! copied otherwise, and its place in the library a catalogue row,
//! journaled, so undo sends the books to the trash. The folder itself is
//! only read, never changed, and can go once the import is done.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use crate::catalog::Catalog;
use crate::scan::{Listing, list_folder};

/// A book found in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    /// Its path in the folder.
    pub rel: String,
    /// Its place in the library: `rel` inside the library chosen
    /// ([`crate::libraries::place_in`]).
    pub at: String,
    /// A photo folder, its images and metadata files `files`; else an archive.
    pub photos: bool,
    /// A photo folder's files, relative to the folder imported.
    pub files: Vec<String>,
    /// Its bytes, all files together.
    pub size: u64,
    pub state: State,
}

/// What becomes of a book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// It goes in at its place.
    New,
    /// The same bytes are already in the library, in its folder, as this
    /// book: it is left out.
    Already(String),
    /// Its place in the library is taken by something else: it goes in with
    /// a “(2)”.
    Clash,
}

/// What importing a folder would do.
#[derive(Debug)]
pub struct Plan {
    pub books: Vec<Book>,
    /// Whether a book's file can be hard-linked into the blob store, or why
    /// not (then each is copied). Tried with a real link, from the folder.
    pub links: Result<(), String>,
}

impl Plan {
    /// The books that would go in.
    pub fn new_books(&self) -> impl Iterator<Item = &Book> {
        self.books
            .iter()
            .filter(|b| !matches!(b.state, State::Already(_)))
    }

    /// The disk the books that go in take: a photo folder is packed into
    /// one new archive (one file per book), so it takes its size again;
    /// an archive nothing, if it is hard-linked, else its size too.
    pub fn copy_bytes(&self) -> u64 {
        self.new_books()
            .filter(|b| b.photos || self.links.is_err())
            .map(|b| b.size)
            .sum()
    }

    /// The disk photo folders take once packed (included in
    /// [`Plan::copy_bytes`]).
    pub fn pack_bytes(&self) -> u64 {
        self.new_books().filter(|b| b.photos).map(|b| b.size).sum()
    }
}

/// Plans the import of `source` into the library `into` (its folder in the
/// catalogue): every book in it, by the rules a scan finds books by, at the
/// same place inside that library ([`crate::libraries::place_in`]).
/// `library` is the intake folder, never imported from.
pub fn plan(source: &Path, library: &Path, catalog: &Catalog, into: &str) -> Result<Plan, String> {
    let source = source
        .canonicalize()
        .map_err(|e| format!("{}: {e}", source.display()))?;
    if !source.is_dir() {
        return Err(format!("{} is not a folder", source.display()));
    }
    if let Ok(library) = library.canonicalize()
        && (source.starts_with(&library) || library.starts_with(&source))
    {
        return Err(format!(
            "{} is the library, or in it, or holds it: import a folder outside it",
            source.display()
        ));
    }
    let mut books = Vec::new();
    visit(&source, "", &mut books).map_err(|e| format!("{}: {e}", source.display()))?;
    // In reading order, whatever order the folder lists them in.
    books.sort_by(|a, b| crate::natsort::compare_paths(&a.rel, &b.rel));
    for b in &mut books {
        b.at = crate::libraries::place_in(into, &b.rel, b.photos);
        b.state = state(&source, catalog, b);
    }
    let first = books
        .iter()
        .find(|b| !matches!(b.state, State::Already(_)))
        .map(|b| {
            if b.photos {
                b.files.first().cloned().unwrap_or_default()
            } else {
                b.rel.clone()
            }
        });
    let links = match first {
        Some(rel) => can_link(&source.join(rel), library),
        None => Ok(()),
    };
    Ok(Plan { books, links })
}

fn visit(source: &Path, rel: &str, books: &mut Vec<Book>) -> io::Result<()> {
    let listing: Listing = list_folder(source, rel)?;
    let meta = fs::metadata(if rel.is_empty() {
        source.to_path_buf()
    } else {
        source.join(rel)
    })?;
    if !rel.is_empty() && listing.photo_stamp(&meta).is_some() {
        let files: Vec<&(String, fs::Metadata)> =
            listing.images.iter().chain(&listing.meta).collect();
        books.push(Book {
            rel: rel.to_owned(),
            at: String::new(),
            photos: true,
            size: files.iter().map(|(_, m)| m.len()).sum(),
            files: files.into_iter().map(|(p, _)| p.clone()).collect(),
            state: State::New,
        });
        return Ok(());
    }
    for (path, m) in &listing.archives {
        books.push(Book {
            rel: path.clone(),
            at: String::new(),
            photos: false,
            files: Vec::new(),
            size: m.len(),
            state: State::New,
        });
    }
    for (dir, _) in &listing.dirs {
        visit(source, dir, books)?;
    }
    Ok(())
}

/// A book already in the library by its bytes, at its place taken, or new:
/// the catalogue says.
fn state(source: &Path, catalog: &Catalog, b: &Book) -> State {
    if !b.photos
        && let Ok(hash) = crate::filing::hash(&source.join(&b.rel))
        && let Ok(Some(name)) = catalog.same_original_in(crate::scan::folder_of_path(&b.at), &hash)
    {
        return State::Already(name);
    }
    if catalog.path_taken(&b.at).unwrap_or(true) {
        State::Clash
    } else {
        State::New
    }
}

/// Tries a hard link from `file` into the data folder, where the blob
/// store is (the library's parent), and takes it away again.
fn can_link(file: &Path, library: &Path) -> Result<(), String> {
    let dir = library.parent().unwrap_or(library);
    let probe = dir.join(format!(".koma-import-probe-{}", std::process::id()));
    let _ = crate::system::remove_file(&probe);
    match fs::hard_link(file, &probe) {
        Ok(()) => {
            let _ = crate::system::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(why_no_link(&e)),
    }
}

/// Why a hard link failed, in words, with what happens instead.
pub fn why_no_link(e: &io::Error) -> String {
    if crate::system::different_drives(e) {
        return "the folder and the library are on different mounts (a hard link works only \
                     within one: in Docker, two volumes or bind mounts are two)"
            .into();
    }
    match e.raw_os_error() {
        // EPERM: fs.protected_hardlinks, files owned by someone else.
        Some(1) if cfg!(unix) => {
            "the books belong to another user, and the system allows hard links only to \
                    one's own files (fs.protected_hardlinks)"
                .into()
        }
        _ => e.to_string(),
    }
}

/// Puts `from` at `to` (a free path): a hard link, else a copy made safe on
/// disk first. Returns whether it is a link.
pub fn place(from: &Path, to: &Path) -> io::Result<bool> {
    match fs::hard_link(from, to) {
        Ok(()) => Ok(true),
        Err(_) => {
            copy(from, to)?;
            Ok(false)
        }
    }
}

/// Copies `from` to `to` through a temporary file, synced before it gets
/// its name: a stop half-way leaves nothing at `to`.
pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let tmp = to.with_extension("koma-part");
    let copied = (|| {
        let mut out = File::create(&tmp)?;
        io::copy(&mut File::open(from)?, &mut out)?;
        out.sync_all()?;
        crate::system::rename(&tmp, to)
    })();
    if copied.is_err() {
        let _ = crate::system::remove_file(&tmp);
    }
    copied
}

/// A size in words: "1.4 GiB".
pub fn human(bytes: u64) -> String {
    crate::html::human_size(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_failures_say_why() {
        let exdev = why_no_link(&io::ErrorKind::CrossesDevices.into());
        assert!(exdev.contains("different mounts"), "{exdev}");
        #[cfg(unix)]
        let eperm = why_no_link(&io::Error::from_raw_os_error(1));
        #[cfg(unix)]
        assert!(eperm.contains("protected_hardlinks"), "{eperm}");
    }
}

/// A takeout's manifest (`koma-takeout.json`, [`crate::takeout`]), as an
/// import reads it from the folder a takeout was unpacked into (its parts
/// all unpacked into one folder: they make one tree).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// Its libraries: the name of their top-level folder, kind, shared.
    pub libraries: Vec<crate::takeout::Shelf>,
    /// Every book: its path, size and BLAKE3.
    pub books: Vec<(String, u64, blake3::Hash)>,
    /// The taker's reading progress: `(path, pos|epos, value)`.
    pub progress: Vec<(String, String, String)>,
}

/// The manifest at the top of `folder`, if it is an unpacked takeout.
pub fn manifest(folder: &Path) -> Option<Result<Manifest, String>> {
    let path = folder.join(crate::takeout::MANIFEST);
    let bytes = fs::read(&path).ok()?;
    let read = (|| -> Option<Manifest> {
        let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        if v.get("koma")?.as_str()? != "takeout" {
            return None;
        }
        let libraries = v
            .get("libraries")?
            .as_array()?
            .iter()
            .filter_map(|l| {
                Some(crate::takeout::Shelf {
                    name: l.get("name")?.as_str()?.to_owned(),
                    kind: crate::libraries::Kind::parse(l.get("kind")?.as_str()?)?,
                    shared: l.get("shared")?.as_bool()?,
                })
            })
            .collect();
        let books = v
            .get("books")?
            .as_array()?
            .iter()
            .filter_map(|b| {
                Some((
                    b.get("path")?.as_str()?.to_owned(),
                    b.get("size")?.as_u64()?,
                    blake3::Hash::from_hex(b.get("blake3")?.as_str()?).ok()?,
                ))
            })
            .collect();
        let progress = v
            .get("progress")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(path, kv)| {
                let (k, v) = kv.as_object()?.iter().next()?;
                if !matches!(k.as_str(), "pos" | "epos") {
                    return None;
                }
                Some((path.clone(), k.clone(), v.as_str()?.to_owned()))
            })
            .collect();
        Some(Manifest {
            libraries,
            books,
            progress,
        })
    })();
    Some(read.ok_or_else(|| format!("{} is not a takeout's manifest", path.display())))
}

/// The books of the manifest that are not in `folder` as the takeout made
/// them (missing, or other bytes): `(path, why)`. Each book is read once.
pub fn unlike(folder: &Path, m: &Manifest) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (path, size, hash) in &m.books {
        let file = folder.join(path);
        match fs::metadata(&file) {
            Err(_) => out.push((
                path.clone(),
                "missing: unpack every part into one folder".into(),
            )),
            Ok(meta) if meta.len() != *size => {
                out.push((path.clone(), "not the size it was".into()))
            }
            Ok(_) => match crate::filing::hash(&file) {
                Ok(h) if h == *hash => {}
                Ok(_) => out.push((path.clone(), "not the bytes it was".into())),
                Err(e) => out.push((path.clone(), e.to_string())),
            },
        }
    }
    out
}

/// One library of a takeout imported back: where it goes (the library of
/// its name, shared or the owner's own as it was), whether that library is
/// made first, the folder its books are in, and the import's plan.
pub struct TakeoutStep {
    pub shelf: crate::takeout::Shelf,
    pub into: String,
    pub new: bool,
    pub source: std::path::PathBuf,
    pub plan: Plan,
}

/// Where each library of the takeout unpacked in `folder` goes, for
/// `owner` (id, name: the admin), its private ones into its own.
pub fn takeout_steps(
    c: &Catalog,
    library: &Path,
    folder: &Path,
    m: &Manifest,
    (owner, name): (i64, &str),
) -> Result<Vec<TakeoutStep>, String> {
    use crate::libraries::{Library, folder_for};
    let all = Library::all(
        c.library_keys().map_err(|e| e.to_string())?,
        &c.library_settings().map_err(|e| e.to_string())?,
    );
    let mut steps = Vec::new();
    let mut made: Vec<String> = Vec::new();
    for shelf in &m.libraries {
        let own = (!shelf.shared).then_some(owner);
        let found = all.iter().find(|l| {
            !l.folder.is_empty()
                && l.owner() == own
                && l.name.to_lowercase() == shelf.name.to_lowercase()
        });
        let (into, new) = match found {
            Some(l) => (l.folder.clone(), false),
            None => {
                let taken =
                    |f: &str| made.iter().any(|m| m == f) || c.library_taken(f).unwrap_or(true);
                let f = folder_for(&shelf.name, (!shelf.shared).then_some(name), &taken)
                    .ok_or_else(|| format!("{} cannot be a library's name", shelf.name))?;
                made.push(f.clone());
                (f, true)
            }
        };
        let source = folder.join(&shelf.name);
        let plan = plan(&source, library, c, &into)?;
        steps.push(TakeoutStep {
            shelf: shelf.clone(),
            into,
            new,
            source,
            plan,
        });
    }
    Ok(steps)
}
