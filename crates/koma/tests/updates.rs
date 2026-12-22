//! A newer Koma-1: only the admin is told, only of a release that is signed;
//! on Windows its installer is downloaded when asked for, and kept only if it
//! is the one signed. Against a made-up GitHub.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use koma::accounts::{Accounts, Role};
use koma::cli::Paths;
use koma::serve::{AppState, serve};
use koma::update::{Step, Updates};
use koma_update::sign_for_tests;

const SECRET: [u8; 32] = [7; 32];

/// Answers with the files it is given, by path, and counts what it is asked.
#[derive(Clone, Default)]
struct GitHub {
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl GitHub {
    fn start(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let me = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) > 0 {
                    request.push(byte[0]);
                }
                let request = String::from_utf8(request).unwrap();
                let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                me.asked.lock().unwrap().push(request);
                let _ = match me.files.lock().unwrap().get(&path) {
                    Some(body) => stream
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .and_then(|()| stream.write_all(body)),
                    None => stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    ),
                };
            }
        });
        format!("http://{at}")
    }

    fn put(&self, path: &str, body: &[u8]) {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_owned(), body.to_vec());
    }

    /// Releases `version`, signed for `installer`.
    fn release(&self, version: &str, installer: &[u8]) {
        let (text, _) = sign_for_tests(&SECRET, version, installer);
        self.put("/latest/download/koma-update.txt", text.as_bytes());
        self.put(
            &format!("/download/v{version}/Koma-1-{version}-setup.exe"),
            installer,
        );
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

/// A server of version 1.0.0 with the admin `mirelle` and the user `bram`.
struct Koma {
    at: SocketAddr,
    updates: Updates,
    data: PathBuf,
}

impl Koma {
    fn start(name: &str, releases: &str, allowed: bool, installs: bool) -> Self {
        let data = std::env::temp_dir().join(format!("koma-updates-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(data.join("library")).unwrap();
        let a = Accounts::open(&data.join("accounts.db")).unwrap();
        a.create("mirelle", Role::Admin, None).unwrap();
        a.create("bram", Role::User, None).unwrap();
        drop(koma::catalog::Catalog::open(&data.join("koma.db")).unwrap());
        let key = sign_for_tests(&SECRET, "1.0.0", b"").1;
        let folder = installs.then(|| data.join(koma_update::FOLDER));
        let updates = Updates::from(allowed, folder, releases, &[key], "1.0.0");
        let state = AppState::with_updates(
            &Paths::in_data(data.clone()),
            koma::auth::Config::default(),
            updates.clone(),
        );
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                    tell.send(l.local_addr().unwrap()).unwrap();
                    serve(l, state, std::future::pending()).await.unwrap();
                });
        });
        Self {
            at: told.recv().unwrap(),
            updates,
            data,
        }
    }

    fn ask(&self, who: &str, method: &str, path: &str, body: &str) -> (u16, String) {
        let a = Accounts::open(&self.data.join("accounts.db")).unwrap();
        let id = a.by_name(who).unwrap().unwrap().id;
        let token = a.new_session(id, false, "test", "").unwrap();
        let cookie = koma::auth::sign(&a.key().unwrap(), &token);
        let mut s = TcpStream::connect(self.at).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nOrigin: http://localhost\r\nCookie: koma={cookie}\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let out = String::from_utf8_lossy(&out).into_owned();
        (out[9..12].parse().unwrap(), out)
    }

    fn get(&self, who: &str, path: &str) -> String {
        self.ask(who, "GET", path, "").1
    }

    fn post(&self, path: &str) -> u16 {
        self.ask("mirelle", "POST", path, "").0
    }

    /// Asks for the installer, and waits for what comes of it.
    fn install(&self) -> Step {
        assert_eq!(self.post("/updates/install"), 303);
        let start = Instant::now();
        loop {
            match self.updates.now().step {
                Step::Downloading(_) => assert!(start.elapsed() < Duration::from_secs(20)),
                step => return step,
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn waiting(&self) -> Vec<String> {
        let mut names: Vec<String> = files(&self.data.join(koma_update::FOLDER));
        names.sort();
        names
    }
}

fn files(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect()
}

impl Drop for Koma {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.data);
    }
}

