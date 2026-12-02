//! A stored ZIP of files that is never written anywhere (M9, wave 2e): its
//! layout is worked out from what the catalogue knows (each member's name,
//! length and CRC-32, and where its bytes are), so its exact size is known
//! before the first byte, and any byte range of it can be sent at once by
//! reading only the files that range covers. A series download, and each
//! chunk of a takeout, is one. The same members always give the same
//! bytes (no times), so a download cut off resumes where it stopped.
//!
//! Stored, classic ZIP: any tool opens it; ZIP64 records only where an
//! offset, a member's size or the member count needs them (past 4 GiB).

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::archive::zipout::{self, Member};

/// Where a member's bytes are.
#[derive(Clone, Debug)]
pub enum Source {
    /// A file (a book's original in the blob store), whole.
    File(PathBuf),
    /// Bytes made for it (a `metadata.json`, a manifest).
    Bytes(Arc<Vec<u8>>),
}

/// One member: its name in the ZIP, its length and CRC-32, its bytes.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub len: u64,
    pub crc: u32,
    pub source: Source,
}

impl Item {
    /// A member of bytes made for it.
    pub fn bytes(name: &str, bytes: Vec<u8>) -> Item {
        Item {
            name: name.to_owned(),
            len: bytes.len() as u64,
            crc: crate::archive::crc32::checksum(&bytes),
            source: Source::Bytes(Arc::new(bytes)),
        }
    }
}

/// The layout of a ZIP of `items`: where each one starts, and its central
/// directory.
#[derive(Clone, Debug)]
pub struct Layout {
    items: Vec<Item>,
    /// Each item's local header offset.
    starts: Vec<u64>,
    headers: Vec<Vec<u8>>,
    directory: Vec<u8>,
    directory_at: u64,
}

impl Layout {
    /// The layout of a ZIP of `items`, in this order, or why there can be
    /// none (names twice).
    pub fn new(items: Vec<Item>) -> Result<Layout, String> {
        let mut seen = std::collections::HashSet::new();
        let mut starts = Vec::with_capacity(items.len());
        let mut headers = Vec::with_capacity(items.len());
        let mut members = Vec::with_capacity(items.len());
        let mut at = 0u64;
        for item in &items {
            let size = item.len;
            if !seen.insert(item.name.to_lowercase()) {
                return Err(format!("{} twice", item.name));
            }
            let header = zipout::local_header(&item.name, item.crc, size);
            starts.push(at);
            members.push(Member {
                name: item.name.clone(),
                crc: item.crc,
                size,
                offset: at,
            });
            at += header.len() as u64 + item.len;
            headers.push(header);
        }
        let directory = zipout::central_directory(&members, at, 0xFFFF_FFFF);
        Ok(Layout {
            items,
            starts,
            headers,
            directory,
            directory_at: at,
        })
    }

