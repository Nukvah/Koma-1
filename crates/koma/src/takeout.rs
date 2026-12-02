//! Takeouts (DIRECTION.md, "Your books stay yours"; M9, wave 2e): libraries written out as
//! plain files, in ZIP files that any tool opens, and taken back by an
//! import. Nothing is written on the server: a takeout is only its plan,
//! kept in accounts.db for 7 days; each chunk is a stored ZIP made while it
//! is downloaded ([`crate::zipstream`]), resumable.
//!
//! In each chunk, the library's tree (`<Library>/<Collection>/<Series>/
//! <book file>`, each book as it is, one file since wave 2d-4), each book's
//! details beside it as `<book>.metadata.json` (what an import reads), and
//! `koma-takeout.json`, the manifest: every book of the takeout, in which
//! chunk, its size and BLAKE3, and the taker's own reading progress. Chunks
//! stay under 4 GB and 60,000 entries; a book too big for one (4 GiB or
//! more) is left out, and the plan says so.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use crate::blobs::BlobStore;
use crate::zipstream::{Item, Layout, Source};

/// How long a takeout can be downloaded.
pub const KEEP_DAYS: i64 = 7;

/// Most bytes in one chunk: under the classic ZIP limit, with room left.
pub const CHUNK_BYTES: u64 = 4_000_000_000;

/// Most entries in one chunk (classic ZIP counts 65,535 at most).
pub const CHUNK_ENTRIES: usize = 60_000;

/// The manifest's name, in every chunk.
pub const MANIFEST: &str = "koma-takeout.json";

/// A book going into a takeout.
#[derive(Clone, Debug)]
pub struct Book {
    /// Its path in the takeout: `<Library>/…/<file>`.
    pub name: String,
    pub hash: blake3::Hash,
    pub ext: String,
    pub len: u64,
    pub crc: u32,
    /// Its `metadata.json`.
    pub meta: String,
    /// The taker's reading progress in it, as kept (`pos` or `epos`, and
    /// the value).
    pub progress: Option<(String, String)>,
}

/// One member of a chunk: a book file from the blob store, or a small
/// file made for the takeout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Blob {
        name: String,
        len: u64,
        crc: u32,
        hash: blake3::Hash,
        ext: String,
    },
    Text {
        name: String,
        text: String,
    },
}

/// A takeout's plan: its chunks, and the books left out with why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub chunks: Vec<Vec<Part>>,
    pub left_out: Vec<(String, String)>,
}

/// Bytes a member takes in a ZIP besides its data: its local header and its
/// central directory entry (and a ZIP64 extra, at most).
fn overhead(name: &str) -> u64 {
    30 + 46 + 12 + 2 * name.len() as u64
}

/// `Starfall v01.cbz` → `Starfall v01.metadata.json`, beside it.
fn meta_name(name: &str) -> String {
    let (dir, file) = name.rsplit_once('/').map_or(("", name), |(d, f)| (d, f));
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    if dir.is_empty() {
        format!("{stem}.metadata.json")
    } else {
        format!("{dir}/{stem}.metadata.json")
    }
}

/// A library in a takeout, as its manifest has it: the name it goes under,
/// its kind, and whether it was shared (else private): an import makes it
/// again so if there is none of that name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shelf {
    pub name: String,
    pub kind: crate::libraries::Kind,
    pub shared: bool,
}

