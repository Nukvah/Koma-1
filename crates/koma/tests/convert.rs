//! The book converter (M9, wave 3): a book's pages are converted to AVIF
//! (or lossless WebP) in a new file, checked page by page; the book keeps
//! its id, its pages and its readers' progress; pages that would not get
//! smaller stay as they are; the original is kept, and Undo puts it back
//! bit for bit. A conversion waits for the night window unless asked to
//! run now, and a stop between pages goes on where it was.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use koma::accounts::{Accounts, Role};
use koma::blobs::BlobStore;
use koma::catalog::Catalog;
use koma::convert::{Preset, Step, settings};
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-convert-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data/library")).unwrap();
    root
}

/// A colour JPEG, already small: it does not shrink as lossless WebP.
fn jpeg(w: u16, h: u16) -> Vec<u8> {
    let mut rgb = Vec::new();
    for y in 0..u32::from(h) {
        for x in 0..u32::from(w) {
            rgb.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 90]);
        }
    }
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 80)
        .encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb)
        .unwrap();
    out
}

/// A CBZ of two gray PNG pages (stored, so big), a JPEG and a
/// `ComicInfo.xml`.
fn cbz(path: &Path, seed: u32) {
    let mut z = ZipWriter::new();
    z.add("ComicInfo.xml", b"<ComicInfo/>", Compression::Deflated);
    z.add("001.png", &png::page(160, 220, seed), Compression::Stored);
    z.add("002.jpg", &jpeg(160, 220), Compression::Stored);
    z.add(
        "003.png",
        &png::page(160, 220, seed + 1),
        Compression::Stored,
    );
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

struct World {
    root: PathBuf,
    lib: PathBuf,
    data: PathBuf,
    catalog: Catalog,
    accounts: Accounts,
    admin: i64,
    book: i64,
}

fn world(name: &str) -> World {
    let root = temp_root(name);
    let data = root.join("data");
    let lib = data.join("library");
    cbz(&lib.join("manga/Starfall/Starfall v01.cbz"), 3);
    let mut catalog = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut catalog).unwrap();
    let book = {
        let s = &catalog.series().unwrap()[0];
        catalog.books(s.id).unwrap()[0].id
    };
    let accounts = Accounts::open(&data.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap().id;
    World {
        root,
        lib,
        data,
        catalog,
        accounts,
        admin,
        book,
    }
}

impl World {
    fn queue(&mut self, kind: &str, payload: serde_json::Value) -> i64 {
        let op = self
            .accounts
            .queue_op(self.admin, "mirelle", kind, &payload.to_string(), kind)
            .unwrap();
        assert!(koma::organise::run(
            &self.lib,
            &self.data,
            &mut self.catalog
        ));
        op
    }

    fn step(&mut self) -> Step {
        koma::convert::step(&self.lib, &self.data, &mut self.catalog, &|| false).unwrap()
    }

    fn state(&self, op: i64) -> (String, String) {
        let s = self.catalog.op_state(op).unwrap().unwrap();
        (s.state, s.message)
    }

    /// The book's pages: (format, bytes) read the way the reader reads.
    fn pages(&self) -> Vec<(String, Vec<u8>)> {
        let blobs = BlobStore::new(&self.data);
        let (hash, ext) = self.catalog.original(self.book).unwrap().unwrap();
        let file = fs::read(blobs.path(&hash, &ext)).unwrap();
        self.catalog
            .pages(self.book)
            .unwrap()
            .iter()
            .map(|p| {
                let at = p.offset.unwrap() as usize;
                let bytes = file[at..at + p.length as usize].to_vec();
                assert_eq!(blake3::hash(&bytes), p.hash, "page {}", p.number);
                (p.format.clone(), bytes)
            })
            .collect()
    }
}

fn pixels(bytes: &[u8]) -> image::RgbaImage {
    if bytes.starts_with(b"RIFF") {
        let page = webp_tracer::decode(bytes).unwrap();
        let (w, h) = (page.width, page.height);
        return match page.color_type {
            webp_tracer::ColorType::Rgba8 => image::RgbaImage::from_raw(w, h, page.pixels).unwrap(),
            webp_tracer::ColorType::Rgb8 => {
                let rgb = image::RgbImage::from_raw(w, h, page.pixels).unwrap();
                image::DynamicImage::ImageRgb8(rgb).to_rgba8()
            }
        };
    }
    image::load_from_memory(bytes).unwrap().to_rgba8()
}

/// A page with colours under its transparent parts: they are kept too.
#[test]
fn lossless_keeps_transparency_and_the_colours_under_it() {
    let page = image::RgbaImage::from_fn(300, 200, |x, y| {
        image::Rgba([(x / 2) as u8, y as u8, 90, if x < 100 { 0 } else { 200 }])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    page.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let limits = koma::variants::Limits::default();
    let made = koma::convert::convert_page(png.get_ref(), "png", Preset::Lossless, &limits);
    let (webp, format) = made.unwrap().unwrap();
    assert_eq!(format, "webp");
    assert_eq!(pixels(&webp), page);
}

#[test]
fn a_book_is_converted_in_place_and_undo_puts_its_original_back() {
    let mut w = world("undo");
    let blobs = BlobStore::new(&w.data);
    let (orig_hash, orig_ext) = w.catalog.original(w.book).unwrap().unwrap();
    let orig_bytes = fs::read(blobs.path(&orig_hash, &orig_ext)).unwrap();
    let before = w.pages();
    // A reader's place in it, in accounts.db by the book's id.
    let key = format!("p:{}", w.book);
    w.accounts
        .keep(w.admin, &[(key.clone(), "2".into())], false)
        .unwrap();

    let op = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "default" }),
    );
    assert_eq!(w.state(op).0, "queued");
    assert_eq!(w.step(), Step::Did);
    let (state, message) = w.state(op);
    assert_eq!(state, "done", "{message}");
    assert!(message.starts_with("1 book converted"), "{message}");
    assert_eq!(w.step(), Step::Nothing);

    // The same book, its pages in the same order: the PNGs now AVIF, the
    // JPEG as it was (AVIF would not have been smaller, or it was).
    let after = w.pages();
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0].0, "avif");
    assert_eq!(after[2].0, "avif");
    let limits = koma::variants::Limits::default();
    for (b, a) in before.iter().zip(&after) {
        let pb = koma::variants::decode(&b.1, &limits).unwrap();
        let pa = koma::variants::decode(&a.1, &limits).unwrap();
        assert_eq!(
            (pb.width, pb.height, pb.gray),
            (pa.width, pa.height, pa.gray)
        );
        assert!(a.1.len() <= b.1.len());
    }
    let (new_hash, new_ext) = w.catalog.original(w.book).unwrap().unwrap();
    assert_eq!(new_ext, "cbz");
    assert_ne!(new_hash, orig_hash);
    let new_file = fs::read(blobs.path(&new_hash, &new_ext)).unwrap();
    assert!(new_file.len() < orig_bytes.len());
    // What the set's Download says: the new file's size.
    let size = w
        .catalog
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| w.catalog.books(s.id).unwrap())
        .find(|b| b.id == w.book)
        .unwrap()
        .size;
    assert_eq!(size, new_file.len() as u64);
    // Its other files are still in it.
    let index =
        koma::archive::zip::read_file_index(&blobs.path(&new_hash, &new_ext), &Default::default())
            .unwrap();
    let names: Vec<&str> = index.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"ComicInfo.xml"), "{names:?}");
    assert!(names.contains(&"001.avif"), "{names:?}");
    // The original is kept, and the reader's place did not move.
    let kept = w.catalog.kept_original(w.book).unwrap().unwrap();
    assert_eq!(kept.original, orig_hash);
    assert!(blobs.path(&orig_hash, &orig_ext).is_file());
    assert_eq!(
        w.accounts
            .kept(w.admin, std::slice::from_ref(&key))
            .unwrap(),
        [(key.clone(), "2".to_owned())]
    );

    // Undo: the original back, bit for bit, the same id and pages.
    let undo = w.queue("undo", serde_json::json!({ "op": op }));
    let (state, message) = w.state(undo);
    assert_eq!(state, "done", "{message}");
    let (hash, ext) = w.catalog.original(w.book).unwrap().unwrap();
    assert_eq!((hash, ext.as_str()), (orig_hash, orig_ext.as_str()));
    assert_eq!(fs::read(blobs.path(&hash, &ext)).unwrap(), orig_bytes);
    assert_eq!(w.pages(), before);
    assert!(w.catalog.kept_original(w.book).unwrap().is_none());
    let _ = fs::remove_dir_all(&w.root);
}