#[test]
fn only_the_admin_is_told_and_may_hide_it() {
    let github = GitHub::default();
    let koma = Koma::start("told", &github.start(), true, false);

    // Nothing is released yet: not an error.
    assert_eq!(koma.post("/updates/look"), 303);
    assert!(
        koma.get("mirelle", "/updates")
            .contains("You have the newest version")
    );
    github.release("1.0.0", b"the same");
    koma.post("/updates/look");
    assert_eq!(koma.updates.notice(), None);

    github.release("1.1.0", b"newer");
    koma.post("/updates/look");
    let page = koma.get("mirelle", "/updates");
    assert!(page.contains("Version 1.1.0 is out"), "{page}");
    assert!(page.contains("docker compose pull"), "{page}");
    assert!(!page.contains("/updates/install"), "{page}");
    // Asked for nothing that says who is behind.
    let asked = github.asked.lock().unwrap().join("").to_lowercase();
    assert!(asked.contains("user-agent: koma-1\r\n"), "{asked}");
    assert!(!asked.contains("mirelle") && !asked.contains("1.0.0"));

    // Not from Docker, whatever is asked.
    assert_eq!(koma.post("/updates/install"), 404);

    // Every settings page's menu has it; nobody else sees any of it.
    assert!(koma.get("mirelle", "/account").contains("1.1.0"));
    assert!(!koma.get("bram", "/account").contains("1.1.0"));
    for (method, path) in [
        ("GET", "/updates"),
        ("GET", "/updates/state"),
        ("POST", "/updates/look"),
        ("POST", "/updates/off"),
        ("POST", "/updates/install"),
    ] {
        assert_eq!(koma.ask("bram", method, path, "").0, 403, "{path}");
    }

    let hide = |v: &str| {
        let body = format!("version={v}&back=/recent");
        let (status, answer) = koma.ask("mirelle", "POST", "/updates/hide", &body);
        assert!(status == 303 && answer.contains("location: /recent"));
        koma.updates.notice().unwrap().hidden
    };
    assert!(hide("1.1.0"));
    // The next one is told again.
    github.release("1.2.0", b"newer yet");
    koma.post("/updates/look");
    assert!(!koma.updates.notice().unwrap().hidden);
}

#[test]
fn a_release_that_is_not_signed_is_not_told() {
    let github = GitHub::default();
    let koma = Koma::start("unsigned", &github.start(), true, true);
    let (text, _) = sign_for_tests(&[8; 32], "9.0.0", b"another's");
    github.put("/latest/download/koma-update.txt", text.as_bytes());
    koma.post("/updates/look");
    assert_eq!(koma.updates.notice(), None);
    let page = koma.get("mirelle", "/updates");
    assert!(page.contains("signature is not Koma-1"), "{page}");
    assert_eq!(koma.post("/updates/install"), 404);
}

#[test]
fn turned_off_it_asks_nobody() {
    let github = GitHub::default();
    let releases = github.start();
    github.release("1.1.0", b"newer");
    let koma = Koma::start("off", &releases, false, false);
    assert_eq!(koma.post("/updates/look"), 404);
    assert_eq!(github.asked(), 0);
    assert!(koma.get("mirelle", "/updates").contains("--update-check"));

    // Turned off on the page: what was known is no longer told.
    let koma = Koma::start("off-later", &releases, true, false);
    koma.post("/updates/look");
    assert!(koma.updates.notice().is_some());
    assert_eq!(koma.post("/updates/off"), 303);
    assert_eq!(koma.updates.notice(), None);
    assert!(koma.updates.now().off);
    koma.post("/updates/on");
    assert!(koma.updates.notice().is_some());
}

#[test]
fn the_installer_is_kept_only_if_it_is_the_one_signed() {
    let github = GitHub::default();
    let koma = Koma::start("install", &github.start(), true, true);
    let installer = vec![42; 300_000];
    github.release("1.1.0", &installer);
    koma.post("/updates/look");
    assert!(koma.get("mirelle", "/updates").contains("/updates/install"));

    // One byte changed, one byte more, cut short, gone.
    let at = "/download/v1.1.0/Koma-1-1.1.0-setup.exe";
    let mut changed = installer.clone();
    changed[200_000] = 0;
    for bad in [&changed[..], &vec![42; 300_001], &installer[..1000]] {
        github.put(at, bad);
        assert!(matches!(koma.install(), Step::Failed(_)));
        assert_eq!(koma.waiting(), Vec::<String>::new());
    }
    github.files.lock().unwrap().remove(at);
    assert!(matches!(koma.install(), Step::Failed(_)));
    let page = koma.get("mirelle", "/updates");
    assert!(page.contains("Nothing has changed"), "{page}");

    // And the right one, after all.
    github.put(at, &installer);
    assert_eq!(koma.install(), Step::Ready);
    assert_eq!(
        koma.waiting(),
        ["Koma-1-1.1.0-setup.exe", "koma-update.txt"]
    );
    let folder = koma.data.join(koma_update::FOLDER);
    assert_eq!(
        fs::read(folder.join("Koma-1-1.1.0-setup.exe")).unwrap(),
        installer
    );
    let state = koma.get("mirelle", "/updates/state");
    assert!(state.contains(r#""step":"ready""#), "{state}");
    assert!(
        koma.get("mirelle", "/updates")
            .contains("Now go to the computer")
    );
}

/// Over HTTPS, with the certificates koma brings: a step of its own in CI,
/// as it needs the internet.
#[test]
#[ignore = "asks GitHub"]
fn github_answers() {
    let koma = Koma::start("github", koma::update::RELEASES, true, false);
    koma.post("/updates/look");
    let now = koma.updates.now();
    // Signed with another key than this test's, once there is a release.
    let refused = |why: &String| why.contains("signature is not Koma-1");
    assert!(now.failed.as_ref().is_none_or(refused), "{:?}", now.failed);
    assert!(now.failed.is_some() || now.looked.is_some());
}
