//! Organising many at once (a library page's organise mode) and a cosplay
//! library's pages: a collection and a series moved to another library as
//! one change and undone, a collection renamed, the naming plan of several
//! series, the trash; cosplayers as cards, a set's photos by variant.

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

    /// The change id in a `…done=<id>` redirect.
    fn op(&self) -> i64 {
        let l = self.location();
        l.rsplit("done=")
            .next()
            .and_then(|n| n.parse().ok())
            .expect(&l)
    }
}

fn request(addr: SocketAddr, user: &str, method: &str, path: &str, body: &str) -> Response {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nRemote-User: {user}\r\nOrigin: http://localhost\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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

fn get(addr: SocketAddr, user: &str, path: &str) -> Response {
    request(addr, user, "GET", path, "")
}

fn post(addr: SocketAddr, user: &str, path: &str, body: &str) -> Response {
    request(addr, user, "POST", path, body)
}

/// Whether a present book is at `path`, or under it, in the catalogue.
fn taken(db: &Path, path: &str) -> bool {
    Catalog::open_read_only(db)
        .unwrap()
        .path_taken(path)
        .unwrap()
}

fn archive(path: &Path, seed: u32) {
    let mut z = ZipWriter::new();
    for p in 0..3 {
        z.add(
            &format!("{p:02}.png"),
            &koma_fixtures::png::page(40, 60, seed * 10 + p),
            Compression::Stored,
        );
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// ```text
/// manga/Moonforge/Starfall/Starfall v01.cbz, Glass Tide/Glass Tide v01.cbz
/// manga/Cinder Lane/Cinder Lane v01.cbz
/// comics/Cinder Lane/Cinder Lane v09.cbz (a clash)
/// cosplay/Mirelle/Summer Beach/… Swimsuit.zip, … Sailor.zip
/// ```
fn library(root: &Path) -> PathBuf {
    let lib = root.join("library");
    archive(&lib.join("manga/Moonforge/Starfall/Starfall v01.cbz"), 1);
    archive(
        &lib.join("manga/Moonforge/Glass Tide/Glass Tide v01.cbz"),
        2,
    );
    archive(&lib.join("manga/Cinder Lane/Cinder Lane v01.cbz"), 3);
    archive(&lib.join("comics/Cinder Lane/Cinder Lane v09.cbz"), 4);
    for (i, v) in ["Swimsuit", "Sailor"].iter().enumerate() {
        archive(
            &lib.join(format!(
                "cosplay/Mirelle/Summer Beach/[Seabird] Mirelle - Summer Beach - {v}.zip"
            )),
            5 + i as u32,
        );
    }
    lib
}

fn series_id(db: &Path, path: &str) -> i64 {
    let c = Catalog::open_read_only(db).unwrap();
    c.series()
        .unwrap()
        .into_iter()
        .find(|s| s.path == path)
        .map(|s| s.id)
        .unwrap_or_else(|| panic!("no series at {path}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_at_once_and_a_cosplay_library() {
    let root = std::env::temp_dir().join(format!("koma-many-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    let paths = Paths {
        library: library(&root),
        data: root.join("data"),
    };
    let db = paths.data.join("koma.db");
    {
        let mut c = Catalog::open(&db).unwrap();
        koma::scan::scan(&paths.library, &paths.data, &mut c).unwrap();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let (paths, stop) = (paths.clone(), Arc::clone(&stop));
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
        koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.1")).unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_server, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(listener, state, async {
        let _ = stopped.await;
    }));
    let p2 = paths.clone();

    tokio::task::spawn_blocking(move || {
        let db = p2.data.join("koma.db");
        assert_eq!(get(addr, "mirelle", "/").status, 200);
        assert_eq!(get(addr, "bram", "/").status, 200);
        let cinder = series_id(&db, "manga/Cinder Lane");
        let starfall = series_id(&db, "manga/Moonforge/Starfall");
        let tide = series_id(&db, "manga/Moonforge/Glass Tide");

        // Organise mode: the collection and the series as checkboxes.
        let page = get(addr, "mirelle", "/l/manga").body;
        assert!(page.contains("data-organise"), "{page}");
        let page = get(addr, "mirelle", "/l/manga?select").body;
        assert!(page.contains("action=\"/many\""), "{page}");
        assert!(page.contains("name=\"c\" value=\"Moonforge\""), "{page}");
        assert!(
            page.contains(&format!("name=\"s\" value=\"{cinder}\"")),
            "{page}"
        );
        assert_eq!(get(addr, "bram", "/l/manga?select").status, 403);
        let picked = format!("l=manga&c=Moonforge&s={cinder}");
        assert_eq!(
            post(addr, "bram", "/many", &format!("do=trash&{picked}")).status,
            403
        );

        // Move: where to, then the plan, folder by folder.
        let r = post(addr, "mirelle", "/many", &format!("do=move&{picked}"));
        assert_eq!(r.location(), format!("/many/move?{picked}"));
        let page = get(addr, "mirelle", &r.location()).body;
        assert!(page.contains("Move 3 series"), "{page}");
        assert!(
            !page.contains("id=\"apply\""),
            "no plan before a choice: {page}"
        );
        let page = get(
            addr,
            "mirelle",
            &format!("/many/move?{picked}&to=comics&how=keep"),
        )
        .body;
        assert!(
            page.contains(
                "data-from=\"manga/Moonforge/Starfall\" data-to=\"comics/Moonforge/Starfall\""
            ),
            "{page}"
        );
        assert!(
            page.contains("data-from=\"manga/Cinder Lane\" data-to=\"comics/Cinder Lane (2)\""),
            "the clash numbered: {page}"
        );
        let r = post(
            addr,
            "mirelle",
            "/many/move",
            &format!("{picked}&to=comics&how=keep"),
        );
        assert_eq!(r.status, 303, "{}", r.body);
        let moved = r.op();
        assert!(
            r.location().starts_with("/l/comics?done="),
            "{}",
            r.location()
        );
        assert!(taken(&db, "comics/Moonforge/Glass Tide/Glass Tide v01.cbz"));
        assert!(taken(&db, "comics/Cinder Lane (2)/Cinder Lane v01.cbz"));
        assert!(!taken(&db, "manga/Moonforge"));
        assert_eq!(
            series_id(&db, "comics/Moonforge/Starfall"),
            starfall,
            "same series"
        );
        let page = get(addr, "mirelle", &r.location()).body;
        assert!(page.contains("Undo"), "the note on the library: {page}");
        // Undone as one change.
        let r = post(addr, "mirelle", &format!("/jobs/{moved}/undo"), "");
        assert!(r.status == 303 || r.status == 200, "{}", r.body);
        for _ in 0..100 {
            if taken(&db, "manga/Moonforge/Starfall/Starfall v01.cbz") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(taken(&db, "manga/Moonforge/Starfall/Starfall v01.cbz"));
        assert!(taken(&db, "manga/Cinder Lane/Cinder Lane v01.cbz"));

        // Rename: one collection, a new name.
        let r = post(addr, "mirelle", "/many", "do=rename&l=manga&c=Moonforge");
        assert_eq!(r.location(), "/many/move?l=manga&c=Moonforge&rename=1");
        let page = get(addr, "mirelle", &r.location()).body;
        assert!(page.contains("Rename the collection Moonforge"), "{page}");
        let r = post(
            addr,
            "mirelle",
            "/many/move",
            "l=manga&c=Moonforge&rename=1&to=manga&how=into&into=Moonforge+Classics",
        );
        assert_eq!(r.status, 303, "{}", r.body);
        assert!(taken(
            &db,
            "manga/Moonforge Classics/Starfall/Starfall v01.cbz"
        ));
        assert!(taken(
            &db,
            "manga/Moonforge Classics/Glass Tide/Glass Tide v01.cbz"
        ));
        // One series picked: its own Move page.
        let r = post(
            addr,
            "mirelle",
            "/many",
            &format!("do=rename&l=manga&s={cinder}"),
        );
        assert_eq!(r.location(), format!("/move?s={cinder}"));

        // The naming standard for several.
        let r = post(
            addr,
            "mirelle",
            "/many",
            &format!("do=naming&l=manga&s={starfall}&s={tide}"),
        );
        assert_eq!(r.location(), format!("/naming?s={starfall}&s={tide}"));
        let page = get(addr, "mirelle", &r.location()).body;
        assert!(page.contains("Naming · 2 series"), "{page}");

        // Marked read, then the trash.
        let r = post(
            addr,
            "mirelle",
            "/many",
            &format!("do=read&l=manga&s={cinder}"),
        );
        assert_eq!(r.location(), "/l/manga");
        assert!(
            get(addr, "mirelle", &format!("/s/{cinder}"))
                .body
                .contains(">READ<")
        );
        let r = post(
            addr,
            "mirelle",
            "/many",
            &format!("do=trash&l=manga&s={cinder}"),
        );
        assert!(r.location().starts_with("/trash?done="), "{}", r.location());
        assert!(!taken(&db, "manga/Cinder Lane/Cinder Lane v01.cbz"));

        // A cosplay library: cosplayers as cards, then every set.
        let page = get(addr, "mirelle", "/l/cosplay").body;
        assert!(page.contains("class=\"person\""), "{page}");
        assert!(page.contains("Latest: <b>Summer Beach</b>"), "{page}");
        assert!(page.contains("class=\"covers sets\""), "{page}");
        // A set: a tab per variant, the photos opening in the reader.
        let set = series_id(&db, "cosplay/Mirelle/Summer Beach");
        let page = get(addr, "mirelle", &format!("/s/{set}")).body;
        assert!(page.contains("aria-label=\"Variants\""), "{page}");
        assert!(page.contains(">Swimsuit "), "{page}");
        assert!(page.contains("class=\"photos\""), "{page}");
        let shown = |page: &str, v: &str| page.matches(&format!("alt=\"{v} · ")).count();
        assert_eq!(
            (shown(&page, "Swimsuit"), shown(&page, "Sailor")),
            (3, 3),
            "{page}"
        );
        let c = Catalog::open_read_only(&db).unwrap();
        let first = c.books(set).unwrap()[0].id;
        let page = get(addr, "mirelle", &format!("/s/{set}?v={first}")).body;
        assert_eq!(
            shown(&page, "Swimsuit") + shown(&page, "Sailor"),
            3,
            "one variant: {page}"
        );
        assert!(page.contains(&format!("href=\"/r/{first}/1\"")), "{page}");
        assert!(page.contains("View from the start"), "{page}");
    })
    .await
    .unwrap();

    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap();
    let _ = stop_server.send(());
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}
