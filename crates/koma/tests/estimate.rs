//! Estimates for Convert pages (M9, wave 4a): sample pages spread over the
//! books, converted by the worker when a page asks, scaled to the books.

use std::fs;
use std::path::{Path, PathBuf};

use koma::accounts::{Accounts, Role};
use koma::catalog::Catalog;
use koma::convert::Preset;
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-estimate-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data/library")).unwrap();
    root
}

fn cbz(path: &Path, seed: u32, pages: u32) {
    let mut z = ZipWriter::new();
    for p in 0..pages {
        z.add(
            &format!("{p:03}.png"),
            &png::page(120, 170, seed * 10 + p),
            Compression::Stored,
        );
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

#[test]
fn samples_asked_for_are_converted_and_scaled_to_the_books() {
    let root = temp_root("scale");
    let data = root.join("data");
    let lib = data.join("library");
    for v in 1..=3 {
        cbz(
            &lib.join(format!("Manga/Starfall/Starfall v0{v}.cbz")),
            v,
            4,
        );
    }
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut c).unwrap();
    let books: Vec<(i64, u64)> = {
        let s = &c.series().unwrap()[0];
        c.books(s.id)
            .unwrap()
            .iter()
            .map(|b| (b.id, b.size))
            .collect()
    };
    let ids: Vec<i64> = books.iter().map(|b| b.0).collect();
    let samples = koma::estimate::samples(&c, &ids, Preset::Lossless).unwrap();
    // 12 pages in all: every one is a sample, each once.
    assert_eq!(samples.len(), 12);
    let mut hashes: Vec<_> = samples.iter().map(|s| s.hash).collect();
    hashes.dedup();
    assert_eq!(hashes.len(), 12);
    // The same books, the same samples.
    assert_eq!(
        koma::estimate::samples(&c, &ids, Preset::Lossless).unwrap(),
        samples
    );

    let e = koma::estimate::estimate(&c, &books, Preset::Lossless, &samples).unwrap();
    assert_eq!((e.books, e.pages, e.done, e.after), (3, 12, 0, None));

    // Nothing asked: the worker does nothing.
    assert!(!koma::estimate::run(&lib, &data, &c));
    let accounts = Accounts::open(&data.join("accounts.db")).unwrap();
    accounts.create("mirelle", Role::Admin, None).unwrap();
    let asked: Vec<_> = samples.iter().map(|s| (s.hash, Preset::Lossless)).collect();
    // Asked by a page that has since been left: the lease has run out, and
    // the worker converts nothing for it.
    let stale: Vec<_> = asked
        .iter()
        .map(|(h, p)| [h.to_hex().to_string(), p.as_str().to_owned()])
        .collect();
    accounts
        .set_setting(
            koma::estimate::ASKED,
            &serde_json::json!({ "at": koma::accounts::now() - 60, "pages": stale }).to_string(),
        )
        .unwrap();
    assert!(
        !koma::estimate::run(&lib, &data, &c),
        "a left page's ask runs out"
    );
    koma::estimate::ask(&accounts, &asked).unwrap();
    // A few at a time, each look of the worker; then none left.
    let mut looks = 0;
    while koma::estimate::run(&lib, &data, &c) {
        looks += 1;
        assert!(looks <= 12, "converted again");
    }
    assert!(looks >= 1);
    // Done: not asked again.
    assert!(!koma::estimate::run(&lib, &data, &c));

    let e = koma::estimate::estimate(&c, &books, Preset::Lossless, &samples).unwrap();
    assert_eq!(e.done, 12);
    let after = e.after.unwrap();
    assert!(after < e.before, "{after} < {}", e.before);
    // The converted samples are kept as blobs, for the compare.
    let blobs = koma::blobs::BlobStore::new(&data);
    let d = c
        .sample_done(&samples[0].hash, Preset::Lossless)
        .unwrap()
        .unwrap();
    let (h, f) = d.after.unwrap();
    assert_eq!(f, "webp");
    assert!(blobs.path(&h, &f).is_file());
    assert!(c.is_sample(&h, &f).unwrap());
    // Freed after a day; kept until then by the blob store's sweep.
    koma::blobs::free_unused(&data, &c);
    assert!(blobs.path(&h, &f).is_file());
    c.expire_samples(koma::accounts::now() + 1).unwrap();
    koma::blobs::free_unused(&data, &c);
    assert!(!blobs.path(&h, &f).exists());
    let _ = fs::remove_dir_all(&root);
}
