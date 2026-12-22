//! `koma run`: the server and its worker with one command. A worker that
//! dies is started again; both stop together, however the server ends. And
//! the pages say so when no worker runs.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use koma::accounts::{Accounts, Role};
use koma_fixtures::png;
use koma_fixtures::zip::{Compression, ZipWriter};

/// A data folder with one book and the account `mirelle`.
fn data(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("koma-together-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let mut z = ZipWriter::new();
    z.add("001.png", &png::page(40, 60, 1), Compression::Stored);
    let dir = d.join("library/manga/Starfall");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Starfall v01.cbz"), z.finish()).unwrap();
    Accounts::open(&d.join("accounts.db"))
        .unwrap()
        .create("mirelle", Role::Admin, None)
        .unwrap();
    d
}

struct Koma(Child, SocketAddr, PathBuf);

impl Koma {
    fn start(command: &str, data: &Path) -> Self {
        let at = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let log = data.join("log");
        let child = Command::new(env!("CARGO_BIN_EXE_koma"))
            .args([command, "--listen", &at.to_string(), "--data"])
            .arg(data)
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let koma = Koma(child, at, log);
        until("it answers", || TcpStream::connect(at).is_ok());
        koma
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.2).unwrap()
    }

    fn get(&self, path: &str, cookie: &str) -> String {
        let mut s = TcpStream::connect(self.1).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Its worker's process id, once there are `nth` of them.
    fn worker(&self, nth: usize) -> u32 {
        let mut found = None;
        until("a worker runs", || {
            found = self
                .log()
                .lines()
                .filter(|l| l.contains("run: worker started"))
                .filter_map(|l| {
                    l.split("\"pid\":\"")
                        .nth(1)?
                        .split('"')
                        .next()?
                        .parse()
                        .ok()
                })
                .nth(nth - 1);
            found.is_some()
        });
        found.unwrap()
    }
}

impl Drop for Koma {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "waiting: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Gone, or a zombie nobody has waited for.
#[cfg(unix)]
fn gone(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/status")).map_or(true, |s| s.contains("State:\tZ"))
}

#[cfg(windows)]
fn gone(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/NH", "/FI", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    !String::from_utf8_lossy(&out.stdout).contains("koma")
}

/// Ends a process at once.
fn kill(pid: u32) {
    let pid = pid.to_string();
    let (program, args) = if cfg!(windows) {
        ("taskkill", ["/F", "/PID", &pid])
    } else {
        ("sh", ["-c", "kill -9 $0", &pid])
    };
    assert!(Command::new(program).args(args).status().unwrap().success());
}

fn cookie(data: &Path) -> String {
    let a = Accounts::open(&data.join("accounts.db")).unwrap();
    let id = a.by_name("mirelle").unwrap().unwrap().id;
    let token = a.new_session(id, false, "test", "").unwrap();
    format!("koma={}", koma::auth::sign(&a.key().unwrap(), &token))
}

#[test]
fn one_command_runs_both_and_starts_the_worker_again() {
    let d = data("both");
    #[cfg_attr(windows, allow(unused_mut))]
    let mut koma = Koma::start("run", &d);
    until("the library is read", || {
        koma.log().contains("worker: idle")
    });
    let cookie = cookie(&d);
    let home = koma.get("/", &cookie);
    assert!(home.contains("Starfall"), "{home}");
    assert!(!home.contains("The worker is not running"));

    let first = koma.worker(1);
    kill(first);
    until("the worker is started again", || {
        koma.log().matches("worker: idle").count() == 2
    });
    let second = koma.worker(2);
    assert_ne!(first, second);
    assert!(koma.log().contains("run: the worker stopped"));

    // Windows has no such signal: its service is asked to stop another way
    // (packaging/windows/check.ps1).
    #[cfg(unix)]
    {
        let term = ["-c", "kill -TERM $0", &koma.0.id().to_string()].map(str::to_owned);
        assert!(Command::new("sh").args(term).status().unwrap().success());
        assert_eq!(koma.0.wait().unwrap().code(), Some(0), "{}", koma.log());
        assert!(gone(second));
        let log = koma.log();
        assert!(
            log.contains("worker: stopped") && log.contains("serve: stopped"),
            "{log}"
        );
    }
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_worker_does_not_outlive_a_killed_server() {
    let d = data("killed");
    let mut koma = Koma::start("run", &d);
    let worker = koma.worker(1);
    until("the worker works", || koma.log().contains("worker: idle"));
    koma.0.kill().unwrap();
    koma.0.wait().unwrap();
    until("the worker stops", || gone(worker));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn pages_say_when_no_worker_runs() {
    let d = data("alone");
    let ok = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(["scan", "--data"])
        .arg(&d)
        .status()
        .unwrap();
    assert!(ok.success());
    let cookie = cookie(&d);
    let koma = Koma::start("serve", &d);
    let said = |page: &str| {
        koma.get(page, &cookie)
            .contains("The worker is not running")
    };
    let pages = ["/", "/l/manga", "/jobs", "/libraries", "/add"];
    for page in pages {
        assert!(said(page), "{page}");
    }
    // Two processes, as in two containers.
    let mut worker = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(["worker", "--data"])
        .arg(&d)
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until("the pages see it", || !said("/"));
    for page in pages {
        assert!(!said(page), "{page}");
    }
    worker.kill().unwrap();
    worker.wait().unwrap();
    assert!(said("/jobs"));
    let _ = fs::remove_dir_all(&d);
}
