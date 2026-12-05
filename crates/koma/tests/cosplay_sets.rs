//! A cosplay set moved to another cosplayer, by Move or by its details
//! (its cosplayer or its name changed): it stays where it was put (the
//! worker's tidy files sets by their file names, and used to put it back),
//! its files named after where it is, and a cosplayer left with no set is
//! gone from the library.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use koma::catalog::Catalog;
use koma::cli::Paths;
use koma::serve::{AppState, serve};
use koma_fixtures::zip::{Compression, ZipWriter};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

struct Response {
    status: u16,
    headers: String,
    body: String,
}

impl Response {
    fn location(&self) -> String {
        self.headers
            .lines()
            .find_map(|l| {
                let (n, v) = l.split_once(':')?;
                n.eq_ignore_ascii_case("location")
                    .then(|| v.trim().to_owned())
            })
            .unwrap_or_default()
    }
}

fn request(addr: SocketAddr, method: &str, path: &str, kind: &str, body: &str) -> Response {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nRemote-User: mirelle\r\nOrigin: http://localhost\r\n\
         Content-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = String::from_utf8(raw[..split].to_vec()).unwrap();
    Response {
        status: headers[9..12].parse().unwrap(),
        headers,
        body: String::from_utf8_lossy(&raw[split + 4..]).into_owned(),
    }
}

fn get(addr: SocketAddr, path: &str) -> Response {
    request(addr, "GET", path, "text/plain", "")
}

fn post(addr: SocketAddr, path: &str, body: &str) -> Response {
    request(
        addr,
        "POST",
        path,
        "application/x-www-form-urlencoded",
        body,
    )
}

