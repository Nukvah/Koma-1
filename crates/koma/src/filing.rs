//! The worker's side of uploads: each finished upload is checked like
//! ingest checks a book, converted where needed (CB7 to CBZ, pages
//! stored), skipped when the same bytes are already where it goes, and
//! moved into the library. [`crate::organise`] runs it as one journaled
//! change, so undo takes the books away again (to the trash).

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::archive;
use crate::archive::crc32::Crc32;
use crate::archive::page::{PageError, PageLimits, copy_page};
use crate::archive::zip::{self, Entry, Method};
use crate::archive::zipout::{self, Member};

/// What a checked upload is.
#[derive(Debug, PartialEq, Eq)]
pub enum Checked {
    /// Ready to go in, as it is (or as converted, at this path).
    Ready(PathBuf),
    /// A video in a cosplay set: taken as it is, not read.
    Video,
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default()
}

/// Checks an upload at `path` that lands as `name`, converting a CB7 to a
/// stored CBZ next to it first. In a cosplay library (`cosplay`) every
/// archive becomes a ZIP, a CBR too, and a set may hold only videos. The
/// error says, in a sentence, what is wrong.
pub fn check(path: &Path, dropped_name: &str, cosplay: bool) -> Result<Checked, String> {
    let ext = extension(dropped_name);
    match ext.as_str() {
        "mp4" | "webm" | "mkv" | "mov" | "m4v" => Ok(Checked::Video),
        "cb7" | "7z" => {
            let out = path.with_extension("cbz");
            convert(crate::sandbox::Format::SevenZ, "CB7", path, &out, cosplay)?;
            check_zip(&out, false, cosplay)?;
            Ok(Checked::Ready(out))
        }
        "cbr" | "rar" if cosplay => {
            let out = path.with_extension("cbz");
            convert(crate::sandbox::Format::Rar, "CBR", path, &out, true)?;
            check_zip(&out, false, cosplay)?;
            Ok(Checked::Ready(out))
        }
        "epub" => {
            check_zip(path, true, false)?;
            Ok(Checked::Ready(path.to_path_buf()))
        }
        "cbz" | "zip" => {
            check_zip(path, false, cosplay)?;
            Ok(Checked::Ready(path.to_path_buf()))
        }
        "cbr" | "rar" => {
            check_sandboxed(path, crate::sandbox::Format::Rar, "CBR")?;
            Ok(Checked::Ready(path.to_path_buf()))
        }
        "pdf" => {
            check_sandboxed(path, crate::sandbox::Format::PdfCheck, "PDF")?;
            Ok(Checked::Ready(path.to_path_buf()))
        }
        _ => Err("not a book Koma-1 reads".into()),
    }
}

/// A CBR or a PDF read whole in the sandbox: it must hold pages. A CBR's
/// are unpacked as ingest will, each within its limit; a PDF's are read
/// through, not drawn (ingest draws them). It is filed as it is (M11: the
/// file stays the original).
fn check_sandboxed(path: &Path, format: crate::sandbox::Format, what: &str) -> Result<(), String> {
    let mut pages = 0usize;
    crate::sandbox::read(
        format,
        path,
        false,
        &crate::scan::limits_for(format, path),
        |name, _, data| {
            if archive::is_page_name(name) {
                pages += 1;
            }
            io::copy(data, &mut io::sink()).map(|_| ())
        },
    )
    .map_err(|e| format!("This {what} cannot be read: {e}"))?;
    if pages == 0 {
        return Err("no pages in it".into());
    }
    Ok(())
}

/// An archive's index and every page in it, as ingest reads them. A cosplay
/// set may be videos alone.
fn check_zip(path: &Path, epub: bool, cosplay: bool) -> Result<(), String> {
    let entries = zip::read_file_index(path, &zip::Limits::default()).map_err(|e| {
        format!("This archive's index is broken ({e}): it was cut off or written wrong")
    })?;
    if epub {
        if !entries.iter().any(|e| e.name == "META-INF/container.xml") {
            return Err("not an EPUB: it has no META-INF/container.xml".into());
        }
        return Ok(());
    }
    let pages = archive::pages(&entries);
    if pages.is_empty() {
        if cosplay && !archive::videos(&entries).is_empty() {
            return Ok(());
        }
        return Err(if cosplay {
            "no photos or videos in it".into()
        } else {
            "no pages in it".into()
        });
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    let limits = PageLimits::default();
    for e in pages {
        match copy_page(&file, e, &limits, &mut io::sink()) {
            Ok(_) => {}
            Err(PageError::Corrupt(_)) => {
                return Err(format!(
                    "This archive is damaged: {}, {}",
                    e.name,
                    damage(&file, e)
                ));
            }
            Err(err) => return Err(format!("{}: {err}", e.name)),
        }
    }
    Ok(())
}

/// What exactly is wrong with a page whose bytes do not check out: same
/// size and another checksum means bytes changed; less means cut off.
fn damage(file: &File, e: &Entry) -> String {
    if e.method != Method::Stored {
        return "its compressed data does not unpack to what the archive says".into();
    }
    let mut crc = Crc32::default();
    let mut left = e.compressed_size;
    let mut at = e.data_offset;
    let mut buf = vec![0u8; 256 * 1024];
    let mut read = 0u64;
    while left > 0 {
        let want = (left as usize).min(buf.len());
        match crate::system::read_at(file, &mut buf[..want], at) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                crc.update(&buf[..n]);
                at += n as u64;
                left -= n as u64;
                read += n as u64;
            }
        }
    }
    if read < e.compressed_size {
        return format!(
            "it stops after {read} of {} bytes: the file was cut off",
            e.compressed_size
        );
    }
    format!(
        "stored checksum {:08x}, content gives {:08x} ({} bytes, same size: the bytes themselves differ)",
        e.crc32,
        crc.finish(),
        e.uncompressed_size
    )
}

