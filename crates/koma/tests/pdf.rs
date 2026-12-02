//! PDF (M11, wave 3): read once in the sandbox with hayro. A scanned page
//! keeps its own picture (the JPEG's bytes as they are); any other page is
//! drawn once, as a PNG. A broken PDF fails alone, and says why.

use std::fs;
use std::path::PathBuf;

use koma::blobs::BlobStore;
use koma::catalog::Catalog;
use koma::sandbox::{self, Format, Limits};
use koma_fixtures::pdf::{self, Page};

fn root(name: &str) -> PathBuf {
    let r = std::env::temp_dir().join(format!("koma-pdf-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&r);
    fs::create_dir_all(r.join("data")).unwrap();
    r
}

fn jpeg(w: u16, h: u16, seed: u8) -> Vec<u8> {
    let rgb: Vec<u8> = (0..u32::from(w) * u32::from(h))
        .flat_map(|i| [(i % 251) as u8 ^ seed, (i / 7 % 253) as u8, seed])
        .collect();
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 85)
        .encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb)
        .unwrap();
    out
}

fn scan(jpeg: &[u8], ocr: bool) -> Page<'_> {
    Page::Scan {
        jpeg,
        width: 300,
        height: 450,
        ocr,
    }
}

/// What the sandbox sends for the PDF at `path`: names and bytes.
fn decoded(path: &std::path::Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut got = Vec::new();
    sandbox::read(
        Format::Pdf,
        path,
        false,
        &Limits::default(),
        |name, _, data| {
            let mut bytes = Vec::new();
            data.read_to_end(&mut bytes)?;
            got.push((name.to_owned(), bytes));
            Ok(())
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(got)
}

#[test]
fn scans_keep_their_picture_and_the_rest_is_drawn() {
    let r = root("decode");
    let (first, last) = (jpeg(300, 450, 1), jpeg(300, 450, 2));
    let path = r.join("Starfall 01.pdf");
    fs::write(
        &path,
        pdf::write(&[
            scan(&first, false),
            Page::Drawn("Moonforge"),
            scan(&last, true),
        ]),
    )
    .unwrap();
    let got = decoded(&path).unwrap();
    let names: Vec<&str> = got.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["00001.jpg", "00002.png", "00003.jpg"]);
    // Scans: the very bytes stored in the PDF, OCR text over it or not.
    assert_eq!(got[0].1, first);
    assert_eq!(got[2].1, last);
    // Drawn: 600 by 900 points at 2400 pixels the long side; the red square
    // (100..300, 200..400 from the top) red, the corner white.
    let drawn = image::load_from_memory(&got[1].1).unwrap().to_rgb8();
    assert_eq!(drawn.dimensions(), (1600, 2400));
    assert_eq!(drawn.get_pixel(533, 800).0, [255, 0, 0]);
    assert_eq!(drawn.get_pixel(10, 10).0, [255, 255, 255]);
    // Its line of text, in Helvetica (not in the PDF: one of the standard
    // fonts), drawn black along the baseline 600 points from the top.
    let inked = (267..750)
        .flat_map(|x| (1530..1600).map(move |y| (x, y)))
        .filter(|&(x, y)| drawn.get_pixel(x, y).0[0] < 80)
        .count();
    assert!(inked > 2000, "the text is drawn: {inked} dark pixels");
    let _ = fs::remove_dir_all(&r);
}

#[test]
fn pdfs_are_indexed_once_and_a_broken_one_fails_alone() {
    let r = root("index");
    let lib = r.join("library/comics/Starfall");
    fs::create_dir_all(&lib).unwrap();
    let pages = [jpeg(300, 450, 3), jpeg(300, 450, 4)];
    let book = pdf::write(&[scan(&pages[0], false), scan(&pages[1], true)]);
    fs::write(lib.join("Starfall 01.pdf"), &book).unwrap();
    // Cut off (hayro would mend it, short of pages), and not a PDF at all.
    fs::write(lib.join("Starfall 02.pdf"), &book[..book.len() / 2]).unwrap();
    fs::write(
        lib.join("Starfall 03.pdf"),
        b"%PDF-1.7\nnothing else\n%%EOF\n",
    )
    .unwrap();

    let data = r.join("data");
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    let report = koma::scan::scan(&r.join("library"), &data, &mut c).unwrap();
    assert_eq!((report.indexed, report.failed), (1, 2), "{report:?}");
    let errors = format!("{:?}", c.errors().unwrap());
    assert!(errors.contains("cut off"), "{errors}");

    let blobs = BlobStore::new(&data);
    let b = c
        .series()
        .unwrap()
        .into_iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .find(|b| b.path.ends_with("Starfall 01.pdf"))
        .expect("indexed");
    let got: Vec<Vec<u8>> = c
        .pages(b.id)
        .unwrap()
        .iter()
        .map(|p| fs::read(blobs.path(&p.hash, &p.format)).unwrap())
        .collect();
    assert_eq!(got, pages);
    let _ = fs::remove_dir_all(&r);
}
