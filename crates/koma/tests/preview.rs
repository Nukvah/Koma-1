//! Convert pages' numbers and preview: books and pages weighed in bits per
//! pixel from the catalogue, and the part of a page in view encoded by the
//! worker when a page asks, while the ask stands.

use std::fs;
use std::path::{Path, PathBuf};

use koma::accounts::{Accounts, Role};
use koma::catalog::Catalog;
use koma::convert::Preset;
use koma::preview::{Part, ask, run};
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-preview-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data/library")).unwrap();
    root
}

fn cbz(path: &Path, seed: u32, pages: u32) {
    let mut z = ZipWriter::new();
    for p in 0..pages {
        z.add(
            &format!("{p:03}.png"),
            &png::page(500, 600, seed * 10 + p),
            Compression::Stored,
        );
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

#[test]
fn books_are_weighed_and_the_part_asked_for_is_encoded_while_the_ask_stands() {
    let root = temp_root("part");
    let data = root.join("data");
    let lib = data.join("library");
    for v in 1..=2 {
        cbz(
            &lib.join(format!("Manga/Starfall/Starfall v0{v}.cbz")),
            v,
            3,
        );
    }
    // A page too small to preview (a logo): weighed, not shown.
    let mut z = ZipWriter::new();
    z.add("000.png", &png::page(40, 30, 1), Compression::Stored);
    fs::write(lib.join("Manga/Starfall/Starfall v03.cbz"), z.finish()).unwrap();
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    let ids: Vec<i64> = {
        let s = &c.series().unwrap()[0];
        c.books(s.id).unwrap().iter().map(|b| b.id).collect()
    };

    // Weighed from the catalogue: every page's bytes over its pixels.
    let weights = c.book_weights(&ids).unwrap();
    assert_eq!(weights.len(), 3);
    let small = ids[2];
    assert_eq!(c.heaviest_pages(&[small], Preset::Default, 4).unwrap(), []);
    let ids = &ids[..2];
    let weights: Vec<_> = weights.into_iter().filter(|w| w.id != small).collect();
    for w in &weights {
        assert_eq!((w.pages, w.pixels), (3, 3 * 500 * 600));
        assert!(w.bpp() > 0.0);
    }
    let (pages, bytes, pixels) = c.preset_pages(ids, Preset::Lossless).unwrap();
    assert_eq!((pages, pixels), (6, 6 * 500 * 600));
    assert_eq!(bytes, weights.iter().map(|w| w.bytes).sum::<u64>());
    // The heaviest for their pixels first.
    let heavy = c.heaviest_pages(ids, Preset::Default, 4).unwrap();
    assert_eq!(heavy.len(), 4);
    assert!(heavy.windows(2).all(|w| w[0].bpp() >= w[1].bpp()));

    let page = &heavy[0];
    let part = Part {
        hash: page.hash,
        preset: Preset::Default,
        x: 10,
        y: 20,
        w: 64,
        h: 48,
    };
    // Nothing asked: the worker does nothing.
    assert!(!run(&lib, &data, &c));
    let accounts = Accounts::open(&data.join("accounts.db")).unwrap();
    accounts.create("mirelle", Role::Admin, None).unwrap();
    // Asked by a page since left: the lease has run out.
    accounts
        .set_setting(
            koma::preview::ASKED,
            &serde_json::json!({
                "at": koma::accounts::now() - 60,
                "parts": [[page.hash.to_hex().as_str(), "default", 10, 20, 64, 48]],
            })
            .to_string(),
        )
        .unwrap();
    assert!(!run(&lib, &data, &c), "a left page's ask runs out");
    assert_eq!(c.preview_made(&part).unwrap(), None);

    ask(&accounts, part).unwrap();
    assert!(run(&lib, &data, &c));
    let made = c.preview_made(&part).unwrap().unwrap();
    assert_eq!(made.format.as_deref(), Some("avif"));
    let (bytes, format) = c.preview_bytes(&part).unwrap().unwrap();
    assert_eq!((format.as_str(), bytes.len() as u64), ("avif", made.length));
    // The part itself: its size, gray as the page is.
    let back = koma::variants::decode(&bytes, &koma::variants::Limits::default()).unwrap();
    assert_eq!((back.width, back.height, back.gray), (64, 48, true));
    // Made: not made again.
    assert!(!run(&lib, &data, &c));

    // Lossless leaves a page that is not PNG or BMP; these are PNG.
    let lossless = Part {
        preset: Preset::Lossless,
        ..part
    };
    ask(&accounts, lossless).unwrap();
    assert!(run(&lib, &data, &c));
    let made = c.preview_made(&lossless).unwrap().unwrap();
    assert_eq!(made.format.as_deref(), Some("webp"));
    let _ = fs::remove_dir_all(&root);
}

/// An animated WebP's header (`VP8X` with its animation flag, `ANIM`) and a
/// frame's worth of bytes: `w` by `h`, `len` bytes or so.
fn animated_webp(w: u32, h: u32, len: usize) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    body.extend_from_slice(b"VP8X");
    body.extend_from_slice(&10u32.to_le_bytes());
    body.extend_from_slice(&[0x02, 0, 0, 0]);
    body.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
    body.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
    body.extend_from_slice(b"ANIM");
    body.extend_from_slice(&6u32.to_le_bytes());
    body.extend_from_slice(&[0; 6]);
    body.extend_from_slice(b"ANMF");
    body.extend_from_slice(&(len as u32).to_le_bytes());
    body.extend((0..len).map(|i| (i * 7 % 251) as u8));
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

#[test]
fn animated_pages_are_left_out_of_bits_per_pixel_and_left_as_they_are() {
    let root = temp_root("motion");
    let data = root.join("data");
    let lib = data.join("library");
    let moving = animated_webp(800, 600, 1_500_000);
    let mut z = ZipWriter::new();
    z.add("000.png", &png::page(500, 600, 3), Compression::Stored);
    z.add("001.webp", &moving, Compression::Stored);
    fs::create_dir_all(lib.join("Manga/Moonforge")).unwrap();
    fs::write(lib.join("Manga/Moonforge/Moonforge v01.cbz"), z.finish()).unwrap();
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    let ids: Vec<i64> = {
        let s = &c.series().unwrap()[0];
        c.books(s.id).unwrap().iter().map(|b| b.id).collect()
    };

    // Not known yet: it weighs, the heaviest by far.
    let heavy = c.heaviest_pages(&ids, Preset::Default, 4).unwrap();
    assert_eq!(heavy[0].format, "webp");
    assert_eq!(c.moving_pages(&ids).unwrap(), (0, 0));

    // The worker reads it once (the PNG too: it could be an APNG).
    assert!(koma::motion::run(&lib, &data, &c));
    assert!(c.motion_unknown(10).unwrap().is_empty());
    assert_eq!(c.moving_pages(&ids).unwrap(), (1, moving.len() as u64));
    let heavy = c.heaviest_pages(&ids, Preset::Default, 4).unwrap();
    assert_eq!(heavy.len(), 1);
    assert_eq!(heavy[0].format, "png");
    let w = &c.book_weights(&ids).unwrap()[0];
    assert_eq!((w.pages, w.pixels), (1, 500 * 600));
    let (pages, _, pixels) = c.preset_pages(&ids, Preset::Default).unwrap();
    assert_eq!((pages, pixels), (1, 500 * 600));

    // Converted, it would keep one frame: it stays as it is.
    let limits = koma::variants::Limits::default();
    assert!(
        koma::convert::convert_page(&moving, "webp", Preset::Default, &limits)
            .unwrap()
            .is_none()
    );
    let _ = fs::remove_dir_all(&root);
}
