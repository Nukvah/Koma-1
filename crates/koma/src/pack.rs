//! One file per book (M9, wave 2d-4): a photo folder, as the intake and an
//! import find one (a folder of images), is packed by the worker into one
//! stored archive, `<folder>.cbz` in a manga or comics library and
//! `<folder>.zip` in a cosplay one, as uploads already are. Then every book
//! is a single file: downloads send it as it is, and a takeout puts it in
//! as it is.
//!
//! The archive is made from the page blobs already in the blob store, so
//! the folder it came from is not needed: written to a temporary file,
//! synced, then put in the store under its hash (a stop half-way leaves
//! nothing), and the book's pages pointed into it, its id, progress and
//! edits kept. The images go in unchanged, under their own names, in the
//! book's page order; where natural name order would read them otherwise
//! (a `cover` first), every name gets its page number in front, so any
//! reader shows them as Koma-1 does. The same folder always packs to the
//! same bytes (no times, a fixed order), so it is stored once. Its page
//! blobs are freed afterwards ([`crate::blobs::free_unused`]); their
//! variants stay.

use std::fs::File;
use std::io::{self, BufWriter, Read, Write};

use crate::archive::crc32::checksum;
use crate::archive::zipout::{self, Member};
use crate::blobs::BlobStore;
use crate::catalog::Catalog;
use crate::libraries::Kind;
use crate::log;

/// Packs every photo-folder book there is. Returns how many were packed;
/// one that cannot be is logged and left as it is.
pub fn pack_photo_books(data: &std::path::Path, catalog: &mut Catalog) -> usize {
    let blobs = BlobStore::new(data);
    let books = match catalog.photo_books() {
        Ok(b) => b,
        Err(e) => {
            log::error(
                "pack: cannot list photo folders",
                &[("error", &e.to_string())],
            );
            return 0;
        }
    };
    let mut packed = 0;
    for (id, path) in books {
        match pack_one(&blobs, catalog, id, &path) {
            Ok(to) => {
                packed += 1;
                log::info("pack: photo folder packed", &[("from", &path), ("to", &to)]);
            }
            Err(e) => log::error(
                "pack: cannot pack a photo folder",
                &[("path", &path), ("error", &e)],
            ),
        }
    }
    packed
}

/// The names the pages go in under, in page order: their own, or, where
/// natural order would read them otherwise, each with its number in front.
pub fn member_names(own: &[String]) -> Vec<String> {
    let mut sorted = own.to_vec();
    sorted.sort_by(|a, b| crate::natsort::compare_paths(a, b));
    let unique = {
        let mut lower: Vec<String> = own.iter().map(|n| n.to_lowercase()).collect();
        lower.sort();
        lower.dedup();
        lower.len() == own.len()
    };
    if sorted == own && unique {
        return own.to_vec();
    }
    let width = own.len().to_string().len().max(3);
    own.iter()
        .enumerate()
        .map(|(i, n)| format!("{:0width$} {n}", i + 1))
        .collect()
}

fn pack_one(
    blobs: &BlobStore,
    catalog: &mut Catalog,
    id: i64,
    path: &str,
) -> Result<String, String> {
    let e = |e: rusqlite::Error| e.to_string();
    let pages = catalog.pages(id).map_err(e)?;
    let videos = catalog.videos_of(id).map_err(e)?;
    if pages.is_empty() && videos.is_empty() {
        return Err("no pages".into());
    }
    // Photos and videos in the set's order: each video after `at` photos.
    let order = media_order(pages.len(), &videos);
    let own: Vec<String> = order
        .iter()
        .map(|m| match *m {
            Media::Page(i) => {
                let file = pages[i].file.as_deref().unwrap_or_default();
                file.rsplit('/').next().unwrap_or(file).to_owned()
            }
            Media::Video(i) => videos[i].name.clone(),
        })
        .collect();
    let names = member_names(&own);
    let series = crate::scan::place_of(path, true).2.0;
    let library = crate::libraries::library_of(&series).to_owned();
    let kind = crate::libraries::Library::from_folder(&library, 0, 0)
        .with(catalog.library_setting(&library).map_err(e)?.as_ref())
        .kind;
    let ext = if kind == Kind::Cosplay { "zip" } else { "cbz" };

    // Written to a temporary file in the store, hashed as it goes.
    let (temp, file) = blobs.temp().map_err(|e| e.to_string())?;
    let written = (|| -> io::Result<Packed> {
        let mut out = HashingWriter::new(BufWriter::new(file));
        let mut members = Vec::with_capacity(order.len());
        let mut offsets = Vec::with_capacity(pages.len());
        let mut video_offsets = Vec::with_capacity(videos.len());
        for (m, name) in order.iter().zip(&names) {
            let offset = out.at;
            let (crc, size) = match *m {
                Media::Page(i) => {
                    let page = &pages[i];
                    let mut bytes = Vec::with_capacity(page.length as usize);
                    File::open(blobs.path(&page.hash, &page.format))?.read_to_end(&mut bytes)?;
                    if blake3::hash(&bytes) != page.hash || bytes.len() as u64 != page.length {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("page {} is not the bytes it was", page.number + 1),
                        ));
                    }
                    let size = u32::try_from(bytes.len()).map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "a page over 4 GiB")
                    })?;
                    let crc = checksum(&bytes);
                    out.write_all(&zipout::local_header(name, crc, size))?;
                    offsets.push((page.number, out.at));
                    out.write_all(&bytes)?;
                    (crc, size)
                }
                Media::Video(i) => {
                    let (crc, size) = copy_video(blobs, &videos[i], name, &mut out)?;
                    video_offsets.push((videos[i].number, out.at - u64::from(size)));
                    (crc, size)
                }
            };
            members.push(Member {
                name: name.clone(),
                crc,
                size,
                offset,
            });
        }
        let at = out.at;
        out.write_all(&zipout::central_directory(&members, at, 0xFFFF_FFFF))?;
        out.inner.flush()?;
        out.inner.get_ref().sync_all()?;
        Ok((
            out.hash.finalize(),
            out.crc.finish(),
            out.at,
            offsets,
            video_offsets,
        ))
    })();
    let (hash, crc, size, offsets, video_offsets) = match written {
        Ok(w) => w,
        Err(err) => {
            let _ = std::fs::remove_file(&temp);
            return Err(err.to_string());
        }
    };
    blobs.commit(&temp, &hash, ext).map_err(|e| e.to_string())?;

    // `<folder>.cbz` beside where the folder was, numbered if that is taken.
    let to = std::iter::once(format!("{path}.{ext}"))
        .chain((2..1000).map(|i| format!("{path} ({i}).{ext}")))
        .find(|p| !catalog.path_taken(p).unwrap_or(true))
        .ok_or("no free name")?;
    catalog
        .packed(id, &to, (&hash, ext, crc), size, (&offsets, &video_offsets))
        .map_err(e)?;
    Ok(to)
}

