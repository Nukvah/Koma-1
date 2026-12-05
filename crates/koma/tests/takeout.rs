//! Takeouts (M9, wave 2e-2): a library taken out as plain files in ZIP
//! chunks made while they are downloaded: each book as it is, its details
//! beside it, a manifest with the taker's progress; resumable; only the
//! taker's; and its books' bytes kept for its 7 days, even if erased.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use koma::accounts::Accounts;
use koma::archive::zip;
use koma::catalog::Catalog;
use koma::cli::Paths;
use koma::serve::{AppState, serve};
use koma_fixtures::zip::{Compression, ZipWriter};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

struct Response {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn request(
    addr: SocketAddr,
    who: &str,
    method: &str,
    path: &str,
    extra: &str,
    body: &str,
) -> Response {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: koma.local:8080\r\nRemote-User: {who}\r\n\
         Origin: http://koma.local:8080\r\n{extra}Content-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = String::from_utf8(raw[..split].to_vec()).unwrap();
    Response {
        status: headers[9..12].parse().unwrap(),
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

fn cbz(path: &Path, seed: u32) {
    let mut z = ZipWriter::new();
    z.add(
        "001.png",
        &koma_fixtures::png::page(40, 60, seed),
        Compression::Stored,
    );
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-takeout-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    root
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_library_is_taken_out_in_chunks_made_while_downloaded() {
    let root = temp_root("all");
    let paths = Paths {
        library: root.join("data/library"),
        data: root.join("data"),
    };
    cbz(&paths.library.join("manga/Starfall/Starfall v01.cbz"), 1);
    cbz(&paths.library.join("manga/Starfall/Starfall v02.cbz"), 2);
    cbz(&paths.library.join("manga/Moonforge/Moonforge v01.cbz"), 3);
    let db = paths.data.join("koma.db");
    let accounts = Accounts::open(&paths.data.join("accounts.db")).unwrap();
    let admin = accounts
        .create("mirelle", koma::accounts::Role::Admin, None)
        .unwrap();
    accounts
        .create("bram", koma::accounts::Role::User, None)
        .unwrap();
    let v01 = {
        let mut c = Catalog::open(&db).unwrap();
        koma::scan::scan(&paths.library, &paths.data, &mut c).unwrap();
        koma::libraries::ensure(&paths.data, &c);
        c.series()
            .unwrap()
            .iter()
            .flat_map(|s| c.books(s.id).unwrap())
            .find(|b| b.path.ends_with("Starfall v01.cbz"))
            .unwrap()
            .id
    };
    // The admin read to page 2 of v01.
    accounts
        .keep(admin.id, &[(format!("pos:{v01}"), "2".into())], false)
        .unwrap();
    let stop_worker = Arc::new(AtomicBool::new(false));
    let worker = {
        let (paths, stop) = (paths.clone(), Arc::clone(&stop_worker));
        std::thread::spawn(move || {
            let mut c = Catalog::open(&paths.data.join("koma.db")).unwrap();
            while !stop.load(Ordering::Relaxed) {
                koma::organise::run(&paths.library, &paths.data, &mut c);
                std::thread::sleep(Duration::from_millis(30));
            }
        })
    };
    let state = AppState::with_auth(
        &paths,
        koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.0/8")).unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(listener, state, async {
        let _ = stopped.await;
    }));
    let p2 = paths.clone();
    tokio::task::spawn_blocking(move || {
        let lib = &p2.library;
        let get = |who: &str, path: &str| request(addr, who, "GET", path, "", "");
        let post = |who: &str, path: &str, body: &str| request(addr, who, "POST", path, "", body);
        let page = get("mirelle", "/takeout").text();
        assert!(
            page.contains("<h1>Takeout</h1>") && page.contains("value=\"manga\""),
            "{page}"
        );
        // bram, a user, has no library of their own: nothing to take out,
        // and not the shared one.
        assert!(
            get("bram", "/takeout")
                .text()
                .contains("nothing for you to take out")
        );
        assert_eq!(post("bram", "/takeout", "l=manga").status, 400);

        let r = post("mirelle", "/takeout", "l=manga");
        assert_eq!(r.status, 303, "{}", r.text());
        let page = get("mirelle", "/takeout").text();
        assert!(
            page.contains("Manga in 1 part") && page.contains("Part 1 of 1"),
            "{page}"
        );
        let link = "/takeout/1/1";
        assert!(page.contains(link));

        // The chunk: a stored ZIP of the library's tree.
        let r = get("mirelle", link);
        assert_eq!(r.status, 200);
        assert_eq!(r.header("accept-ranges"), Some("bytes"));
        let whole = r.body.clone();
        let entries = zip::read_index(&whole, whole.len() as u64, &zip::Limits::default()).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Manga/Moonforge/Moonforge v01.cbz",
                "Manga/Moonforge/Moonforge v01.metadata.json",
                "Manga/Starfall/Starfall v01.cbz",
                "Manga/Starfall/Starfall v01.metadata.json",
                "Manga/Starfall/Starfall v02.cbz",
                "Manga/Starfall/Starfall v02.metadata.json",
                "koma-takeout.json",
            ]
        );
        let data = |name: &str| {
            let e = entries.iter().find(|e| e.name == name).unwrap();
            assert_eq!(e.method, zip::Method::Stored);
            let d = whole[e.data_range().start as usize..e.data_range().end as usize].to_vec();
            assert_eq!(e.crc32, koma::archive::crc32::checksum(&d), "{name}");
            d
        };
        // Each book as it is.
        assert_eq!(
            data("Manga/Starfall/Starfall v01.cbz"),
            fs::read(lib.join("manga/Starfall/Starfall v01.cbz")).unwrap()
        );
        let meta: serde_json::Value =
            serde_json::from_slice(&data("Manga/Starfall/Starfall v02.metadata.json")).unwrap();
        assert_eq!(meta["series"], "Starfall");
        // The manifest: every book, its chunk and hash, and the progress.
        let manifest: serde_json::Value =
            serde_json::from_slice(&data("koma-takeout.json")).unwrap();
        assert_eq!(manifest["chunks"], 1);
        assert_eq!(manifest["books"].as_array().unwrap().len(), 3);
        let first = &manifest["books"][1];
        assert_eq!(first["path"], "Manga/Starfall/Starfall v01.cbz");
        assert_eq!(
            first["blake3"],
            blake3::hash(&fs::read(lib.join("manga/Starfall/Starfall v01.cbz")).unwrap())
                .to_hex()
                .to_string()
        );
        assert_eq!(
            manifest["progress"]["Manga/Starfall/Starfall v01.cbz"]["pos"],
            "2"
        );

        // Resumed from anywhere.
        let cut = whole.len() / 2;
        let r = request(
            addr,
            "mirelle",
            "GET",
            link,
            &format!("Range: bytes={cut}-\r\n"),
            "",
        );
        assert_eq!(r.status, 206);
        assert_eq!(r.body, whole[cut..]);
        // Only the taker's.
        assert_eq!(get("bram", link).status, 404);
        assert_eq!(get("mirelle", "/takeout/1/2").status, 404);

        // A book erased meanwhile: the takeout still has it.
        let id = |c: &Catalog, end: &str| {
            c.series()
                .unwrap()
                .iter()
                .flat_map(|s| c.books(s.id).unwrap())
                .find(|b| b.path.ends_with(end))
                .unwrap()
        };
        let b = id(
            &Catalog::open_read_only(&p2.data.join("koma.db")).unwrap(),
            "Moonforge v01.cbz",
        );
        let r = post(
            "mirelle",
            "/organise",
            &format!("action=trash&s={}&b={}", b.series_id, b.id),
        );
        assert_eq!(r.status, 303);
        let c = Catalog::open_read_only(&p2.data.join("koma.db")).unwrap();
        let item = c.trash_items().unwrap()[0].id;
        drop(c);
        post("mirelle", "/trash", &format!("action=erase&t={item}"));
        let r = get("mirelle", link);
        assert_eq!(r.status, 200);
        assert_eq!(r.body, whole, "the same bytes after the erase");

        // Removed: gone.
        assert_eq!(post("mirelle", "/takeout/remove", "id=1").status, 303);
        assert_eq!(get("mirelle", link).status, 404);
    })
    .await
    .unwrap();
    stop_worker.store(true, Ordering::Relaxed);
    worker.join().unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}

