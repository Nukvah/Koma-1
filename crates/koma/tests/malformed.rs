//! M11's exit check: a made-up library of hostile books crashes no more
//! than its own job. Cut and garbage books of every format, a ZIP bomb,
//! members claiming sizes they do not have, a PDF whose page tree loops and
//! an EPUB whose spine is its own package sit beside good books; one
//! `koma worker` takes them in, indexes every good book, fails each bad one
//! with a reason, and keeps running. A sandboxed decoder that hangs or eats
//! memory is killed, and the next one still runs.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use koma::catalog::Catalog;
use koma::sandbox::{self, Format, Limits};
use koma_fixtures::zip::{Compression, ZipWriter};
use koma_fixtures::{epub::Epub, pdf, png, rar, sevenz};

fn pages() -> Vec<(String, Vec<u8>)> {
    (1..=3)
        .map(|n| (format!("{n}.png"), png::page(30, 45, n)))
        .collect()
}

fn cbz(pages: &[(String, Vec<u8>)], compression: Compression) -> Vec<u8> {
    let mut z = ZipWriter::new();
    for (name, bytes) in pages {
        z.add(name, bytes, compression);
    }
    z.finish()
}

fn as_files(pages: &[(String, Vec<u8>)]) -> Vec<(&str, &[u8])> {
    pages
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect()
}

/// Puts `size` as the uncompressed size of the ZIP's first member, in its
/// local header and in the central directory.
fn claim_size(zip: &mut [u8], size: u32) {
    zip[22..26].copy_from_slice(&size.to_le_bytes());
    let cd = zip
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("a central directory");
    zip[cd + 24..cd + 28].copy_from_slice(&size.to_le_bytes());
}

/// Bytes that look like nothing.
fn garbage(seed: u32, len: usize) -> Vec<u8> {
    let mut h = seed.wrapping_mul(0x9e37_79b9) | 1;
    (0..len)
        .map(|_| {
            h ^= h << 13;
            h ^= h >> 17;
            h ^= h << 5;
            h as u8
        })
        .collect()
}

fn cut(bytes: &[u8]) -> Vec<u8> {
    bytes[..bytes.len() * 2 / 3].to_vec()
}

