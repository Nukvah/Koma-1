//! CBR (M11, wave 2): RAR books of every version Koma-1 reads, solid or
//! not, decoded once in the sandbox into the blob store; a broken one fails
//! alone, and says why.

use std::fs;
use std::path::PathBuf;

use koma::blobs::BlobStore;
use koma::catalog::Catalog;
use koma_fixtures::png;
use koma_fixtures::rar;

fn root(name: &str) -> PathBuf {
    let r = std::env::temp_dir().join(format!("koma-cbr-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&r);
    fs::create_dir_all(r.join("data")).unwrap();
    r
}

#[test]
fn cbrs_are_read_once_in_the_sandbox() {
    let r = root("read");
    let lib = r.join("library/manga/Starfall");
    fs::create_dir_all(&lib).unwrap();
    let pages: Vec<Vec<u8>> = (1..=3).map(|n| png::page(30, 45, n)).collect();
    let mut books = Vec::new();
    for (i, version) in rar::VERSIONS.iter().enumerate() {
        for solid in [false, true] {
            let name = format!("Starfall v{:02}.cbr", books.len() + 1);
            // Out of order inside, and in a folder: read in natural order.
            let bytes = rar::write(
                &[
                    ("Starfall/10.png", &pages[2]),
                    ("Starfall/2.png", &pages[1]),
                    ("Starfall/1.png", &pages[0]),
                    (
                        "ComicInfo.xml",
                        b"<ComicInfo><Title>Night Market</Title></ComicInfo>",
                    ),
                    ("readme.txt", b"not a page"),
                ],
                *version,
                solid,
            );
            fs::write(lib.join(&name), bytes).unwrap();
            books.push((name, i));
        }
    }
    // Cut off, and not a RAR at all.
    let whole = fs::read(lib.join("Starfall v01.cbr")).unwrap();
    fs::write(lib.join("Starfall v90.cbr"), &whole[..whole.len() - 40]).unwrap();
    fs::write(
        lib.join("Starfall v91.cbr"),
        b"Rar!\x1a\x07\x01\x00 nothing else",
    )
    .unwrap();

    let data = r.join("data");
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    let report = koma::scan::scan(&r.join("library"), &data, &mut c).unwrap();
    assert_eq!(
        (report.indexed, report.failed),
        (books.len(), 2),
        "{report:?} {:?}",
        c.errors()
    );

    let blobs = BlobStore::new(&data);
    let all = c
        .series()
        .unwrap()
        .into_iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .collect::<Vec<_>>();
    for (name, _) in &books {
        let b = all
            .iter()
            .find(|b| b.path.ends_with(name.as_str()))
            .unwrap_or_else(|| panic!("{name} not indexed"));
        let got: Vec<Vec<u8>> = c
            .pages(b.id)
            .unwrap()
            .iter()
            .map(|p| fs::read(blobs.path(&p.hash, &p.format)).unwrap())
            .collect();
        assert_eq!(got, pages, "{name}");
        assert_eq!(
            c.details(&b.path).unwrap().map(|d| d.title),
            Some("Night Market".to_owned()),
            "{name}: its ComicInfo"
        );
    }
    let errors = c.errors().unwrap();
    assert_eq!(errors.len(), 2, "{errors:?}");
    let _ = fs::remove_dir_all(&r);
}
