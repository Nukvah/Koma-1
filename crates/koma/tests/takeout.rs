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
            page.contains("Take out libraries") && page.contains("value=\"manga\""),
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
            page.contains("3 books") && page.contains("part 1 of 1"),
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
