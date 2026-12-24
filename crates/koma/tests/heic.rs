//! HEIC photos (phones, cameras): a set of them is indexed, gets its copies,
//! and Optimize makes them AVIF.

use std::fs;

use koma::archive::size::Size;
use koma::catalog::Catalog;
use koma::copies::Kind;
use koma_fixtures::zip::{Compression, ZipWriter};

/// Made-up pictures (heic-tracer's test files).
const PLAIN: &[u8] = include_bytes!("heic/plain.heic");
const TURNED: &[u8] = include_bytes!("heic/rotate1.heic");

#[test]
fn a_set_of_heic_photos_gets_its_pages_and_copies() {
    let root = std::env::temp_dir().join(format!("koma-heic-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let data = root.join("data");
    let lib = data.join("library");
    fs::create_dir_all(lib.join("Cosplay/Mirelle")).unwrap();
    let mut z = ZipWriter::new();
    z.add("01.HEIC", PLAIN, Compression::Stored);
    z.add("02.heif", TURNED, Compression::Deflated);
    fs::write(lib.join("Cosplay/Mirelle/Summer Beach.zip"), z.finish()).unwrap();

    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::walk(&lib, &data, &mut c).unwrap();
    let series = c.series().unwrap();
    let book = c.books(series[0].id).unwrap()[0].id;
    let pages = c.pages(book).unwrap();
    assert_eq!(pages.len(), 2);
    let shown = koma::variants::decode(PLAIN, &koma::variants::Limits::default()).unwrap();
    let sizes = [(shown.width, shown.height), (shown.height, shown.width)];
    for (page, (width, height)) in pages.iter().zip(sizes) {
        assert_eq!(page.format, "heic");
        assert_eq!(page.size, Some(Size { width, height }));
        let copies = c.copies_of(&page.hash).unwrap();
        let screen = copies.iter().find(|c| c.0 == Kind::Screen);
        assert_eq!(screen.map(|s| (s.1, s.2)), Some((width, height)));
        assert!(copies.iter().any(|c| c.0 == Kind::Thumb));
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_heic_page_is_optimised_to_avif() {
    use koma::convert::{Preset, convert_page};
    let limits = koma::variants::Limits::default();
    let (avif, ext) = convert_page(PLAIN, "heic", Preset::Default, &limits)
        .unwrap()
        .expect("smaller as AVIF");
    assert_eq!(ext, "avif");
    let page = koma::variants::decode(PLAIN, &limits).unwrap();
    let back = koma::variants::decode(&avif, &limits).unwrap();
    assert_eq!((back.width, back.height), (page.width, page.height));
    // Lossless WebP leaves it as it is.
    let lossless = convert_page(PLAIN, "heic", Preset::Lossless, &limits).unwrap();
    assert!(lossless.is_none());
}
