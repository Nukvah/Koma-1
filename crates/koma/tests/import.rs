//! Importing a folder once (M9, wave 2b′): planned as a dry run, carried out
//! by the worker as one journaled change, hard links where the folder is on
//! the library's mount, the folder only read, and undone to the trash.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use koma::accounts::{Accounts, Role};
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
    let source = data.join("import");
    cbz(&source.join("manga/Starfall/Starfall v01.cbz"), 1);
    cbz(&source.join("manga/Starfall/Starfall v02.cbz"), 2);
    cbz(&source.join("manga/Starfall/Starfall v03.cbz"), 33);
    cbz(&source.join("manga/Moonforge/Moonforge v01.cbz"), 4);
    let set = source.join("cosplay/Mirelle/Moon Maid");
    fs::create_dir_all(&set).unwrap();
    fs::write(set.join("01.png"), png::page(60, 90, 5)).unwrap();
    fs::write(set.join("02.png"), png::page(60, 90, 6)).unwrap();
    let source_before = files(&source);

    // The dry run.
    let plan = import::plan(&source, &library).unwrap();
    let states: Vec<(&str, &State)> = plan
        .books
        .iter()
        .map(|b| (b.rel.as_str(), &b.state))
        .collect();
    assert_eq!(
        states,
        [
            ("cosplay/Mirelle/Moon Maid", &State::New),
            ("manga/Moonforge/Moonforge v01.cbz", &State::New),
            (
                "manga/Starfall/Starfall v01.cbz",
                &State::Already("Starfall v01.cbz".into())
            ),
            ("manga/Starfall/Starfall v02.cbz", &State::New),
            ("manga/Starfall/Starfall v03.cbz", &State::Clash),
        ]
    );
    assert!(plan.books[0].photos && plan.books[0].files.len() == 2);
    assert_eq!(plan.links, Ok(()));
    assert_eq!(plan.copy_bytes(), 0);
    assert_eq!(plan.new_books().count(), 4);
    // Planning changes nothing.
    assert_eq!(files(&source), source_before);
    assert_eq!(files(&library).len(), 2);

    // Applied: queued as the admin's change, carried out by the worker.
    let mut catalog = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&library, &data, &mut catalog).unwrap();
    let accounts = Accounts::open(&data.join("accounts.db")).unwrap();
    let admin = accounts.create("mirelle", Role::Admin, None).unwrap();
    let payload = serde_json::json!({ "source": source.to_string_lossy() }).to_string();
    let op = accounts
        .queue_op(admin.id, "mirelle", "import", &payload, "import of import")
        .unwrap();
    assert!(koma::organise::run(&library, &data, &mut catalog));
    let state = catalog.op_state(op).unwrap().unwrap();
    assert_eq!(state.state, "done", "{}", state.message);
    assert!(
        state
            .message
            .starts_with("4 added, 1 already in the library"),
        "{}",
        state.message
    );

    assert_eq!(
        present_books(&catalog),
        [
            "cosplay/Mirelle/Moon Maid",
            "manga/Moonforge/Moonforge v01.cbz",
            "manga/Starfall/Starfall v01.cbz",
            "manga/Starfall/Starfall v02.cbz",
            "manga/Starfall/Starfall v03 (2).cbz",
            "manga/Starfall/Starfall v03.cbz",
        ]
    );
    // Hard links: the library's file is the folder's, no second copy.
    let ino = |p: &Path| fs::metadata(p).unwrap().ino();
    for (from, at) in [
        (
            "manga/Starfall/Starfall v02.cbz",
            "manga/Starfall/Starfall v02.cbz",
        ),
        (
            "manga/Starfall/Starfall v03.cbz",
            "manga/Starfall/Starfall v03 (2).cbz",
        ),
        (
            "cosplay/Mirelle/Moon Maid/01.png",
            "cosplay/Mirelle/Moon Maid/01.png",
        ),
    ] {
        assert_eq!(ino(&source.join(from)), ino(&library.join(at)), "{at}");
    }
    // The folder is as it was.
    assert_eq!(files(&source), source_before);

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
    assert_eq!(catalog.trash_items().unwrap().len(), 4);
    assert_eq!(files(&source), source_before);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_library_is_not_imported_into_itself() {
    let root = temp_root("itself");
    let library = root.join("data/library");
    cbz(&library.join("manga/Starfall/Starfall v01.cbz"), 1);
    for folder in [library.clone(), library.join("manga"), root.join("data")] {
        let e = import::plan(&folder, &library).unwrap_err();
        assert!(e.contains("import a folder outside it"), "{e}");
    }
    assert!(import::plan(&root.join("missing"), &library).is_err());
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