#[test]
fn lossless_keeps_every_pixel_and_leaves_what_would_not_shrink() {
    let mut w = world("lossless");
    let before = w.pages();
    let op = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "lossless" }),
    );
    assert_eq!(w.step(), Step::Did);
    assert_eq!(w.state(op).0, "done");
    let after = w.pages();
    assert_eq!(
        after.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
        ["webp", "jpg", "webp"]
    );
    // The JPEG is the same bytes; the PNGs the same pixels.
    assert_eq!(after[1], before[1]);
    for i in [0, 2] {
        assert_eq!(pixels(&after[i].1), pixels(&before[i].1), "page {i}");
    }
    // Converted already: a second time leaves it.
    let again = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "lossless" }),
    );
    let (state, message) = w.state(again);
    if state != "done" {
        assert_eq!(w.step(), Step::Did);
    }
    let (state, message2) = w.state(again);
    assert_eq!(state, "done", "{message} {message2}");
    assert!(message2.contains("left"), "{message2}");
    let _ = fs::remove_dir_all(&w.root);
}

#[test]
fn a_conversion_waits_for_the_night_window_unless_run_now() {
    let mut w = world("window");
    // A window that is never open now: from an hour after this one, one
    // hour long, in UTC.
    let hour = (koma::accounts::now() / 3600 % 24) as u8;
    let (start, end) = ((hour + 2) % 24, (hour + 3) % 24);
    w.accounts
        .set_setting(settings::WINDOW, &format!("{start},{end},0"))
        .unwrap();
    let op = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "default" }),
    );
    assert_eq!(w.step(), Step::Nothing);
    let (state, message) = w.state(op);
    assert_eq!(state, "queued");
    assert!(
        message.starts_with("waiting for the night window"),
        "{message}"
    );
    assert!(!koma::convert::due(&w.data, &w.catalog));
    // Run now.
    w.accounts.set_control(op, "now").unwrap();
    assert!(koma::convert::due(&w.data, &w.catalog));
    assert_eq!(w.step(), Step::Did);
    assert_eq!(w.state(op).0, "done");
    let _ = fs::remove_dir_all(&w.root);
}