/// A CB7 (or, in a cosplay library, a CBR) rewritten as a stored ZIP:
/// its pages and metadata files, and its videos when `videos` (a cosplay
/// set), each within the limits ingest uses.
fn convert(
    format: crate::sandbox::Format,
    what: &str,
    from: &Path,
    to: &Path,
    videos: bool,
) -> Result<(), String> {
    let mut out = io::BufWriter::new(File::create(to).map_err(|e| e.to_string())?);
    let mut members: Vec<Member> = Vec::new();
    let mut at = 0u64;
    let mut names = std::collections::HashSet::new();
    // Each member goes through a file of its own first (its CRC must be in
    // the header before its bytes), so a video is never held in memory.
    let scratch = to.with_extension("member");
    // Decoded in the sandbox (M11): LZMA and RAR are hostile parsers.
    let read = crate::sandbox::read(
        format,
        from,
        videos,
        &crate::sandbox::Limits::default(),
        |m_name, m_size, data| {
            let name = m_name.trim_start_matches('/').to_owned();
            if !names.insert(name.to_lowercase()) {
                // The same name twice: the first one stays.
                io::copy(data, &mut io::sink())?;
                return Ok(());
            }
            let mut crc = Crc32::default();
            let mut size = 0u64;
            {
                let mut tmp = io::BufWriter::new(File::create(&scratch)?);
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    let n = data.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    crc.update(&buf[..n]);
                    tmp.write_all(&buf[..n])?;
                    size += n as u64;
                }
                tmp.flush()?;
            }
            if size != m_size {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a member is not the size it says",
                ));
            }
            let crc = crc.finish();
            let header = zipout::local_header(&name, crc, size);
            out.write_all(&header)?;
            io::copy(&mut File::open(&scratch)?, &mut out)?;
            members.push(Member {
                name: name.clone(),
                crc,
                size,
                offset: at,
            });
            at += header.len() as u64 + size;
            Ok(())
        },
    );
    let _ = crate::system::remove_file(&scratch);
    if let Err(e) = read {
        let _ = crate::system::remove_file(to);
        return Err(format!("This {what} cannot be read: {e}"));
    }
    out.write_all(&zipout::central_directory(&members, at, 0xFFFF_FFFF))
        .and_then(|()| out.flush())
        .map_err(|e| e.to_string())?;
    out.get_ref().sync_all().map_err(|e| e.to_string())?;
    Ok(())
}

/// The BLAKE3 hash of a file's bytes, as the blob store names it.
pub(crate) fn hash(path: &Path) -> io::Result<blake3::Hash> {
    let mut h = blake3::Hasher::new();
    io::copy(&mut File::open(path)?, &mut h)?;
    Ok(h.finalize())
}

