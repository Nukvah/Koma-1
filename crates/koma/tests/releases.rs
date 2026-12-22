//! Databases other versions of Koma-1 made: those of each release
//! (`tests/releases/<version>/`) are upgraded with everything in them; newer
//! ones are refused and left alone; one waiting for its upgrade is told of.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use koma::accounts::{Accounts, Role};
use koma::catalog::Catalog;
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

const RELEASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/releases");
const DATABASES: [&str; 2] = ["koma.db", "accounts.db"];

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("koma-releases-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// Runs koma on `data`: whether it did well, and its log.
fn koma(args: &[&str], data: &Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(args)
        .arg("--data")
        .arg(data)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `koma serve` on `data`, stopped when dropped.
struct Server(std::process::Child, SocketAddr);

impl Server {
    fn start(data: &Path) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_koma"))
            .args(["serve", "--listen", &port.to_string(), "--data"])
            .arg(data)
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let server = Server(child, port);
        for _ in 0..200 {
            if TcpStream::connect(port).is_ok() {
                return server;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("koma serve did not start");
    }

    /// The status and the whole answer.
    fn get(&self, path: &str, cookie: &str) -> (u16, String) {
        let mut s = TcpStream::connect(self.1).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let out = String::from_utf8_lossy(&out).into_owned();
        (out[9..12].parse().unwrap(), out)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The library every release's databases were made from: see
/// [`make_a_release`].
fn library(d: &Path) {
    for (series, n) in [("Starfall", 1), ("Starfall", 2), ("Moonforge", 1)] {
        let mut z = ZipWriter::new();
        z.add(
            "001.png",
            &png::page(40, 60, n + series.len() as u32),
            Compression::Stored,
        );
        let dir = d.join("library/manga").join(series);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{series} v0{n}.cbz")), z.finish()).unwrap();
    }
    let (ok, log) = koma(&["scan"], d);
    assert!(ok, "{log}");
    let a = Accounts::open(&d.join("accounts.db")).unwrap();
    let mirelle = a.create("mirelle", Role::Admin, None).unwrap();
    a.create("bram", Role::Guest, None).unwrap();
    let mut c = Catalog::open(&d.join("koma.db")).unwrap();
    let moonforge = c
        .series()
        .unwrap()
        .into_iter()
        .find(|s| s.path.ends_with("Moonforge"))
        .unwrap();
    let book = c.books(moonforge.id).unwrap()[0].id;
    a.queue_op(
        mirelle.id,
        "mirelle",
        "trash",
        &serde_json::json!({ "books": [book] }).to_string(),
        "Delete Moonforge v01",
    )
    .unwrap();
    assert!(koma::organise::run(&d.join("library"), d, &mut c));
}

/// What the library of [`library`] holds, whatever version made it.
fn holds_everything(d: &Path) {
    let c = Catalog::open(&d.join("koma.db")).unwrap();
    let mut books: Vec<String> = c
        .series()
        .unwrap()
        .iter()
        .flat_map(|s| c.books(s.id).unwrap())
        .map(|b| b.path)
        .collect();
    books.sort();
    assert_eq!(
        books,
        [
            "manga/Starfall/Starfall v01.cbz",
            "manga/Starfall/Starfall v02.cbz"
        ]
    );
    assert_eq!(c.trash_items().unwrap().len(), 1);
    let a = Accounts::open(&d.join("accounts.db")).unwrap();
    let admin = a.by_name("mirelle").unwrap().unwrap();
    assert_eq!(admin.role, Role::Admin);
    assert_eq!(a.by_name("bram").unwrap().unwrap().role, Role::Guest);
    assert_eq!(a.recent_ops(9).unwrap()[0].title, "Delete Moonforge v01");
}

/// A session of mirelle's, as its cookie.
fn cookie(d: &Path) -> String {
    let a = Accounts::open(&d.join("accounts.db")).unwrap();
    let id = a.by_name("mirelle").unwrap().unwrap().id;
    let token = a.new_session(id, false, "test", "").unwrap();
    format!("koma={}", koma::auth::sign(&a.key().unwrap(), &token))
}

#[test]
fn every_releases_databases_are_upgraded() {
    let mut releases: Vec<PathBuf> = fs::read_dir(RELEASES)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    releases.sort();
    assert!(!releases.is_empty());
    for r in releases {
        let version = r.file_name().unwrap().to_str().unwrap();
        let d = folder(version);
        for f in DATABASES {
            fs::copy(r.join(f), d.join(f)).unwrap();
        }
        // The worker upgrades one, the server the other.
        let (ok, log) = koma(&["scan"], &d);
        assert!(ok, "{version}: {log}");
        let cookie = cookie(&d);
        let server = Server::start(&d);
        for page in ["/", "/healthz", "/jobs", "/trash", "/libraries", "/users"] {
            let (status, says) = server.get(page, &cookie);
            assert_eq!(status, 200, "{version}: {page}: {says}");
        }
        drop(server);
        holds_everything(&d);
        let _ = fs::remove_dir_all(&d);
    }
}

/// Makes the databases kept for this version. Run once a release, when its
/// schemas are final:
/// `cargo test -p koma --test releases -- --ignored make_a_release`
#[test]
#[ignore = "writes into tests/releases"]
fn make_a_release() {
    let d = folder("make");
    library(&d);
    holds_everything(&d);
    let kept = koma::backup::take(&d, &d.join("kept")).unwrap();
    let to = Path::new(RELEASES).join(env!("CARGO_PKG_VERSION"));
    fs::create_dir_all(&to).unwrap();
    for f in DATABASES {
        // Without the free pages.
        let _ = fs::remove_file(to.join(f));
        let c = rusqlite::Connection::open(kept.join(f)).unwrap();
        c.create_collation("natsort", koma::natsort::compare_paths)
            .unwrap();
        c.execute("VACUUM INTO ?1", [to.join(f).to_str().unwrap()])
            .unwrap();
    }
    let _ = fs::remove_dir_all(&d);
}

fn set_version(db: &Path, version: i64) {
    let c = rusqlite::Connection::open(db).unwrap();
    c.pragma_update(None, "user_version", version).unwrap();
}

#[test]
fn a_newer_database_is_refused_and_left_alone() {
    for newer in DATABASES {
        let d = folder("newer");
        library(&d);
        let cookie = cookie(&d);
        // The other one is older: it is not upgraded either.
        set_version(&d.join("koma.db"), Catalog::SCHEMA - 1);
        set_version(&d.join(newer), 999);
        let before = DATABASES.map(|f| fs::read(d.join(f)).unwrap());
        for command in ["scan", "worker", "scrub"] {
            let (ok, log) = koma(&[command], &d);
            assert!(!ok, "{command}");
            assert!(
                log.contains(&format!("{newer} is from a newer Koma-1")),
                "{log}"
            );
        }
        let server = Server::start(&d);
        let (status, says) = server.get("/healthz", "");
        assert_eq!(status, 503);
        assert!(says.contains(newer), "{says}");
        let (status, says) = server.get("/", &cookie);
        assert_eq!(status, 503);
        assert!(says.contains("Koma-1 is older than its library"), "{says}");
        drop(server);
        assert!(before == DATABASES.map(|f| fs::read(d.join(f)).unwrap()));
        assert!(!d.join("backups").exists());
        let _ = fs::remove_dir_all(&d);
    }
}

#[test]
fn pages_say_so_until_the_upgrade_is_done() {
    let d = folder("pending");
    library(&d);
    let cookie = cookie(&d);
    let server = Server::start(&d);
    assert_eq!(server.get("/", &cookie).0, 200);
    // The server is stopped, updated and started before its worker.
    drop(server);
    set_version(&d.join("koma.db"), Catalog::SCHEMA - 1);
    let server = Server::start(&d);
    let (status, says) = server.get("/", &cookie);
    assert_eq!(status, 503);
    assert!(says.contains("Upgrading the library"), "{says}");
    let (status, says) = server.get("/healthz", "");
    assert_eq!(status, 503);
    assert!(says.contains("not upgraded yet"), "{says}");

    let (ok, log) = koma(&["scan"], &d);
    assert!(ok, "{log}");
    assert_eq!(server.get("/", &cookie).0, 200);
    assert_eq!(server.get("/healthz", "").0, 200);

    // A newer worker beside a server not updated yet: the connections it
    // kept say so too.
    set_version(&d.join("koma.db"), 999);
    assert_eq!(server.get("/healthz", "").0, 503);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_new_server_is_well() {
    let d = folder("new");
    let server = Server::start(&d);
    let (status, says) = server.get("/healthz", "");
    assert_eq!(status, 200, "{says}");
    let _ = fs::remove_dir_all(&d);
}