/// The manifest, given each book's chunk.
fn manifest(books: &[Book], shelves: &[Shelf], chunk_of: &[usize], chunks: usize) -> String {
    let list: Vec<Value> = books
        .iter()
        .zip(chunk_of)
        .map(|(b, c)| {
            json!({
                "path": b.name,
                "chunk": c + 1,
                "size": b.len,
                "blake3": b.hash.to_hex().to_string(),
            })
        })
        .collect();
    let progress: BTreeMap<&str, Value> = books
        .iter()
        .filter_map(|b| {
            let (k, v) = b.progress.as_ref()?;
            Some((b.name.as_str(), json!({ k.as_str(): v })))
        })
        .collect();
    let libraries: Vec<Value> = shelves
        .iter()
        .map(|l| json!({ "name": l.name, "kind": l.kind.as_str(), "shared": l.shared }))
        .collect();
    let v = json!({
        "koma": "takeout",
        "version": 1,
        "chunks": chunks,
        "libraries": libraries,
        "books": list,
        "progress": progress,
    });
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

/// Plans a takeout of `books`, in this order: each chunk is filled up to
/// `limit` bytes and [`CHUNK_ENTRIES`] entries, a book and its
/// `metadata.json` always together.
pub fn plan(books: Vec<Book>, shelves: &[Shelf], limit: u64) -> Plan {
    let mut left_out = Vec::new();
    let books: Vec<Book> = books
        .into_iter()
        .filter(|b| {
            let fits = b.len < u64::from(u32::MAX) && b.len + overhead(&b.name) * 3 < limit;
            if !fits {
                left_out.push((
                    b.name.clone(),
                    "too big for a ZIP chunk: download it on its own".to_owned(),
                ));
            }
            fits
        })
        .collect();
    // Room for the manifest in every chunk: its size with the largest
    // chunk numbers there could be.
    let reserve = manifest(&books, shelves, &vec![999_999; books.len()], 999_999).len() as u64
        + overhead(MANIFEST)
        + 22
        + 98;
    let mut chunk_of = Vec::with_capacity(books.len());
    let (mut chunk, mut bytes, mut entries) = (0usize, reserve, 1usize);
    for b in &books {
        let meta = meta_name(&b.name);
        let need = overhead(&b.name) + b.len + overhead(&meta) + b.meta.len() as u64;
        if entries > 1 && (bytes + need > limit || entries + 2 > CHUNK_ENTRIES) {
            chunk += 1;
            bytes = reserve;
            entries = 1;
        }
        chunk_of.push(chunk);
        bytes += need;
        entries += 2;
    }
    let count = if books.is_empty() { 0 } else { chunk + 1 };
    let text = manifest(&books, shelves, &chunk_of, count);
    let mut chunks: Vec<Vec<Part>> = vec![Vec::new(); count];
    for (b, &c) in books.iter().zip(&chunk_of) {
        chunks[c].push(Part::Blob {
            name: b.name.clone(),
            len: b.len,
            crc: b.crc,
            hash: b.hash,
            ext: b.ext.clone(),
        });
        chunks[c].push(Part::Text {
            name: meta_name(&b.name),
            text: b.meta.clone(),
        });
    }
    for c in &mut chunks {
        c.push(Part::Text {
            name: MANIFEST.into(),
            text: text.clone(),
        });
    }
    Plan { chunks, left_out }
}

impl Plan {
    /// As kept in accounts.db.
    pub fn to_json(&self) -> String {
        let part = |p: &Part| match p {
            Part::Blob {
                name,
                len,
                crc,
                hash,
                ext,
            } => {
                json!({ "name": name, "len": len, "crc": crc, "blob": hash.to_hex().to_string(), "ext": ext })
            }
            Part::Text { name, text } => json!({ "name": name, "text": text }),
        };
        json!({
            "chunks": self.chunks.iter().map(|c| c.iter().map(part).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "left_out": self.left_out.iter().map(|(n, w)| json!([n, w])).collect::<Vec<_>>(),
        })
        .to_string()
    }

    /// Read back from accounts.db.
    pub fn from_json(s: &str) -> Option<Plan> {
        let v: Value = serde_json::from_str(s).ok()?;
        let str_of = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).map(str::to_owned);
        let mut chunks = Vec::new();
        for c in v.get("chunks")?.as_array()? {
            let mut parts = Vec::new();
            for p in c.as_array()? {
                let name = str_of(p, "name")?;
                parts.push(match str_of(p, "text") {
                    Some(text) => Part::Text { name, text },
                    None => Part::Blob {
                        name,
                        len: p.get("len")?.as_u64()?,
                        crc: u32::try_from(p.get("crc")?.as_u64()?).ok()?,
                        hash: blake3::Hash::from_hex(str_of(p, "blob")?).ok()?,
                        ext: str_of(p, "ext")?,
                    },
                });
            }
            chunks.push(parts);
        }
        let left_out = v
            .get("left_out")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(|x| {
                        Some((
                            x.get(0)?.as_str()?.to_owned(),
                            x.get(1)?.as_str()?.to_owned(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Plan { chunks, left_out })
    }

    /// The hashes of the book files it holds: the blob store keeps them
    /// while it can be downloaded.
    pub fn hashes(&self) -> impl Iterator<Item = &blake3::Hash> {
        self.chunks.iter().flatten().filter_map(|p| match p {
            Part::Blob { hash, .. } => Some(hash),
            Part::Text { .. } => None,
        })
    }

    /// The `n`th chunk (0-based) as a ZIP layout.
    pub fn layout(&self, n: usize, blobs: &BlobStore) -> Option<Result<Layout, String>> {
        let parts = self.chunks.get(n)?;
        let items = parts
            .iter()
            .map(|p| match p {
                Part::Blob {
                    name,
                    len,
                    crc,
                    hash,
                    ext,
                } => Item {
                    name: name.clone(),
                    len: *len,
                    crc: *crc,
                    source: Source::File(blobs.path(hash, ext)),
                },
                Part::Text { name, text } => Item::bytes(name, text.clone().into_bytes()),
            })
            .collect();
        Some(Layout::new(items))
    }

    /// The bytes of its book files.
    pub fn book_bytes(&self) -> u64 {
        self.chunks
            .iter()
            .flatten()
            .map(|p| match p {
                Part::Blob { len, .. } => *len,
                Part::Text { .. } => 0,
            })
            .sum()
    }

    /// How many books it holds.
    pub fn books(&self) -> usize {
        self.hashes().count()
    }
}

/// A book's details as the `metadata.json` Koma-1 reads
/// ([`crate::meta::metadata_json`]), edits included.
pub fn metadata_json(d: &crate::catalog::StoredDetails, series: &str) -> String {
    let mut o = serde_json::Map::new();
    let mut put = |k: &str, v: Value| {
        let empty =
            v.is_null() || v.as_str() == Some("") || v.as_array().is_some_and(Vec::is_empty);
        if !empty {
            o.insert(k.into(), v);
        }
    };
    put("title", json!(d.title));
    put("series", json!(series));
    if let Some(n) = d.number {
        put("number", json!(n));
    }
    put("summary", json!(d.summary));
    put("artists", json!(d.authors));
    put("groups", json!(d.publishers));
    put("genres", json!(d.genres));
    put("tags", json!(d.tags));
    put("characters", json!(d.characters));
    put("parodies", json!(d.works));
    put("year", d.year.map_or(Value::Null, |y| json!(y)));
    put("language", json!(d.language));
    put(
        "direction",
        d.direction.as_deref().map_or(Value::Null, |x| json!(x)),
    );
    put("thumbnail", d.cover_page.map_or(Value::Null, |x| json!(x)));
    serde_json::to_string_pretty(&Value::Object(o)).unwrap_or_default()
}

/// The books found for a takeout, and those left out with why.
pub type Gathered = (Vec<Book>, Vec<(String, String)>);

/// The books of the libraries `folders` (their catalogue folder and the
/// name they go under), each at `<name>/<its path in the library>`, with
/// its details and `progress` (by book id, as kept). A book whose bytes are
/// not stored is left out, with why.
pub fn gather(
    c: &crate::catalog::Catalog,
    folders: &[(String, String)],
    progress: &HashMap<i64, (String, String)>,
) -> Result<Gathered, crate::catalog::Error> {
    let mut books = Vec::new();
    let mut missing = Vec::new();
    for (folder, name) in folders {
        for (s, _) in c.series_in_library(folder)? {
            for b in c.books(s.id)? {
                let rest = b
                    .path
                    .strip_prefix(folder.as_str())
                    .and_then(|r| r.strip_prefix('/'))
                    .unwrap_or(&b.path);
                let at = format!("{name}/{rest}");
                push_book(c, &b, &s.name, at, progress, &mut books, &mut missing)?;
            }
        }
    }
    Ok((books, missing))
}

/// The books of trash items (a guest's private libraries, kept since it
/// was made one), at the place they were taken from, under their library's
/// name.
pub fn gather_trash(
    c: &crate::catalog::Catalog,
    items: &[crate::journal::TrashItem],
    names: &HashMap<String, String>,
    progress: &HashMap<i64, (String, String)>,
) -> Result<Gathered, crate::catalog::Error> {
    let mut books = Vec::new();
    let mut missing = Vec::new();
    for item in items {
        for (id, path, _) in c.trash_books(item.id)? {
            let was = crate::journal::rebase(&path, &item.to, &item.from).unwrap_or(path.clone());
            let series = crate::scan::place_of(&was, false).2.0;
            let folder = crate::libraries::library_of(&series);
            let Some(name) = names.get(folder) else {
                continue;
            };
            let rest = was
                .strip_prefix(folder)
                .and_then(|r| r.strip_prefix('/'))
                .unwrap_or(&was);
            let Some(b) = c.book_any(id)? else { continue };
            let series_name = c
                .series_by_id(b.series_id)?
                .map(|s| s.name)
                .unwrap_or_default();
            push_book(
                c,
                &b,
                &series_name,
                format!("{name}/{rest}"),
                progress,
                &mut books,
                &mut missing,
            )?;
        }
    }
    Ok((books, missing))
}

fn push_book(
    c: &crate::catalog::Catalog,
    b: &crate::catalog::Book,
    series: &str,
    at: String,
    progress: &HashMap<i64, (String, String)>,
    books: &mut Vec<Book>,
    missing: &mut Vec<(String, String)>,
) -> Result<(), crate::catalog::Error> {
    let (Some((hash, ext)), Some(crc)) = (c.original(b.id)?, c.original_crc(b.id)?) else {
        missing.push((
            at,
            "not stored as one file yet: try again after the worker's next start".into(),
        ));
        return Ok(());
    };
    let details = c.details(&b.path)?.unwrap_or_default();
    books.push(Book {
        name: at,
        hash,
        ext,
        len: b.size,
        crc,
        meta: metadata_json(&details, series),
        progress: progress.get(&b.id).cloned(),
    });
    Ok(())
}

/// Names for the libraries going in: their own, each once (a second
/// `Manga` is `Manga (2)`), with nothing a ZIP path cannot hold.
pub fn library_names(libraries: &[&crate::libraries::Library]) -> Vec<(String, String)> {
    let mut seen: Vec<String> = Vec::new();
    libraries
        .iter()
        .map(|l| {
            let base: String = l
                .name
                .chars()
                .map(|c| {
                    if matches!(c, '/' | '\\') || c.is_control() {
                        '_'
                    } else {
                        c
                    }
                })
                .collect();
            let base = base.trim().trim_start_matches('.').to_owned();
            let base = if base.is_empty() {
                "Library".to_owned()
            } else {
                base
            };
            let name = std::iter::once(base.clone())
                .chain((2..).map(|i| format!("{base} ({i})")))
                .find(|n| !seen.iter().any(|s| s.eq_ignore_ascii_case(n)))
                .unwrap_or(base);
            seen.push(name.clone());
            (l.folder.clone(), name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(name: &str, len: u64) -> Book {
        Book {
            name: name.into(),
            hash: blake3::hash(name.as_bytes()),
            ext: "cbz".into(),
            len,
            crc: 0,
            meta: "{}".into(),
            progress: None,
        }
    }

    #[test]
    fn chunks_fill_up_and_carry_the_manifest() {
        let books = vec![
            book("Manga/Starfall/Starfall v01.cbz", 600),
            book("Manga/Starfall/Starfall v02.cbz", 600),
            book("Manga/Moonforge/Moonforge v01.cbz", 600),
        ];
        let p = plan(books.clone(), &[], 2_200);
        assert!(p.chunks.len() >= 2, "{}", p.chunks.len());
        assert!(p.left_out.is_empty());
        for c in &p.chunks {
            assert!(matches!(c.last(), Some(Part::Text { name, .. }) if name == MANIFEST));
            let names: Vec<&str> = c
                .iter()
                .map(|p| match p {
                    Part::Blob { name, .. } | Part::Text { name, .. } => name.as_str(),
                })
                .collect();
            // A book and its details together.
            for (i, n) in names.iter().enumerate() {
                if n.ends_with(".cbz") {
                    assert_eq!(names[i + 1], n.replace(".cbz", ".metadata.json"));
                }
            }
        }
        // Every chunk's manifest is the same, and lists every book.
        let manifests: Vec<&str> = p
            .chunks
            .iter()
            .filter_map(|c| match c.last() {
                Some(Part::Text { text, .. }) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(manifests.windows(2).all(|w| w[0] == w[1]));
        let m: Value = serde_json::from_str(manifests[0]).unwrap();
        assert_eq!(m["books"].as_array().unwrap().len(), 3);
        assert_eq!(m["chunks"].as_u64().unwrap() as usize, p.chunks.len());
        // One chunk when it all fits; kept and read back the same.
        let one = plan(books, &[], CHUNK_BYTES);
        assert_eq!(one.chunks.len(), 1);
        assert_eq!(Plan::from_json(&one.to_json()), Some(one.clone()));
        assert_eq!(one.books(), 3);
        assert_eq!(one.book_bytes(), 1800);
    }

    #[test]
    fn a_book_too_big_is_left_out() {
        let p = plan(
            vec![
                book("Manga/Big/Big v01.cbz", 5_000_000_000),
                book("Manga/Small/Small.cbz", 10),
            ],
            &[],
            CHUNK_BYTES,
        );
        assert_eq!(p.left_out.len(), 1);
        assert_eq!(p.books(), 1);
    }

    #[test]
    fn library_names_are_each_once() {
        let l = |folder: &str, name: &str| crate::libraries::Library {
            name: name.into(),
            ..crate::libraries::Library::from_folder(folder, 0, 0)
        };
        let (a, b, c) = (
            l("Manga", "Manga"),
            l("~bram/Manga", "manga"),
            l("x", "a/b"),
        );
        assert_eq!(
            library_names(&[&a, &b, &c]),
            [
                ("Manga".to_owned(), "Manga".to_owned()),
                ("~bram/Manga".to_owned(), "manga (2)".to_owned()),
                ("x".to_owned(), "a_b".to_owned())
            ]
        );
        assert_eq!(
            meta_name("Manga/Starfall/Starfall v01.cbz"),
            "Manga/Starfall/Starfall v01.metadata.json"
        );
    }
}
