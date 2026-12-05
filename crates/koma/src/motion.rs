//! Animated pages: a GIF of more than one frame, an animated WebP, an
//! APNG. Optimize leaves them as they are (a still AVIF would keep only
//! their first frame) and leaves them out of its bits per pixel, which
//! count one frame's pixels for every frame's bytes.
//!
//! What is known is kept by page content (`page_motion`, catalogue schema
//! 32): the worker reads the pages of the formats that can move once,
//! after they are scanned ([`run`]).

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::blobs::BlobStore;
use crate::catalog::{Catalog, Error, PageLocation};

/// The page formats that can move.
pub const FORMATS: [&str; 3] = ["gif", "webp", "png"];

/// Pages read at one tick of the worker.
const AT_ONCE: usize = 64;

/// How long the worker waits to look again once every page is known.
const IDLE_SECONDS: u64 = 60;

/// Of a PNG or WebP, the bytes read first: where APNG's `acTL` and
/// WebP's `VP8X` flags are. A PNG whose `IDAT` is not in them is read
/// whole.
const PREFIX: u64 = 64 * 1024;

/// Whether `bytes`, a page of `format`, moves. `None`: it cannot tell from
/// these bytes (a PNG cut before its first `IDAT`).
pub fn animated(bytes: &[u8], format: &str) -> Option<bool> {
    match format {
        "gif" => Some(gif_frames(bytes) > 1),
        "webp" => Some(webp_animated(bytes)),
        "png" => apng(bytes),
        _ => Some(false),
    }
}

/// Whether a whole page moves (a cut PNG counts as still).
pub fn moves(bytes: &[u8], format: &str) -> bool {
    animated(bytes, format).unwrap_or(false)
}

/// The frames of a GIF, counted up to 2.
fn gif_frames(b: &[u8]) -> u32 {
    if b.len() < 13 || !b.starts_with(b"GIF8") {
        return 0;
    }
    let mut at = 13;
    if b[10] & 0x80 != 0 {
        at += 3 << ((b[10] & 7) + 1);
    }
    let mut frames = 0;
    // Sub-blocks from `at`: the index after their terminator.
    let skip = |mut at: usize| -> Option<usize> {
        loop {
            let n = *b.get(at)? as usize;
            at += 1 + n;
            if n == 0 {
                return Some(at);
            }
        }
    };
    while let Some(&block) = b.get(at) {
        match block {
            0x21 => match skip(at + 2) {
                Some(next) => at = next,
                None => break,
            },
            0x2C => {
                frames += 1;
                if frames > 1 {
                    break;
                }
                let Some(&flags) = b.get(at + 9) else { break };
                at += 10;
                if flags & 0x80 != 0 {
                    at += 3 << ((flags & 7) + 1);
                }
                // The LZW code size, then the image's sub-blocks.
                match skip(at + 1) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            _ => break,
        }
    }
    frames
}

/// A WebP with `VP8X`'s animation flag.
fn webp_animated(b: &[u8]) -> bool {
    b.len() >= 21
        && &b[0..4] == b"RIFF"
        && &b[8..12] == b"WEBP"
        && &b[12..16] == b"VP8X"
        && b[20] & 0x02 != 0
}

/// An APNG of more than one frame: an `acTL` before the first `IDAT`.
fn apng(b: &[u8]) -> Option<bool> {
    if !b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(false);
    }
    let mut at = 8usize;
    loop {
        let head = b.get(at..at + 8)?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        match &head[4..8] {
            b"IDAT" | b"IEND" => return Some(false),
            b"acTL" => {
                let frames = b.get(at + 8..at + 12)?;
                return Some(u32::from_be_bytes([frames[0], frames[1], frames[2], frames[3]]) > 1);
            }
            _ => at = at.checked_add(12 + len)?,
        }
    }
}

