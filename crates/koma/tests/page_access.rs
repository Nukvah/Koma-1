//! Page images follow library access: a private library's pages, covers and
//! page copies go to its owner alone, whoever knows their address; no shared
//! cache keeps any.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use koma::accounts::{Accounts, Role};
use koma::catalog::Catalog;
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

fn book(path: &Path, pages: &[u32]) {
    let mut z = ZipWriter::new();
    for (i, seed) in pages.iter().enumerate() {
        z.add(
            &format!("{i:02}.png"),
            &png::page(1000, 1500, *seed),
            Compression::Stored,
        );
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// `GET path` as `user` (through the sign-in proxy), or as nobody.
fn get(at: SocketAddr, user: Option<&str>, path: &str, more: &str) -> (u16, String) {
    let mut s = TcpStream::connect(at).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let user = user.map_or_else(String::new, |u| format!("Remote-User: {u}\r\n"));
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\n{user}{more}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let out = String::from_utf8_lossy(&out).into_owned();
    let head = out.split("\r\n\r\n").next().unwrap().to_lowercase();
    (head[9..12].parse().unwrap(), head)
}

/// The addresses of the images on a series' page and in its first book.
fn images(at: SocketAddr, user: &str, data: &Path, series: &str) -> Vec<String> {
    let c = Catalog::open_read_only(&data.join("koma.db")).unwrap();
    let s = c.series().unwrap();
    let s = s.iter().find(|s| s.path.ends_with(series)).unwrap();
    let book = c.books(s.id).unwrap()[0].id;
    let mut found = Vec::new();
    for page in [format!("/s/{}", s.id), format!("/r/{book}/1")] {
        let mut stream = TcpStream::connect(at).unwrap();
        write!(
            stream,
            "GET {page} HTTP/1.1\r\nHost: localhost\r\nRemote-User: {user}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut html = String::new();
        stream.read_to_string(&mut html).unwrap();
        for rest in html.split("/p/").skip(1) {
            let end = rest.find(['"', ' ', ',', '&', '\'', ')']).unwrap();
            if rest.starts_with(|c: char| c.is_ascii_hexdigit()) {
                found.push(format!("/p/{}", &rest[..end]));
            }
        }
    }
    found.sort();
    found.dedup();
    assert!(found.len() >= 3, "{found:?}");
    found
}

/// Stopped when dropped, even if a check fails.
struct Server(std::process::Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn private_pages_go_to_their_owner_alone() {
    let d = std::env::temp_dir().join(format!("koma-page-access-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let lib = d.join("library");
    book(&lib.join("manga/Starfall/Starfall v01.cbz"), &[1, 2, 9]);
    // Its last page is in the shared book too.
    book(
        &lib.join("~mirelle/sketchbooks/Moonforge/Moonforge v01.cbz"),
        &[11, 12, 9],
    );
    let a = Accounts::open(&d.join("accounts.db")).unwrap();
    a.create("tamsin", Role::Admin, None).unwrap();
    a.create("mirelle", Role::User, None).unwrap();
    a.create("bram", Role::Guest, None).unwrap();
    drop(a);
    let ok = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(["scan", "--data"])
        .arg(&d)
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(ok.success());

    let at = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let server = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(["serve", "--listen", &at.to_string()])
        .args([
            "--trust-header",
            "Remote-User",
            "--trust-proxy",
            "127.0.0.1",
        ])
        .arg("--data")
        .arg(&d)
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let server = Server(server);
    while TcpStream::connect(at).is_err() {
        std::thread::sleep(Duration::from_millis(20));
    }

    let everyone = ["tamsin", "mirelle", "bram"];
    let shared = images(at, "bram", &d, "Starfall");
    for image in &shared {
        for user in everyone {
            let (status, head) = get(at, Some(user), image, "");
            assert_eq!(status, 200, "{user}: {image}");
            assert!(
                head.contains("cache-control: private, max-age=31536000, immutable"),
                "{head}"
            );
        }
        assert_eq!(get(at, None, image, "").0, 401, "{image}");
    }

    let private = images(at, "mirelle", &d, "Moonforge");
    let mut alone = 0;
    for image in &private {
        assert_eq!(get(at, Some("mirelle"), image, "").0, 200, "{image}");
        assert_eq!(get(at, None, image, "").0, 401, "{image}");
        let want = if shared.contains(image) { 200 } else { 404 };
        alone += usize::from(want == 404);
        for user in ["tamsin", "bram"] {
            assert_eq!(get(at, Some(user), image, "").0, want, "{user}: {image}");
        }
    }
    assert!(alone >= 3, "{private:?}");

    // The page both books have is seen through the shared one.
    let c = Catalog::open_read_only(&d.join("koma.db")).unwrap();
    let id = c
        .series()
        .unwrap()
        .iter()
        .find(|s| s.path.ends_with("Moonforge"))
        .unwrap()
        .id;
    let last = c.page(c.books(id).unwrap()[0].id, 2).unwrap().unwrap();
    let url = koma::html::page_url(&last);
    assert_eq!(get(at, Some("bram"), &url, "").0, 200);

    // Nor does "not changed" need no sign-in.
    let hex = last.hash.to_hex();
    let etag = format!("If-None-Match: \"{hex}\"\r\n");
    assert_eq!(get(at, None, &url, &etag).0, 401);
    assert_eq!(get(at, Some("mirelle"), &url, &etag).0, 304);

    drop(server);
    let _ = fs::remove_dir_all(&d);
}
