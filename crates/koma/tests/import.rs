//! Importing a folder once (M9, waves 2b′ and 2d): planned as a dry run,
//! carried out by the worker as one journaled change, the books' bytes
//! hard-linked into the blob store where the folder is on the data mount,
//! their places catalogue rows, the folder only read, and undone to the
//! trash.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use koma::accounts::{Accounts, Role};
use koma::blobs::BlobStore;
use koma::catalog::Catalog;
use koma::import::{self, State};
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-import-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// A one-page CBZ, its page different for every `seed`.
fn cbz(path: &Path, seed: u32) {
    let mut z = ZipWriter::new();
    z.add("001.png", &png::page(40, 60, seed), Compression::Stored);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// Every file under `dir`, relative to it.
fn files(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().into_owned());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn present_books(c: &Catalog) -> Vec<String> {
    let mut out: Vec<String> = c
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .map(|b| b.path)
        .collect();
    out.sort();
    out
}

#[test]
fn a_folder_is_planned_imported_by_hard_links_and_undone() {
    let root = temp_root("all");
    let data = root.join("data");
    let library = data.join("library");
    // In the library already: v01, and a v03 that differs from the folder's.
    cbz(&library.join("manga/Starfall/Starfall v01.cbz"), 1);
    cbz(&library.join("manga/Starfall/Starfall v03.cbz"), 3);
    // The folder, on the same mount (a hard link works).
    // Imported into the library "manga": its layout inside it.
    let source = data.join("import");
    cbz(&source.join("Starfall/Starfall v01.cbz"), 1);
    cbz(&source.join("Starfall/Starfall v02.cbz"), 2);
    cbz(&source.join("Starfall/Starfall v03.cbz"), 33);
    cbz(&source.join("Moonforge/Moonforge v01.cbz"), 4);
    cbz(&source.join("Lone Comet.cbz"), 7);
    let set = source.join("Mirelle/Moon Maid");
    fs::create_dir_all(&set).unwrap();
    fs::write(set.join("01.png"), png::page(60, 90, 5)).unwrap();
    fs::write(set.join("02.png"), png::page(60, 90, 6)).unwrap();
    let source_before = files(&source);

    // The library as taken in.
    let mut catalog = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&library, &data, &mut catalog).unwrap();

    // The dry run.
    let plan = import::plan(&source, &library, &catalog, "manga").unwrap();
    let states: Vec<(&str, &str, &State)> = plan
        .books
        .iter()
        .map(|b| (b.rel.as_str(), b.at.as_str(), &b.state))
        .collect();
    assert_eq!(
        states,
        [
            // Loose at the top: a series folder of its own.
            (
                "Lone Comet.cbz",
                "manga/Lone Comet/Lone Comet.cbz",
                &State::New
            ),
            ("Mirelle/Moon Maid", "manga/Mirelle/Moon Maid", &State::New),
            (
                "Moonforge/Moonforge v01.cbz",
                "manga/Moonforge/Moonforge v01.cbz",
                &State::New
            ),
            (
                "Starfall/Starfall v01.cbz",
                "manga/Starfall/Starfall v01.cbz",
                &State::Already("Starfall v01.cbz".into())
            ),
            (
                "Starfall/Starfall v02.cbz",
                "manga/Starfall/Starfall v02.cbz",
                &State::New
            ),
            (
                "Starfall/Starfall v03.cbz",
                "manga/Starfall/Starfall v03.cbz",
                &State::Clash
            ),
        ]
    );
    assert!(plan.books[1].photos && plan.books[1].files.len() == 2);
    assert_eq!(plan.links, Ok(()));
    // Hard links: the archives take no more space; the photo folder is
    // packed into one new archive, its size again.
    assert_eq!(plan.copy_bytes(), plan.books[1].size);
    assert_eq!(plan.pack_bytes(), plan.books[1].size);
    assert_eq!(plan.new_books().count(), 5);
    // Planning changes nothing.
    assert_eq!(files(&source), source_before);
    assert_eq!(files(&library).len(), 2);

    // Applied: queued as the admin's change, carried out by the worker.
    let accounts = Accounts::open(&data.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap();
    let payload =
        serde_json::json!({ "source": source.to_string_lossy(), "into": "manga" }).to_string();
    let op = accounts
        .queue_op(admin.id, "mirelle", "import", &payload, "import of import")
        .unwrap();
    assert!(koma::organise::run(&library, &data, &mut catalog));
    let state = catalog.op_state(op).unwrap().unwrap();
    assert_eq!(state.state, "done", "{}", state.message);
    assert!(
        state
            .message
            .starts_with("5 added, 1 already in the library"),
        "{}",
        state.message
    );

    assert_eq!(
        present_books(&catalog),
        [
            "manga/Lone Comet/Lone Comet.cbz",
            "manga/Mirelle/Moon Maid.cbz",
            "manga/Moonforge/Moonforge v01.cbz",
            "manga/Starfall/Starfall v01.cbz",
            "manga/Starfall/Starfall v02.cbz",
            "manga/Starfall/Starfall v03 (2).cbz",
            "manga/Starfall/Starfall v03.cbz",
        ]
    );
    // Hard links: the blob store's file is the folder's, no second copy;
    // nothing is put in the library folder.
    let ino = |p: &Path| fs::metadata(p).unwrap().ino();
    let blobs = BlobStore::new(&data);
    let id = |path: &str| {
        catalog
            .series()
            .unwrap()
            .iter()
            .flat_map(|s| catalog.books(s.id).unwrap())
            .find(|b| b.path == path)
            .unwrap()
            .id
    };
    for (from, at) in [
        (
            "Starfall/Starfall v02.cbz",
            "manga/Starfall/Starfall v02.cbz",
        ),
        (
            "Starfall/Starfall v03.cbz",
            "manga/Starfall/Starfall v03 (2).cbz",
        ),
    ] {
        let (hash, ext) = catalog.original(id(at)).unwrap().expect(at);
        assert_eq!(
            ino(&source.join(from)),
            ino(&blobs.path(&hash, &ext)),
            "{at}"
        );
    }
    // The photo folder, packed into one stored CBZ (one file per book):
    // its pages read from inside it, its loose images freed.
    let set = id("manga/Mirelle/Moon Maid.cbz");
    let (hash, ext) = catalog.original(set).unwrap().unwrap();
    assert_eq!(ext, "cbz");
    let packed = fs::read(blobs.path(&hash, &ext)).unwrap();
    for page in catalog.pages(set).unwrap() {
        let at = page.offset.expect("in the archive") as usize;
        let bytes = &packed[at..at + page.length as usize];
        assert_eq!(blake3::hash(bytes), page.hash);
        assert_eq!(page.file, None);
        assert!(!blobs.path(&page.hash, &page.format).exists(), "freed");
    }
    assert_eq!(
        fs::read(source.join("Mirelle/Moon Maid/01.png")).unwrap(),
        &packed[catalog.pages(set).unwrap()[0].offset.unwrap() as usize..][..fs::metadata(
            source.join("Mirelle/Moon Maid/01.png")
        )
        .unwrap()
        .len()
            as usize]
    );
    assert_eq!(files(&library).len(), 2);
    // The folder is as it was, and can go: the books are read from the
    // blob store.
    assert_eq!(files(&source), source_before);
    fs::remove_dir_all(&source).unwrap();
    let v02 = id("manga/Starfall/Starfall v02.cbz");
    let (hash, ext) = catalog.original(v02).unwrap().unwrap();
    assert!(blobs.path(&hash, &ext).is_file());
    let source_before = Vec::<String>::new();
    fs::create_dir_all(&source).unwrap();

    // Undone: the books it brought go to the trash; the folder stays.
    let undo = accounts
        .queue_op(
            admin.id,
            "mirelle",
            "undo",
            &serde_json::json!({ "op": op }).to_string(),
            "undo the import",
        )
        .unwrap();
    assert!(koma::organise::run(&library, &data, &mut catalog));
    let state = catalog.op_state(undo).unwrap().unwrap();
    assert_eq!(state.state, "done", "{}", state.message);
    assert_eq!(
        present_books(&catalog),
        [
            "manga/Starfall/Starfall v01.cbz",
            "manga/Starfall/Starfall v03.cbz"
        ]
    );
    assert_eq!(catalog.trash_items().unwrap().len(), 5);
    // Into a library there is not: refused, nothing added.
    let payload =
        serde_json::json!({ "source": source.to_string_lossy(), "into": "nowhere" }).to_string();
    let op = accounts
        .queue_op(admin.id, "mirelle", "import", &payload, "import of import")
        .unwrap();
    assert!(koma::organise::run(&library, &data, &mut catalog));
    let state = catalog.op_state(op).unwrap().unwrap();
    assert_eq!(state.state, "failed");
    assert!(
        state.message.contains("no library nowhere"),
        "{}",
        state.message
    );
    assert_eq!(files(&source), source_before);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_library_is_not_imported_into_itself() {
    let root = temp_root("itself");
    let library = root.join("data/library");
    cbz(&library.join("manga/Starfall/Starfall v01.cbz"), 1);
    let catalog = Catalog::open(&root.join("data/koma.db")).unwrap();
    for folder in [library.clone(), library.join("manga"), root.join("data")] {
        let e = import::plan(&folder, &library, &catalog, "manga").unwrap_err();
        assert!(e.contains("import a folder outside it"), "{e}");
    }
    assert!(import::plan(&root.join("missing"), &library, &catalog, "manga").is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_copy_is_whole_or_not_there() {
    let root = temp_root("copy");
    fs::write(root.join("a.cbz"), b"the bytes").unwrap();
    import::copy(&root.join("a.cbz"), &root.join("b.cbz")).unwrap();
    assert_eq!(fs::read(root.join("b.cbz")).unwrap(), b"the bytes");
    assert_ne!(
        fs::metadata(root.join("a.cbz")).unwrap().ino(),
        fs::metadata(root.join("b.cbz")).unwrap().ino()
    );
    // A source that cannot be read leaves nothing behind.
    assert!(import::copy(&root.join("missing.cbz"), &root.join("c.cbz")).is_err());
    assert_eq!(files(&root), ["a.cbz", "b.cbz"]);
    let _ = fs::remove_dir_all(&root);
}