#[test]
fn a_stop_between_pages_goes_on_where_it_was() {
    let mut w = world("stop");
    let op = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "default" }),
    );
    // Stops after the first page is handed out.
    let looks = Cell::new(0);
    let stop = || {
        looks.set(looks.get() + 1);
        looks.get() > 1
    };
    let step = koma::convert::step(&w.lib, &w.data, &mut w.catalog, &stop).unwrap();
    assert_eq!(step, Step::Stopped);
    let (state, message) = w.state(op);
    assert_eq!(state, "queued", "{message}");
    // Nothing changed in the book yet.
    assert_eq!(w.catalog.kept_original(w.book).unwrap(), None);
    assert_eq!(w.step(), Step::Did);
    assert_eq!(w.state(op).0, "done");
    assert_eq!(w.pages()[0].0, "avif");
    let _ = fs::remove_dir_all(&w.root);
}

/// Its originals deleted early (from the trash or the storage page), an
/// optimization can't be undone: Jobs says so instead of offering Undo.
#[test]
fn an_optimization_whose_originals_are_deleted_cannot_be_undone() {
    let mut w = world("freed");
    let op = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "default" }),
    );
    assert_eq!(w.step(), Step::Did);
    assert_eq!(w.state(op).0, "done");
    assert!(!w.catalog.originals_freed(op).unwrap());
    let free = w.queue("free-kept", serde_json::json!({ "op": op }));
    assert_eq!(w.state(free).0, "done");
    assert!(w.catalog.kept_original(w.book).unwrap().is_none());
    assert!(w.catalog.originals_freed(op).unwrap());
    let _ = fs::remove_dir_all(&w.root);
}

/// An optimization undone has nothing kept either, and is not "freed".
#[test]
fn an_undone_optimization_is_not_one_whose_originals_were_deleted() {
    let mut w = world("undone");
    let op = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "default" }),
    );
    assert_eq!(w.step(), Step::Did);
    let undo = w.queue("undo", serde_json::json!({ "op": op }));
    assert_eq!(w.state(undo).0, "done");
    assert!(!w.catalog.originals_freed(op).unwrap());
    let _ = fs::remove_dir_all(&w.root);
}