    /// Its size in bytes.
    pub fn len(&self) -> u64 {
        self.directory_at + self.directory.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Writes its bytes from `from` up to `to` (not included) to `out`,
    /// reading only the files that range covers. A file shorter than the
    /// catalogue says (changed or gone) is an error, never wrong bytes.
    pub fn write(&self, from: u64, to: u64, out: &mut dyn Write) -> io::Result<()> {
        let to = to.min(self.len());
        if from >= to {
            return Ok(());
        }
        for (i, item) in self.items.iter().enumerate() {
            let start = self.starts[i];
            let header = &self.headers[i];
            let data_at = start + header.len() as u64;
            let end = data_at + item.len;
            if end <= from {
                continue;
            }
            if start >= to {
                break;
            }
            write_slice(header, start, from, to, out)?;
            let (a, b) = (from.max(data_at), to.min(end));
            if a < b {
                let (skip, take) = (a - data_at, b - a);
                match &item.source {
                    Source::Bytes(bytes) => {
                        out.write_all(&bytes[skip as usize..(skip + take) as usize])?;
                    }
                    Source::File(path) => copy_range(path, skip, take, item.len, out)?,
                }
            }
        }
        write_slice(&self.directory, self.directory_at, from, to, out)
    }
}

/// Writes the part of `bytes` (which sit at `at`) inside `from..to`.
fn write_slice(bytes: &[u8], at: u64, from: u64, to: u64, out: &mut dyn Write) -> io::Result<()> {
    let end = at + bytes.len() as u64;
    let (a, b) = (from.max(at), to.min(end));
    if a < b {
        out.write_all(&bytes[(a - at) as usize..(b - at) as usize])?;
    }
    Ok(())
}

/// Copies `take` bytes of the file at `path` from `skip` on; the file must
/// be `len` bytes long.
fn copy_range(
    path: &PathBuf,
    skip: u64,
    take: u64,
    len: u64,
    out: &mut dyn Write,
) -> io::Result<()> {
    let file = File::open(path)?;
    if file.metadata()?.len() != len {
        return Err(io::Error::other(format!(
            "{} is not the size the catalogue says",
            path.display()
        )));
    }
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    while done < take {
        let n = (take - done).min(buf.len() as u64) as usize;
        file.read_exact_at(&mut buf[..n], skip + done)?;
        out.write_all(&buf[..n])?;
        done += n as u64;
    }
    Ok(())
}

/// A range a request asks for that is not in the file (answered 416).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unsatisfiable;

/// A single byte range a request asks for (`Range: bytes=a-b`, `a-` or
/// `-n`) within `len` bytes, as `from..to`; `None` for the whole.
/// Several ranges are not served: the whole is sent instead.
pub fn range(header: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, Unsatisfiable> {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else {
        return Ok(None);
    };
    if spec.contains(',') {
        return Ok(None);
    }
    let (a, b) = spec.split_once('-').ok_or(Unsatisfiable)?;
    let (a, b) = (a.trim(), b.trim());
    let (from, to) = if a.is_empty() {
        let n: u64 = b.parse().map_err(|_| Unsatisfiable)?;
        if n == 0 {
            return Err(Unsatisfiable);
        }
        (len.saturating_sub(n), len)
    } else {
        let from: u64 = a.parse().map_err(|_| Unsatisfiable)?;
        let to = if b.is_empty() {
            len
        } else {
            b.parse::<u64>()
                .map_err(|_| Unsatisfiable)?
                .saturating_add(1)
                .min(len)
        };
        (from, to)
    };
    if from >= len || from >= to {
        return Err(Unsatisfiable);
    }
    Ok(Some((from, to)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::zip;

    fn layout(dir: &std::path::Path) -> Layout {
        std::fs::create_dir_all(dir).unwrap();
        let a = dir.join("a.cbz");
        std::fs::write(&a, b"the first book's bytes").unwrap();
        Layout::new(vec![
            Item {
                name: "Starfall/Starfall v01.cbz".into(),
                len: 22,
                crc: crate::archive::crc32::checksum(b"the first book's bytes"),
                source: Source::File(a),
            },
            Item::bytes(
                "Starfall/Starfall v01.metadata.json",
                b"{\"title\":\"x\"}".to_vec(),
            ),
        ])
        .unwrap()
    }

    #[test]
    fn any_range_is_the_same_bytes_as_the_whole() {
        let dir = std::env::temp_dir().join(format!("koma-zipstream-{}", std::process::id()));
        let l = layout(&dir);
        let mut whole = Vec::new();
        l.write(0, l.len(), &mut whole).unwrap();
        assert_eq!(whole.len() as u64, l.len());
        let index = zip::read_index(whole.as_slice(), l.len(), &zip::Limits::default()).unwrap();
        let names: Vec<&str> = index.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Starfall/Starfall v01.cbz",
                "Starfall/Starfall v01.metadata.json"
            ]
        );
        for from in 0..l.len() {
            for to in [from + 1, from + 7, l.len()] {
                let mut part = Vec::new();
                l.write(from, to, &mut part).unwrap();
                let to = to.min(l.len()) as usize;
                assert_eq!(part, whole[from as usize..to], "{from}..{to}");
            }
        }
        // A file changed since: an error, not other bytes.
        std::fs::write(dir.join("a.cbz"), b"short").unwrap();
        assert!(l.write(0, l.len(), &mut Vec::new()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ranges_asked_for() {
        assert_eq!(range(None, 100), Ok(None));
        assert_eq!(range(Some("bytes=0-"), 100), Ok(Some((0, 100))));
        assert_eq!(range(Some("bytes=10-19"), 100), Ok(Some((10, 20))));
        assert_eq!(range(Some("bytes=90-200"), 100), Ok(Some((90, 100))));
        assert_eq!(range(Some("bytes=-10"), 100), Ok(Some((90, 100))));
        assert_eq!(range(Some("bytes=0-1,5-6"), 100), Ok(None));
        assert_eq!(range(Some("bytes=100-"), 100), Err(Unsatisfiable));
        assert_eq!(range(Some("bytes=5-4"), 100), Err(Unsatisfiable));
        assert_eq!(range(Some("bytes=x-"), 100), Err(Unsatisfiable));
        assert_eq!(range(Some("items=0-1"), 100), Ok(None));
    }

    #[test]
    fn a_member_of_4_gib_gets_zip64_sizes_and_a_name_twice_is_refused() {
        let len = u64::from(u32::MAX);
        let big = Item {
            name: "big.cbz".into(),
            len,
            crc: 0,
            source: Source::Bytes(Arc::new(Vec::new())),
        };
        let layout = Layout::new(vec![big]).unwrap();
        // Its local header with a ZIP64 extra (20), its bytes, its directory
        // entry with sizes and no offset (46 + 20), the ZIP64 end records
        // (56 + 20) and the classic one (22).
        let name = "big.cbz".len() as u64;
        assert_eq!(
            layout.len(),
            30 + name + 20 + len + 46 + name + 20 + 56 + 20 + 22
        );
        let twice = vec![Item::bytes("a", vec![1]), Item::bytes("A", vec![2])];
        assert!(Layout::new(twice).is_err());
    }
}