fn archive(path: &Path, seed: u32) {
    let mut z = ZipWriter::new();
    for p in 0..2 {
        z.add(
            &format!("{p:02}.png"),
            &koma_fixtures::png::page(40, 60, seed * 10 + p),
            Compression::Stored,
        );
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// Every present book's path, sorted.
fn paths(db: &Path) -> Vec<String> {
    let c = Catalog::open_read_only(db).unwrap();
    let mut out: Vec<String> = c
        .series()
        .unwrap()
        .into_iter()
        .flat_map(|s| c.books(s.id).unwrap().into_iter().map(|b| b.path))
        .collect();
    out.sort();
    out
}

fn wait_until(what: &str, ok: impl Fn() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("never: {what}");
}

/// Two cosplayers, a set each (two variants of one), as the tidy files
/// them.
fn library(root: &Path) -> PathBuf {
    let lib = root.join("library");
    let files = [
        "Mirelle - Glass Garden - Red",
        "Mirelle - Glass Garden - Blue",
        "Orrin - Moon Pier",
    ];
    for (i, f) in files.iter().enumerate() {
        archive(
            &lib.join(format!("cosplay/incoming/[Seabird] {f}.zip")),
            i as u32 + 1,
        );
    }
    lib
}

fn series_of(db: &Path, end: &str) -> i64 {
    let c = Catalog::open_read_only(db).unwrap();
    c.series()
        .unwrap()
        .into_iter()
        .find(|s| s.path.ends_with(end))
        .unwrap_or_else(|| panic!("no series {end}"))
        .id
}

fn books_of(db: &Path, series: i64) -> Vec<i64> {
    let c = Catalog::open_read_only(db).unwrap();
    c.books(series).unwrap().into_iter().map(|b| b.id).collect()
}

fn cosplayers(db: &Path) -> Vec<String> {
    let c = Catalog::open_read_only(db).unwrap();
    c.collections("cosplay")
        .unwrap()
        .into_iter()
        .map(|x| x.0)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_set_moved_to_another_cosplayer_stays_there() {
    let root = std::env::temp_dir().join(format!("koma-cosplay-sets-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    let paths_ = Paths {
        library: library(&root),
        data: root.join("data"),
    };
    let db = paths_.data.join("koma.db");
    {
        let mut c = Catalog::open(&db).unwrap();
        koma::scan::scan(&paths_.library, &paths_.data, &mut c).unwrap();
        koma::organise::tidy(&paths_.library, &paths_.data, &mut c);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let (p, stop) = (paths_.clone(), Arc::clone(&stop));
        std::thread::spawn(move || {
            let mut c = Catalog::open(&p.data.join("koma.db")).unwrap();
            while !stop.load(Ordering::Relaxed) {
                koma::organise::run(&p.library, &p.data, &mut c);
                // The tidy after each scan, as the worker runs it.
                koma::organise::tidy(&p.library, &p.data, &mut c);
                std::thread::sleep(Duration::from_millis(30));
            }
        })
    };
    let state = AppState::with_auth(
        &paths_,
        koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.1")).unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_server, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(listener, state, async {
        let _ = stopped.await;
    }));
    let p2 = paths_.clone();

    tokio::task::spawn_blocking(move || {
        let db = p2.data.join("koma.db");
        assert_eq!(
            paths(&db),
            [
                "cosplay/Mirelle/Glass Garden/[Seabird] Mirelle - Glass Garden - Blue.zip",
                "cosplay/Mirelle/Glass Garden/[Seabird] Mirelle - Glass Garden - Red.zip",
                "cosplay/Orrin/Moon Pier/[Seabird] Orrin - Moon Pier.zip",
            ]
        );
        assert_eq!(get(addr, "/").status, 200); // the admin

        // Move: Orrin's set to Mirelle. Its file is named after where it
        // went, and the tidy leaves it there; Orrin, with no set left, is
        // gone.
        let s = series_of(&db, "Orrin/Moon Pier");
        let r = post(
            addr,
            "/move",
            &format!("s={s}&l=cosplay&c=Mirelle&name=Moon+Pier"),
        );
        assert_eq!(r.status, 303, "{}", r.body);
        let moved = "cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier.zip";
        wait_until("the set moved", || paths(&db).iter().any(|p| p == moved));
        std::thread::sleep(Duration::from_millis(300));
        assert!(paths(&db).iter().any(|p| p == moved), "{:?}", paths(&db));
        assert_eq!(cosplayers(&db), ["Mirelle"]);

        // Details: a set's cosplayer and name changed, a new cosplayer.
        let s = series_of(&db, "Mirelle/Glass Garden");
        let books = books_of(&db, s);
        let details = get(addr, &format!("/details?b={}&b={}", books[0], books[1])).body;
        assert!(
            details.contains("<datalist id=\"cosplayers\">"),
            "{details}"
        );
        assert!(details.contains("<option value=\"Mirelle\">"), "{details}");
        assert!(
            details.contains("name=\"set\" value=\"Glass Garden\""),
            "{details}"
        );
        let r = post(
            addr,
            "/details",
            &format!(
                "b={}&b={}&authors=Wren&was_authors=Mirelle&set=Glass+Hall&was_set=Glass+Garden",
                books[0], books[1]
            ),
        );
        assert_eq!(r.status, 303, "{}", r.body);
        wait_until("the set renamed and moved", || {
            paths(&db)
                .iter()
                .filter(|p| p.starts_with("cosplay/Wren/Glass Hall/"))
                .count()
                == 2
        });
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            paths(&db),
            [
                "cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier.zip",
                "cosplay/Wren/Glass Hall/[Seabird] Wren - Glass Hall - Blue.zip",
                "cosplay/Wren/Glass Hall/[Seabird] Wren - Glass Hall - Red.zip",
            ]
        );
        assert_eq!(cosplayers(&db), ["Mirelle", "Wren"]);
        // Back to the set where it is now.
        let to = r.location();
        let now = series_of(&db, "Wren/Glass Hall");
        assert!(to.starts_with(&format!("/s/{now}")), "{to}");

        // A cosplayer whose name holds a " - ": written in the brackets,
        // where the tidy reads it whole.
        let s = series_of(&db, "Mirelle/Moon Pier");
        let r = post(
            addr,
            "/move",
            &format!("s={s}&l=cosplay&c=Orrin+-+%E9%8F%A1&name=Moon+Pier"),
        );
        assert_eq!(r.status, 303, "{}", r.body);
        let moved = "cosplay/Orrin - 鏡/Moon Pier/[Seabird (Orrin - 鏡)] Moon Pier.zip";
        wait_until("the set moved", || paths(&db).iter().any(|p| p == moved));
        std::thread::sleep(Duration::from_millis(300));
        assert!(paths(&db).iter().any(|p| p == moved), "{:?}", paths(&db));
        assert_eq!(cosplayers(&db), ["Orrin - 鏡", "Wren"]);
    })
    .await
    .unwrap();

    let _ = stop_server.send(());
    let _ = server.await;
    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap();
    let _ = fs::remove_dir_all(&root);
}