#[test]
fn a_cancelled_conversion_keeps_the_book_as_it_was() {
    let mut w = world("cancel");
    let original = w.catalog.original(w.book).unwrap();
    let op = w.queue(
        "convert",
        serde_json::json!({ "books": [w.book], "preset": "default" }),
    );
    w.accounts.set_control(op, "cancel").unwrap();
    assert_eq!(w.step(), Step::Did);
    assert_eq!(w.state(op).0, "cancelled");
    assert_eq!(w.step(), Step::Nothing);
    assert_eq!(w.catalog.original(w.book).unwrap(), original);
    let _ = fs::remove_dir_all(&w.root);
}

#[test]
fn a_jpeg_xl_page_is_optimised_to_avif() {
    use koma::convert::{Preset, convert_page};
    use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
    let (w, h) = (300usize, 400usize);
    let rgb: Vec<u8> = (0..w * h)
        .flat_map(|i| [(i % w) as u8, (i / w % 256) as u8, (i * 7 % 251) as u8])
        .collect();
    let mut page = Vec::new();
    zune_jpegxl::JxlSimpleEncoder::new(
        &rgb,
        EncoderOptions::new(w, h, ColorSpace::RGB, BitDepth::Eight),
    )
    .encode(&mut page)
    .unwrap();
    let limits = koma::variants::Limits::default();
    let (avif, ext) = convert_page(&page, "jxl", Preset::Default, &limits)
        .unwrap()
        .expect("smaller as AVIF");
    assert_eq!(ext, "avif");
    assert!(avif.len() < page.len());
    let back = koma::variants::decode(&avif, &limits).unwrap();
    assert_eq!((back.width, back.height), (300, 400));
    // Lossless WebP leaves a JPEG XL page as it is.
    assert!(
        convert_page(&page, "jxl", Preset::Lossless, &limits)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_book_with_nothing_to_take_off_is_not_offered_again_while_its_file_stays() {
    // A book whose one page is AVIF already: Default leaves every page.
    let root = temp_root("nothing");
    let data = root.join("data");
    let lib = data.join("library");
    let px: Vec<u8> = (0..64 * 96 * 3).map(|i| (i % 253) as u8).collect();
    let avif = koma_avif::encode(&px, 64, 96, false, 80, 10).unwrap();
    let mut z = ZipWriter::new();
    z.add("001.avif", &avif, Compression::Stored);
    fs::create_dir_all(lib.join("manga/Moonforge")).unwrap();
    fs::write(lib.join("manga/Moonforge/Moonforge v01.cbz"), z.finish()).unwrap();
    let mut catalog = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut catalog).unwrap();
    let book = catalog.books(catalog.series().unwrap()[0].id).unwrap()[0].id;
    let accounts = Accounts::open(&data.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap().id;
    assert_eq!(catalog.convert_blocker(book).unwrap(), None);

    let payload = serde_json::json!({ "books": [book], "preset": "default" });
    let op = accounts
        .queue_op(admin, "mirelle", "convert", &payload.to_string(), "convert")
        .unwrap();
    assert!(koma::organise::run(&lib, &data, &mut catalog));
    assert_eq!(
        koma::convert::step(&lib, &data, &mut catalog, &|| false).unwrap(),
        Step::Did
    );
    let s = catalog.op_state(op).unwrap().unwrap();
    assert_eq!(s.state, "done", "{}", s.message);

    // Optimized as far as it goes: left out of Optimize from now on.
    let why = catalog.convert_blocker(book).unwrap();
    assert_eq!(why, Some(koma::convert::NOTHING_SMALLER));
    assert!(koma::convert::optimized(why));

    // Its file changed (another one put in its place): offered again.
    drop(catalog);
    rusqlite::Connection::open(data.join("koma.db"))
        .unwrap()
        .execute(
            "UPDATE books SET original = zeroblob(32) WHERE id = ?1",
            [book],
        )
        .unwrap();
    let catalog = Catalog::open(&data.join("koma.db")).unwrap();
    assert_eq!(catalog.convert_blocker(book).unwrap(), None);
    let _ = fs::remove_dir_all(&root);
}