/// The first `max` bytes of a page (not checked against its hash: only
/// looked at).
fn read_start(
    library: &Path,
    blobs: &BlobStore,
    hash: &blake3::Hash,
    place: &PageLocation,
    max: u64,
) -> std::io::Result<Vec<u8>> {
    let (file, offset) = match place.offset {
        Some(offset) => {
            let file = match &place.original {
                Some((book, ext)) => File::open(blobs.path(book, ext))?,
                None => {
                    let rel = Path::new(&place.book_path);
                    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                        return Err(std::io::Error::other("unsafe path in catalogue"));
                    }
                    File::open(library.join(rel))?
                }
            };
            (file, offset)
        }
        None => (File::open(blobs.path(hash, &place.format))?, 0),
    };
    let len = usize::try_from(place.length.min(max)).map_err(std::io::Error::other)?;
    let mut buf = vec![0; len];
    file.read_exact_at(&mut buf, offset)?;
    Ok(buf)
}

/// Whether the page moves, read from its file: the start of a PNG or
/// WebP, a GIF whole.
fn read_animated(
    library: &Path,
    blobs: &BlobStore,
    hash: &blake3::Hash,
    place: &PageLocation,
) -> std::io::Result<bool> {
    let first = if place.format == "gif" {
        place.length
    } else {
        PREFIX
    };
    let bytes = read_start(library, blobs, hash, place, first)?;
    match animated(&bytes, &place.format) {
        Some(a) => Ok(a),
        None if (bytes.len() as u64) < place.length => {
            let all = read_start(library, blobs, hash, place, place.length)?;
            Ok(moves(&all, &place.format))
        }
        None => Ok(false),
    }
}

/// When the worker last found every page known (seconds since 1970).
static ALL_KNOWN_AT: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Reads a few pages not known yet and keeps whether they move. Returns
/// whether it read any. Once every page is known it looks again a minute
/// later (new pages come with scans).
pub fn run(library: &Path, data: &Path, catalog: &Catalog) -> bool {
    if now() < ALL_KNOWN_AT.load(Ordering::Relaxed) + IDLE_SECONDS {
        return false;
    }
    let todo = match catalog.motion_unknown(AT_ONCE) {
        Ok(t) => t,
        Err(e) => {
            crate::log::error("motion: listing pages failed", &[("error", &e.to_string())]);
            return false;
        }
    };
    if todo.is_empty() {
        ALL_KNOWN_AT.store(now(), Ordering::Relaxed);
        return false;
    }
    let blobs = BlobStore::new(data);
    let mut known = Vec::with_capacity(todo.len());
    for hash in todo {
        let place = catalog.page_by_hash(&hash).ok().flatten();
        // A page that cannot be read counts as still: Optimize reads it
        // again and checks it before it changes anything.
        let moves =
            place.is_some_and(|p| read_animated(library, &blobs, &hash, &p).unwrap_or(false));
        known.push((hash, moves));
    }
    if let Err(e) = catalog.store_motion(&known) {
        crate::log::error("motion: storing failed", &[("error", &e.to_string())]);
        return false;
    }
    true
}

/// Schema 31 to 32: what is known of pages that can move.
pub(crate) const MOTION: &str = "CREATE TABLE IF NOT EXISTS page_motion (
    hash      BLOB PRIMARY KEY,       -- a page of a format that can move
    animated  INTEGER NOT NULL        -- 1: more than one frame
) WITHOUT ROWID;";

/// `AND NOT <this>` leaves the pages known to move out of a query on
/// `pages` as `t`.
pub(crate) fn moving(t: &str) -> String {
    format!("EXISTS (SELECT 1 FROM page_motion m WHERE m.hash = {t}.hash AND m.animated = 1)")
}

