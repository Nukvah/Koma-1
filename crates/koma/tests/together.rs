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
use rustix::process::{Pid, Signal, kill_process, test_kill_process};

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

    fn pid(&self) -> Pid {
        Pid::from_child(&self.0)
    }

    /// Its worker, once there is one.
    fn worker(&self) -> Pid {
        let mut found = None;
        until("a worker runs", || {
            found = fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
                .find(|p| {
                    let status = fs::read_to_string(format!("/proc/{p}/status"));
                    let ours = format!("PPid:\t{}\n", self.0.id());
                    status.is_ok_and(|s| s.contains(&ours) && !s.contains("State:\tZ"))
                });
            found.is_some()
        });
        Pid::from_raw(found.unwrap()).unwrap()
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
fn gone(pid: Pid) -> bool {
    test_kill_process(pid).is_err()
        || fs::read_to_string(format!("/proc/{}/status", pid.as_raw_nonzero()))
            .map_or(true, |s| s.contains("State:\tZ"))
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
    let mut koma = Koma::start("run", &d);
    until("the library is read", || {
        koma.log().contains("worker: idle")
    });
    let cookie = cookie(&d);
    let home = koma.get("/", &cookie);
    assert!(home.contains("Starfall"), "{home}");
    assert!(!home.contains("The worker is not running"));

    let first = koma.worker();
    kill_process(first, Signal::KILL).unwrap();
    until("the worker is started again", || {
        koma.log().matches("worker: idle").count() == 2
    });
    let second = koma.worker();
    assert_ne!(first, second);
    assert!(koma.log().contains("run: the worker stopped"));

    kill_process(koma.pid(), Signal::TERM).unwrap();
    assert_eq!(koma.0.wait().unwrap().code(), Some(0), "{}", koma.log());
    assert!(gone(second));
    let log = koma.log();
    assert!(
        log.contains("worker: stopped") && log.contains("serve: stopped"),
        "{log}"
    );
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_worker_does_not_outlive_a_killed_server() {
    let d = data("killed");
    let mut koma = Koma::start("run", &d);
    let worker = koma.worker();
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
