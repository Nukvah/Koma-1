//! A cosplayer renamed, and merged with another spelt differently: the
//! variants move with the cosplayer in their file names changed, a set of
//! the same name joins, the worker's tidy leaves them there (it used to put
//! them back), files added later with the old spelling follow, and Undo
//! puts it all back.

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

    fn op(&self) -> i64 {
        let l = self.location();
        l.rsplit("done=")
            .next()
            .and_then(|n| n.parse().ok())
            .expect(&l)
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

/// One cosplayer under three spellings, as the tidy files them:
/// `MIRELLE` (Glass Garden), `MiRelle` (Summer Beach, Moon Pier) and
/// `Mirelle` (Summer Beach, Moon Pier: both sets again).
fn library(root: &Path) -> PathBuf {
    let lib = root.join("library");
    let files = [
        "MIRELLE - Glass Garden - Red",
        "MiRelle - Summer Beach - Swimsuit",
        "MiRelle - Moon Pier - Black",
        "Mirelle - Summer Beach - Sailor",
        "Mirelle - Moon Pier - Blue",
        "Mirelle - Moon Pier - White",
    ];
    for (i, f) in files.iter().enumerate() {
        archive(
            &lib.join(format!("cosplay/incoming/[Seabird] {f}.zip")),
            i as u32 + 1,
        );
    }
    lib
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cosplayer_renamed_and_merged_stays_so() {
    let root = std::env::temp_dir().join(format!("koma-cosplayers-{}", std::process::id()));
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
        let before = paths(&db);
        assert_eq!(
            before,
            [
                "cosplay/MIRELLE/Glass Garden/[Seabird] MIRELLE - Glass Garden - Red.zip",
                "cosplay/MiRelle/Moon Pier/[Seabird] MiRelle - Moon Pier - Black.zip",
                "cosplay/MiRelle/Summer Beach/[Seabird] MiRelle - Summer Beach - Swimsuit.zip",
                "cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier - Blue.zip",
                "cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier - White.zip",
                "cosplay/Mirelle/Summer Beach/[Seabird] Mirelle - Summer Beach - Sailor.zip",
            ]
        );
        assert_eq!(get(addr, "/").status, 200); // the admin

        // The cosplayers page: the spellings, and a way to merge them.
        let page = get(addr, "/collections?l=cosplay").body;
        assert!(page.contains("class=\"note info same-person\""), "{page}");
        assert!(page.contains("differ only in capitals"), "{page}");
        assert!(
            page.contains(
                "href=\"/many/move?l=cosplay&amp;c=MIRELLE&amp;rename=1&amp;to=cosplay&amp;how=into&amp;into=Mirelle\""
            ),
            "the smallest into the biggest: {page}"
        );
        // A cosplayer's page: Rename or merge.
        let page = get(addr, "/l/cosplay?c=MIRELLE").body;
        assert!(
            page.contains("href=\"/many/move?l=cosplay&amp;c=MIRELLE&amp;rename=1\""),
            "{page}"
        );

        // The plan: each variant, its file renamed too; the sets in both
        // join.
        let ask = "l=cosplay&c=MIRELLE&rename=1&to=cosplay&how=into&into=Mirelle";
        let page = get(addr, &format!("/many/move?{ask}")).body;
        assert!(
            page.contains("Rename or merge the cosplayer MIRELLE"),
            "{page}"
        );
        assert!(
            page.contains("Merging into Mirelle (2 sets): its sets and these go together."),
            "{page}"
        );
        assert!(page.contains("are in both"), "{page}");
        assert!(
            page.contains("MiRelle differs only in capitals: it goes to Mirelle too."),
            "{page}"
        );
        assert!(page.contains("Merge into Mirelle"), "{page}");
        assert!(
            page.contains(
                "data-from=\"cosplay/MiRelle/Moon Pier/[Seabird] MiRelle - Moon Pier - Black.zip\" \
                 data-to=\"cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier - Black.zip\""
            ),
            "{page}"
        );

        let r = post(addr, "/many/move", ask);
        assert_eq!(r.status, 303, "{}", r.body);
        let op = r.op();
        let merged = [
            "cosplay/Mirelle/Glass Garden/[Seabird] Mirelle - Glass Garden - Red.zip",
            "cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier - Black.zip",
            "cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier - Blue.zip",
            "cosplay/Mirelle/Moon Pier/[Seabird] Mirelle - Moon Pier - White.zip",
            "cosplay/Mirelle/Summer Beach/[Seabird] Mirelle - Summer Beach - Sailor.zip",
            "cosplay/Mirelle/Summer Beach/[Seabird] Mirelle - Summer Beach - Swimsuit.zip",
        ];
        wait_until("merged", || paths(&db) == merged);
        // One cosplayer, each set once.
        let c = Catalog::open_read_only(&db).unwrap();
        let mut sets: Vec<String> = c.series().unwrap().into_iter().map(|s| s.path).collect();
        sets.sort();
        assert_eq!(
            sets,
            [
                "cosplay/Mirelle/Glass Garden",
                "cosplay/Mirelle/Moon Pier",
                "cosplay/Mirelle/Summer Beach"
            ]
        );
        drop(c);

        // The tidy leaves it so (it put a moved set back before).
        {
            let mut c = Catalog::open(&db).unwrap();
            koma::organise::tidy(&p2.library, &p2.data, &mut c);
        }
        assert_eq!(paths(&db), merged);

        // A file added later with an old spelling goes to the new name.
        let item = "[Seabird] MIRELLE - Lake House - Blue.zip";
        let r = request(
            addr,
            "POST",
            "/up/plan",
            "application/json",
            &format!(
                "{{\"library\":\"cosplay\",\"items\":[{{\"path\":\"{item}\",\"size\":10}}],\"today\":\"2026-12-02\"}}"
            ),
        );
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(
            r.body.contains("\"path\":\"cosplay/Mirelle/Lake House\""),
            "{}",
            r.body
        );

        // Undone: every file back, and the old spellings filed apart again.
        let r = post(addr, &format!("/jobs/{op}/undo"), "");
        assert!(r.status == 303 || r.status == 200, "{}", r.body);
        wait_until("undone", || paths(&db) == before);
        let c = Catalog::open_read_only(&db).unwrap();
        assert!(c.cosplayer_names("cosplay").unwrap().is_empty());
        drop(c);
        {
            let mut c = Catalog::open(&db).unwrap();
            koma::organise::tidy(&p2.library, &p2.data, &mut c);
        }
        assert_eq!(paths(&db), before);
    })
    .await
    .unwrap();

    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap();
    let _ = stop_server.send(());
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}