/// M9's storage exit check: a library taken out, unpacked and imported into
/// an empty Koma-1 gives the same books (by hash), names and details, edits
/// included, its library made as it was; and the import is by hard links,
/// so the books take no new space.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_takeout_imported_into_an_empty_koma_is_the_same_library() {
    use std::os::unix::fs::MetadataExt;
    let root = temp_root("exit");
    let paths = Paths {
        library: root.join("data/library"),
        data: root.join("data"),
    };
    cbz(&paths.library.join("comics/Starfall/Starfall v01.cbz"), 1);
    cbz(&paths.library.join("comics/Starfall/Starfall v02.cbz"), 2);
    cbz(
        &paths
            .library
            .join("comics/Saga/Moonforge/Moonforge v01.cbz"),
        3,
    );
    let accounts = Accounts::open(&paths.data.join("accounts.db")).unwrap();
    accounts
        .create("mirelle", koma::accounts::Role::Admin, None)
        .unwrap();
    // What the library has: each book's path, original and details.
    let shelf = |c: &Catalog| -> Vec<(String, String, String, Vec<String>)> {
        let mut out: Vec<_> = c
            .series()
            .unwrap()
            .iter()
            .flat_map(|s| c.books(s.id).unwrap())
            .map(|b| {
                let d = c.details(&b.path).unwrap().unwrap();
                let rest = b.path.split_once('/').unwrap().1.to_owned();
                let hash = c.original(b.id).unwrap().unwrap().0.to_hex().to_string();
                (rest, hash, d.title, d.authors)
            })
            .collect();
        out.sort();
        out
    };
    let before = {
        let mut c = Catalog::open(&paths.data.join("koma.db")).unwrap();
        koma::scan::scan(&paths.library, &paths.data, &mut c).unwrap();
        koma::libraries::ensure(&paths.data, &c);
        let v02 = c
            .series()
            .unwrap()
            .iter()
            .flat_map(|s| c.books(s.id).unwrap())
            .find(|b| b.path.ends_with("Starfall v02.cbz"))
            .unwrap()
            .id;
        // An edit, which the takeout carries in its metadata.json.
        c.set_edits(
            v02,
            &[
                ("title".into(), "\"The Quiet Satellite\"".into()),
                ("authors".into(), "[\"Sela Marr\"]".into()),
            ],
        )
        .unwrap();
        shelf(&c)
    };
    assert!(before.iter().any(|b| b.2 == "The Quiet Satellite"));

    // Taken out, through the pages, and unpacked as any tool would.
    let state = AppState::with_auth(
        &paths,
        koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.0/8")).unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(listener, state, async {
        let _ = stopped.await;
    }));
    let chunk = tokio::task::spawn_blocking(move || {
        assert_eq!(
            request(addr, "mirelle", "POST", "/takeout", "", "l=comics").status,
            303
        );
        let r = request(addr, "mirelle", "GET", "/takeout/1/1", "", "");
        assert_eq!(r.status, 200);
        r.body
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let unpacked = root.join("unpacked");
    for e in zip::read_index(&chunk, chunk.len() as u64, &zip::Limits::default()).unwrap() {
        let at = unpacked.join(&e.name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(
            &at,
            &chunk[e.data_range().start as usize..e.data_range().end as usize],
        )
        .unwrap();
    }
    // Unpacked where the new Koma-1's blob store is, so links work.
    let other = Paths {
        library: root.join("other/library"),
        data: root.join("other"),
    };
    fs::create_dir_all(&other.data).unwrap();
    let moved = other.data.join("takeout");
    fs::rename(&unpacked, &moved).unwrap();
    let accounts = Accounts::open(&other.data.join("accounts.db")).unwrap();
    accounts
        .create("mirelle", koma::accounts::Role::Admin, None)
        .unwrap();
    drop(Catalog::open(&other.data.join("koma.db")).unwrap());

    // The dry run, then the import, by the command an admin runs.
    let koma = |apply: bool| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_koma"));
        cmd.arg("import").arg(&moved).arg("--data").arg(&other.data);
        if apply {
            cmd.arg("--apply");
        }
        cmd.output().unwrap()
    };
    let dry = koma(false);
    let out = String::from_utf8_lossy(&dry.stdout).into_owned();
    assert!(
        dry.status.success(),
        "{out}{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    assert!(out.contains("A takeout: 1 library, 3 books."), "{out}");
    assert!(out.contains("Comics (shared, made first)"), "{out}");
    assert!(!out.contains("Not as the takeout made them"), "{out}");
    let applied = koma(true);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    let mut c = Catalog::open(&other.data.join("koma.db")).unwrap();
    assert!(koma::organise::run(&other.library, &other.data, &mut c));

    // The same library: books, names, details; a shared library of comics.
    assert_eq!(shelf(&c), before);
    assert_eq!(c.library_owner("Comics").unwrap(), None);
    let all =
        koma::libraries::Library::all(c.library_keys().unwrap(), &c.library_settings().unwrap());
    let comics = all.iter().find(|l| l.folder == "Comics").unwrap();
    assert_eq!(comics.kind, koma::libraries::Kind::Comics);
    // Hard links: the blob store's file is the unpacked one.
    let blobs = koma::blobs::BlobStore::new(&other.data);
    for s in c.series().unwrap() {
        for b in c.books(s.id).unwrap() {
            let (hash, ext) = c.original(b.id).unwrap().unwrap();
            let rest = b.path.split_once('/').unwrap().1;
            assert_eq!(
                fs::metadata(blobs.path(&hash, &ext)).unwrap().ino(),
                fs::metadata(moved.join("Comics").join(rest)).unwrap().ino(),
                "{rest}"
            );
        }
    }

    // A book changed since: the import refuses to go on.
    fs::write(
        moved.join("Comics/Starfall/Starfall v01.cbz"),
        b"other bytes",
    )
    .unwrap();
    let r = koma(true);
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stdout).contains("not the size it was"));
    let _ = fs::remove_dir_all(&root);
}