impl Catalog {
    /// Pages of the formats that can move, not known yet: up to `n`.
    pub fn motion_unknown(&self, n: usize) -> Result<Vec<blake3::Hash>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT hash FROM pages
             WHERE format IN ('gif', 'webp', 'png')
               AND hash NOT IN (SELECT hash FROM page_motion)
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([n as i64], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for r in rows {
            if let Ok(h) = <[u8; 32]>::try_from(r?.as_slice()) {
                out.push(blake3::Hash::from_bytes(h));
            }
        }
        Ok(out)
    }

    pub fn store_motion(&self, known: &[(blake3::Hash, bool)]) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO page_motion (hash, animated) VALUES (?1, ?2)",
            )?;
            for (hash, moves) in known {
                stmt.execute(rusqlite::params![hash.as_bytes(), *moves])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The pages of `books` known to move: how many, and their bytes.
    pub fn moving_pages(&self, books: &[i64]) -> Result<(i64, u64), Error> {
        let list = serde_json::to_string(books).unwrap_or_else(|_| "[]".into());
        self.conn.query_row(
            &format!(
                "SELECT count(*), COALESCE(sum(length), 0) FROM pages
                 WHERE book_id IN (SELECT value FROM json_each(?1)) AND {}",
                moving("pages")
            ),
            [list],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webp_flags_tell() {
        let mut still = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x10\0\0\0".to_vec();
        assert!(!webp_animated(&still));
        still[20] |= 0x02;
        assert!(webp_animated(&still));
        assert!(!webp_animated(b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0"));
    }

    fn png(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in chunks {
            b.extend_from_slice(&(data.len() as u32).to_be_bytes());
            b.extend_from_slice(*kind);
            b.extend_from_slice(data);
            b.extend_from_slice(&[0; 4]);
        }
        b
    }

    #[test]
    fn apng_is_an_actl_of_frames_before_idat() {
        let ihdr: &[u8] = &[0; 13];
        assert_eq!(
            apng(&png(&[
                (b"IHDR", ihdr),
                (b"acTL", &[0, 0, 0, 4, 0, 0, 0, 0]),
                (b"IDAT", &[1])
            ])),
            Some(true)
        );
        assert_eq!(
            apng(&png(&[
                (b"IHDR", ihdr),
                (b"acTL", &[0, 0, 0, 1, 0, 0, 0, 0]),
                (b"IDAT", &[1])
            ])),
            Some(false)
        );
        assert_eq!(
            apng(&png(&[
                (b"IHDR", ihdr),
                (b"IDAT", &[1]),
                (b"acTL", &[0, 0, 0, 4, 0, 0, 0, 0])
            ])),
            Some(false)
        );
        // Cut before IDAT: cannot tell.
        let cut = png(&[(b"IHDR", ihdr), (b"iCCP", &[0; 100])]);
        assert_eq!(apng(&cut[..40]), None);
    }

    fn gif(frames: usize) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        // 1x1, a global colour table of 2.
        b.extend_from_slice(&[1, 0, 1, 0, 0x80, 0, 0]);
        b.extend_from_slice(&[0; 6]);
        // NETSCAPE2.0 loop.
        b.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0");
        for _ in 0..frames {
            b.extend_from_slice(&[0x21, 0xf9, 4, 0, 10, 0, 0, 0]);
            b.extend_from_slice(&[0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
            b.extend_from_slice(&[2, 2, 0x4c, 0x01, 0]);
        }
        b.push(0x3b);
        b
    }

    #[test]
    fn gif_frames_are_counted() {
        assert_eq!(gif_frames(&gif(1)), 1);
        assert_eq!(gif_frames(&gif(3)), 2);
        assert_eq!(animated(&gif(1), "gif"), Some(false));
        assert_eq!(animated(&gif(2), "gif"), Some(true));
        assert_eq!(gif_frames(b"GIF89a"), 0);
    }

    #[test]
    fn a_real_still_gif_and_webp_do_not_move() {
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 10, 10]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Gif).unwrap();
        assert_eq!(animated(out.get_ref(), "gif"), Some(false));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        assert_eq!(animated(out.get_ref(), "png"), Some(false));
    }
}