/// Moves `from` to `to` (a free path): a rename on one drive, else a copy
/// made safe on disk before the original goes.
pub fn put(from: &Path, to: &Path) -> io::Result<()> {
    match crate::system::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if crate::system::different_drives(&e) => {
            // The uploads folder is on another drive.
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
            copied?;
            crate::system::remove_file(from)
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::crc32::checksum;
    use std::fs;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("koma-filing-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn zip_of(pages: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut members = Vec::new();
        for (name, data) in pages {
            let crc = checksum(data);
            members.push(Member {
                name: (*name).into(),
                crc,
                size: data.len() as u64,
                offset: out.len() as u64,
            });
            out.extend(zipout::local_header(name, crc, data.len() as u64));
            out.extend(*data);
        }
        let at = out.len() as u64;
        out.extend(zipout::central_directory(&members, at, 0xFFFF_FFFF));
        out
    }

    #[test]
    fn a_damaged_page_is_explained() {
        let d = dir("damaged");
        let page = vec![7u8; 5000];
        let mut bytes = zip_of(&[("001.jpg", &page), ("002.jpg", b"second page")]);
        bytes[2000] ^= 0xFF; // same size, a byte changed
        let p = d.join("Starfall 03.cbz");
        fs::write(&p, &bytes).unwrap();
        let why = check(&p, "Starfall 03.cbz", false).unwrap_err();
        assert!(why.contains("damaged") && why.contains("001.jpg"), "{why}");
        assert!(why.contains("the bytes themselves differ"), "{why}");

        // An index that points to the wrong places is broken, not "changed bytes".
        let mut bytes = zip_of(&[("001.jpg", &page)]);
        let end = bytes.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap();
        let at = u32::from_le_bytes(bytes[end + 16..end + 20].try_into().unwrap());
        bytes[end + 16..end + 20].copy_from_slice(&(at - 16).to_le_bytes());
        fs::write(&p, &bytes).unwrap();
        let why = check(&p, "Starfall 03.cbz", false).unwrap_err();
        assert!(why.contains("index") && !why.contains("checksum"), "{why}");
    }

    #[test]
    fn a_pdf_is_read_through_in_the_sandbox_and_filed_as_it_is() {
        use koma_fixtures::pdf::{Page, write};
        let d = dir("pdf");
        let pdf = write(&[Page::Drawn("Starfall"), Page::Drawn("Moonforge")]);
        fs::write(d.join("x.part"), &pdf).unwrap();
        assert!(matches!(
            check(&d.join("x.part"), "Starfall 07.pdf", false),
            Ok(Checked::Ready(p)) if p == d.join("x.part")
        ));
        fs::write(d.join("y.part"), &pdf[..pdf.len() - 30]).unwrap();
        let why = check(&d.join("y.part"), "Starfall 08.pdf", false).unwrap_err();
        assert!(
            why.contains("This PDF cannot be read") && why.contains("cut off"),
            "{why}"
        );
    }

    #[test]
    fn a_cbr_is_read_in_the_sandbox_and_filed_as_it_is() {
        let d = dir("cbr");
        let page = koma_fixtures::png::page(20, 30, 1);
        let rar = koma_fixtures::rar::write(
            &[("01.png", &page), ("ComicInfo.xml", b"<ComicInfo/>")],
            rars::ArchiveVersion::Rar50,
            true,
        );
        fs::write(d.join("x.part"), &rar).unwrap();
        assert!(matches!(
            check(&d.join("x.part"), "Starfall 04.cbr", false),
            Ok(Checked::Ready(p)) if p == d.join("x.part")
        ));
        // Cut off: refused, with why.
        fs::write(d.join("y.part"), &rar[..rar.len() / 2]).unwrap();
        let why = check(&d.join("y.part"), "Starfall 05.cbr", false).unwrap_err();
        assert!(why.contains("This CBR cannot be read"), "{why}");
        // No pages.
        let none =
            koma_fixtures::rar::write(&[("notes.txt", b"hi")], rars::ArchiveVersion::Rar50, false);
        fs::write(d.join("z.part"), &none).unwrap();
        assert_eq!(
            check(&d.join("z.part"), "Starfall 06.cbr", false).unwrap_err(),
            "no pages in it"
        );
    }

    #[test]
    fn in_a_cosplay_library_a_cbr_becomes_a_zip_and_videos_alone_are_a_set() {
        let d = dir("cosplay");
        let page = koma_fixtures::png::page(20, 30, 1);
        let rar = koma_fixtures::rar::write(
            &[("01.png", &page), ("clip.mp4", b"not really a video")],
            rars::ArchiveVersion::Rar50,
            false,
        );
        fs::write(d.join("x.part"), &rar).unwrap();
        let got = check(&d.join("x.part"), "Mirelle - Starfall.cbr", true);
        let Ok(Checked::Ready(out)) = got else {
            panic!("a CBR in a cosplay library is taken: {got:?}");
        };
        assert_eq!(out, d.join("x.cbz"));
        let entries = zip::read_file_index(&out, &zip::Limits::default()).unwrap();
        assert_eq!(archive::pages(&entries).len(), 1);
        assert_eq!(archive::videos(&entries).len(), 1);

        // Videos and nothing else: a set in a cosplay library, nothing in a comic one.
        fs::write(d.join("v.part"), zip_of(&[("clip.mp4", b"a video")])).unwrap();
        assert!(matches!(
            check(&d.join("v.part"), "Mirelle - Moonforge.zip", true),
            Ok(Checked::Ready(_))
        ));
        assert_eq!(
            check(&d.join("v.part"), "Starfall 01.cbz", false).unwrap_err(),
            "no pages in it"
        );
    }
}