/// A request with a body of bytes (a takeout's part, sent to restore).
fn send_bytes(addr: SocketAddr, who: &str, method: &str, path: &str, body: &[u8]) -> Response {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: koma.local:8080\r\nRemote-User: {who}\r\n\
         Origin: http://koma.local:8080\r\nContent-Type: application/octet-stream\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = String::from_utf8(raw[..split].to_vec()).unwrap();
    Response {
        status: headers[9..12].parse().unwrap(),
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

/// The id in a JSON answer's `key`.
fn json_of(r: &Response) -> serde_json::Value {
    serde_json::from_slice(&r.body).unwrap_or_else(|_| panic!("{}", r.text()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_takeout_restored_from_the_browser_comes_back_with_its_progress() {
    let root = temp_root("restore");
    let paths = Paths {
        library: root.join("data/library"),
        data: root.join("data"),
    };
    cbz(&paths.library.join("comics/Starfall/Starfall v01.cbz"), 11);
    cbz(&paths.library.join("comics/Starfall/Starfall v02.cbz"), 12);
    cbz(
        &paths
            .library
            .join("comics/Saga/Moonforge/Moonforge v01.cbz"),
        13,
    );
    let accounts = Accounts::open(&paths.data.join("accounts.db")).unwrap();
    let admin = accounts
        .create("mirelle", koma::accounts::Role::Admin, None)
        .unwrap();
    let books = |c: &Catalog| -> Vec<(String, String)> {
        let mut out: Vec<_> = c
            .series()
            .unwrap()
            .iter()
            .flat_map(|s| c.books(s.id).unwrap())
            .map(|b| {
                let d = c.details(&b.path).unwrap().unwrap();
                (b.path.split_once('/').unwrap().1.to_owned(), d.title)
            })
            .collect();
        out.sort();
        out
    };
    let before = {
        let mut c = Catalog::open(&paths.data.join("koma.db")).unwrap();
        koma::scan::scan(&paths.library, &paths.data, &mut c).unwrap();
        koma::libraries::ensure(&paths.data, &c);
        let v02 = c
            .series()
            .unwrap()
            .iter()
            .flat_map(|s| c.books(s.id).unwrap())
            .find(|b| b.path.ends_with("Starfall v02.cbz"))
            .unwrap()
            .id;
        c.set_edits(v02, &[("title".into(), "\"The Quiet Satellite\"".into())])
            .unwrap();
        accounts
            .keep(admin.id, &[(format!("pos:{v02}"), "7".into())], false)
            .unwrap();
        books(&c)
    };
    let config = || koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.0/8")).unwrap();

    // Taken out.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(
        listener,
        AppState::with_auth(&paths, config()),
        async {
            let _ = stopped.await;
        },
    ));
    let part = tokio::task::spawn_blocking(move || {
        assert_eq!(
            request(addr, "mirelle", "POST", "/takeout", "", "l=comics").status,
            303
        );
        request(addr, "mirelle", "GET", "/takeout/1/1", "", "").body
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();

    // An empty Koma-1: its admin sends the part from the takeout page.
    let other = Paths {
        library: root.join("other/library"),
        data: root.join("other"),
    };
    fs::create_dir_all(&other.data).unwrap();
    let accounts = Accounts::open(&other.data.join("accounts.db")).unwrap();
    let admin = accounts
        .create("mirelle", koma::accounts::Role::Admin, None)
        .unwrap();
    accounts
        .create("tamsin", koma::accounts::Role::User, None)
        .unwrap();
    drop(Catalog::open(&other.data.join("koma.db")).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(
        listener,
        AppState::with_auth(&other, config()),
        async {
            let _ = stopped.await;
        },
    ));
    let worker = other.clone();
    let op = tokio::task::spawn_blocking(move || {
        let page = request(addr, "mirelle", "GET", "/takeout", "", "").text();
        assert!(page.contains("Restore a takeout"), "{page}");
        // Only the admin restores.
        let start = format!(
            r#"{{"restore":true,"kind":"file","name":"Comics.zip","size":{}}}"#,
            part.len()
        );
        assert!(
            !request(addr, "tamsin", "GET", "/takeout", "", "")
                .text()
                .contains("Restore a takeout")
        );
        assert_eq!(
            send_bytes(addr, "tamsin", "POST", "/up", start.as_bytes()).status,
            403
        );
        let r = send_bytes(addr, "mirelle", "POST", "/up", start.as_bytes());
        assert_eq!(r.status, 201, "{}", r.text());
        let id = json_of(&r)["id"].as_str().unwrap().to_owned();
        // Sent in two pieces, as a dropped connection would.
        let half = part.len() / 2;
        let r = send_bytes(
            addr,
            "mirelle",
            "PATCH",
            &format!("/up/{id}?offset=0"),
            &part[..half],
        );
        assert_eq!(json_of(&r)["received"], half as u64);
        let r = send_bytes(
            addr,
            "mirelle",
            "PATCH",
            &format!("/up/{id}?offset={half}"),
            &part[half..],
        );
        assert_eq!(json_of(&r)["received"], part.len() as u64);
        // Not every part there: refused.
        let early = format!(r#"{{"uploads":["{id}"]}}"#);
        assert_eq!(
            send_bytes(
                addr,
                "mirelle",
                "POST",
                "/takeout/restore",
                early.as_bytes()
            )
            .status,
            400
        );
        assert_eq!(
            send_bytes(addr, "mirelle", "POST", &format!("/up/{id}/done"), b"").status,
            200
        );
        assert_eq!(
            send_bytes(addr, "tamsin", "POST", "/takeout/restore", early.as_bytes()).status,
            403
        );
        // The worker would be at it; here it runs once the change is queued.
        let asked = std::thread::spawn(move || {
            send_bytes(
                addr,
                "mirelle",
                "POST",
                "/takeout/restore",
                early.as_bytes(),
            )
        });
        std::thread::sleep(Duration::from_millis(300));
        let mut c = Catalog::open(&worker.data.join("koma.db")).unwrap();
        assert!(koma::organise::run(&worker.library, &worker.data, &mut c));
        let r = asked.join().unwrap();
        assert_eq!(r.status, 200, "{}", r.text());
        json_of(&r)["op"].as_i64().unwrap()
    })
    .await
    .unwrap();

    let c = Catalog::open(&other.data.join("koma.db")).unwrap();
    let state = c.op_state(op).unwrap().unwrap();
    assert_eq!(state.state, "done", "{}", state.message);
    assert!(
        state.message.contains("Comics: 3 added"),
        "{}",
        state.message
    );
    assert!(
        state.message.contains("reading progress of 1 book kept"),
        "{}",
        state.message
    );
    // The same books and details, in a shared library of comics.
    assert_eq!(books(&c), before);
    assert_eq!(c.library_owner("Comics").unwrap(), None);
    // The part and what it was unpacked into are gone.
    assert_eq!(fs::read_dir(other.data.join("uploads")).unwrap().count(), 0);
    // The progress, kept for the admin by the server.
    let v02 = c
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .find(|b| b.path.ends_with("Starfall v02.cbz"))
        .unwrap()
        .id;
    let mut kept = None;
    for _ in 0..80 {
        kept = accounts.positions(admin.id).unwrap().get(&v02).cloned();
        if kept.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(kept, Some(("pos".into(), "7".into())));
    assert!(koma::restore::pending(&other.data).is_empty());
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}