/// An archive written: its hash, its CRC-32, its size, and each page's and
/// video's offset in it.
type Packed = (blake3::Hash, u32, u64, Vec<(i64, u64)>, Vec<(i64, u64)>);

/// A member of a set in its order: a page or a video, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Media {
    Page(usize),
    Video(usize),
}

/// `pages` photos and the `videos` in the set's order: each video after
/// `at` photos, videos at the same place in their own order.
pub(crate) fn media_order(pages: usize, videos: &[crate::catalog::Video]) -> Vec<Media> {
    let mut out = Vec::with_capacity(pages + videos.len());
    let mut v = 0;
    for p in 0..=pages {
        while v < videos.len() && videos[v].at.max(0) as usize <= p {
            out.push(Media::Video(v));
            v += 1;
        }
        if p < pages {
            out.push(Media::Page(p));
        }
    }
    out.extend((v..videos.len()).map(Media::Video));
    out
}

/// Writes a video blob as a stored member named `name`, streamed (a video
/// can be gigabytes): read once for its CRC-32 and hash, then copied.
/// Returns its CRC-32 and size.
pub(crate) fn copy_video(
    blobs: &BlobStore,
    video: &crate::catalog::Video,
    name: &str,
    out: &mut impl Write,
) -> io::Result<(u32, u32)> {
    let path = blobs.path(&video.hash, &video.format);
    let wrong = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not the bytes it was", video.name),
        )
    };
    let size = u32::try_from(video.length)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a video over 4 GiB"))?;
    let crc = crate::blobs::crc_of(&path)?;
    out.write_all(&zipout::local_header(name, crc, size))?;
    let mut hasher = blake3::Hasher::new();
    let mut file = File::open(&path)?.take(video.length + 1);
    let mut buf = vec![0u8; 1 << 20];
    let mut n = 0u64;
    loop {
        let got = file.read(&mut buf)?;
        if got == 0 {
            break;
        }
        hasher.update(&buf[..got]);
        out.write_all(&buf[..got])?;
        n += got as u64;
    }
    if n != video.length || hasher.finalize() != video.hash {
        return Err(wrong());
    }
    Ok((crc, size))
}

/// Writes through, hashing and counting the bytes (also the converter's,
/// [`crate::convert`]).
pub(crate) struct HashingWriter<W: Write> {
    inner: W,
    hash: blake3::Hasher,
    crc: crate::archive::crc32::Crc32,
    /// Bytes written so far.
    pub(crate) at: u64,
}

impl<W: Write> HashingWriter<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self {
            inner,
            hash: blake3::Hasher::new(),
            crc: crate::archive::crc32::Crc32::default(),
            at: 0,
        }
    }

    /// Flushed: the BLAKE3 hash, the CRC-32 and the length of what was
    /// written, and the writer.
    pub(crate) fn finish(mut self) -> io::Result<(blake3::Hash, u32, u64, W)> {
        self.inner.flush()?;
        Ok((self.hash.finalize(), self.crc.finish(), self.at, self.inner))
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.update(&buf[..n]);
        self.crc.update(&buf[..n]);
        self.at += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_the_page_order() {
        let own = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        // Already in natural order: as they are.
        assert_eq!(
            member_names(&own(&["01.png", "02.png", "10.png"])),
            own(&["01.png", "02.png", "10.png"])
        );
        // A cover first: numbered, so every reader keeps it first.
        assert_eq!(
            member_names(&own(&["cover.jpg", "01.jpg", "02.jpg"])),
            own(&["001 cover.jpg", "002 01.jpg", "003 02.jpg"])
        );
        // Names alike but for case: numbered, so none is lost.
        assert_eq!(
            member_names(&own(&["a.png", "A.png"])),
            own(&["001 a.png", "002 A.png"])
        );
    }
}