/// A PDF of `objects` (numbered from 1), its cross-reference table right.
fn raw_pdf(objects: &[&str]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut at = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        at.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).as_bytes());
    for a in at {
        out.extend_from_slice(format!("{a:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// An EPUB whose only spine entry is its own package document.
fn epub_spine_of_itself() -> Vec<u8> {
    let mut z = ZipWriter::new();
    z.add("mimetype", b"application/epub+zip", Compression::Stored);
    z.add(
        "META-INF/container.xml",
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        Compression::Deflated,
    );
    z.add(
        "OEBPS/content.opf",
        br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Mirelle</dc:title></metadata><manifest><item id="self" href="content.opf" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="self"/></spine></package>"#,
        Compression::Deflated,
    );
    z.finish()
}

/// The hostile library under `lib`: `(good, bad)` paths, relative to it.
fn library(lib: &Path) -> (Vec<String>, Vec<String>) {
    let dir = lib.join("comics/Starfall");
    fs::create_dir_all(&dir).unwrap();
    let pages = pages();
    let files = as_files(&pages);
    let scan_jpeg = {
        let rgb: Vec<u8> = (0..30 * 45).flat_map(|i| [i as u8, 60, 200]).collect();
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 80)
            .encode(&rgb, 30, 45, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        out
    };

    let good_cbz = cbz(&pages, Compression::Deflated);
    let good_cb7 = sevenz::write(&files, true);
    let good_cbr = rar::write(&files, rar::VERSIONS[2], false);
    let good_pdf = pdf::write(&[
        pdf::Page::Drawn("Moonforge"),
        pdf::Page::Scan {
            jpeg: &scan_jpeg,
            width: 30,
            height: 45,
            ocr: false,
        },
    ]);
    let good_epub = Epub::new("Lone Comet", "Mirelle")
        .chapter("One", "<p>The comet was alone.</p>")
        .build();

    // A ZIP bomb: one deflated page claiming nearly 4 GiB.
    let mut bomb = cbz(&pages[..1], Compression::Deflated);
    claim_size(&mut bomb, 0xF000_0000);
    // A page claiming fewer bytes than it inflates to.
    let mut short = cbz(&pages[..1], Compression::Deflated);
    claim_size(&mut short, 10);
    // A stored page claiming more bytes than the file has.
    let mut long = cbz(&pages[..1], Compression::Stored);
    claim_size(&mut long, 1 << 20);
    let looping_pdf = raw_pdf(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 2 >>",
        "<< /Type /Pages /Kids [2 0 R] /Parent 2 0 R /Count 1 >>",
    ]);

    let good: Vec<(&str, Vec<u8>)> = vec![
        ("Starfall v01.cbz", good_cbz.clone()),
        ("Starfall v02.cb7", good_cb7.clone()),
        ("Starfall v03.cbr", good_cbr.clone()),
        ("Starfall v04.pdf", good_pdf.clone()),
        ("Starfall v05.epub", good_epub.clone()),
    ];
    let bad: Vec<(&str, Vec<u8>)> = vec![
        ("Starfall v10 cut.cbz", cut(&good_cbz)),
        ("Starfall v11 garbage.cbz", garbage(11, 4096)),
        ("Starfall v12 cut.cb7", cut(&good_cb7)),
        ("Starfall v13 garbage.cb7", garbage(13, 4096)),
        ("Starfall v14 cut.cbr", cut(&good_cbr)),
        ("Starfall v15 garbage.cbr", garbage(15, 4096)),
        ("Starfall v16 cut.pdf", cut(&good_pdf)),
        ("Starfall v17 garbage.pdf", garbage(17, 4096)),
        ("Starfall v18 cut.epub", cut(&good_epub)),
        ("Starfall v19 garbage.epub", garbage(19, 4096)),
        ("Starfall v20 bomb.cbz", bomb),
        ("Starfall v21 short.cbz", short),
        ("Starfall v22 long.cbz", long),
        ("Starfall v23 loop.pdf", looping_pdf),
        ("Starfall v24 self.epub", epub_spine_of_itself()),
    ];
    let mut names = (Vec::new(), Vec::new());
    for (list, out) in [(good, &mut names.0), (bad, &mut names.1)] {
        for (name, bytes) in list {
            fs::write(dir.join(name), bytes).unwrap();
            out.push(format!("comics/Starfall/{name}"));
        }
    }
    names
}

/// `(books indexed, books failed)`, as far as the catalogue has got.
fn progress(db: &Path) -> (Vec<String>, Vec<(String, String)>) {
    let Ok(c) = Catalog::open_read_only(db) else {
        return (Vec::new(), Vec::new());
    };
    let books = c
        .series()
        .map(|s| {
            s.iter()
                .flat_map(|s| c.books(s.id).unwrap_or_default())
                .map(|b| b.path)
                .collect()
        })
        .unwrap_or_default();
    (books, c.errors().unwrap_or_default())
}

#[test]
fn a_library_of_hostile_books_fails_only_its_own_books() {
    let root = std::env::temp_dir().join(format!("koma-malformed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let data = root.join("data");
    let (mut good, mut bad) = library(&data.join("library"));
    good.sort();
    bad.sort();
    let db = data.join("koma.db");

    let mut worker = Command::new(env!("CARGO_BIN_EXE_koma"))
        .arg("worker")
        .arg("--data")
        .arg(&data)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let (books, errors) = loop {
        let (mut books, errors) = progress(&db);
        books.sort();
        if books.len() + errors.len() >= good.len() + bad.len() {
            break (books, errors);
        }
        if let Some(status) = worker.try_wait().unwrap() {
            panic!("the worker stopped: {status}; indexed {books:?}, failed {errors:?}");
        }
        assert!(
            started.elapsed() < Duration::from_secs(300),
            "not done: indexed {books:?}, failed {errors:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    // Still running, once every book has been looked at.
    std::thread::sleep(Duration::from_millis(500));
    assert!(worker.try_wait().unwrap().is_none(), "the worker stopped");
    worker.kill().unwrap();
    worker.wait().unwrap();

    assert_eq!(books, good, "failed: {errors:?}");
    let failed: Vec<String> = errors.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(failed, bad, "{errors:?}");
    for (path, why) in &errors {
        assert!(!why.trim().is_empty(), "{path} failed with no reason");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_decoder_that_hangs_or_eats_memory_is_killed_and_the_next_one_runs() {
    let root = std::env::temp_dir().join(format!("koma-malformed-sb-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let f = root.join("book");
    fs::write(&f, b"anything").unwrap();
    let short = Limits {
        wall: Duration::from_secs(2),
        memory: 256 << 20,
        ..Limits::default()
    };
    let began = Instant::now();
    assert!(sandbox::read(Format::CheckHang, &f, false, &short, |_, _, _| Ok(())).is_err());
    assert!(began.elapsed() < Duration::from_secs(10));
    assert!(sandbox::read(Format::CheckMemory, &f, false, &short, |_, _, _| Ok(())).is_err());

    // The next book after them is read as ever.
    let pages = pages();
    let cbr = root.join("good.cbr");
    fs::write(&cbr, rar::write(&as_files(&pages), rar::VERSIONS[2], true)).unwrap();
    let mut got = Vec::new();
    sandbox::read(
        Format::Rar,
        &cbr,
        false,
        &Limits::default(),
        |name, _, r| {
            let mut bytes = Vec::new();
            r.read_to_end(&mut bytes)?;
            got.push((name.to_owned(), bytes));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(got, pages);
    let _ = fs::remove_dir_all(&root);
}
