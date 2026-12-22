//! Many sign-ins at once stay within the memory a small server has: each
//! password check takes 19 MiB, so only a few run at a time. Pages are
//! answered meanwhile.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use koma::accounts::{Accounts, Role};

const AT_ONCE: usize = 200;
/// What the server may take at its peak: far under the 1 GB floor, which it
/// shares with the worker. Two hundred checks at once would take 3.8 GB.
#[cfg(unix)]
const MOST_MIB: u64 = 250;

fn ask(at: SocketAddr, request: &str) -> (u16, String) {
    let mut s = TcpStream::connect(at).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let out = String::from_utf8_lossy(&out).into_owned();
    (out[9..12].parse().unwrap(), out)
}

fn sign_in(at: SocketAddr, name: &str, password: &str) -> (u16, String) {
    let body = format!("name={name}&password={password}");
    ask(
        at,
        &format!(
            "POST /signin HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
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
fn many_sign_ins_at_once_stay_small() {
    let d = std::env::temp_dir().join(format!("koma-signins-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    let a = Accounts::open(&d.join("accounts.db")).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let phc = runtime.block_on(async {
        let turn = koma::password::turn().await.unwrap();
        koma::password::hash("starfall-moonforge", &turn)
    });
    a.create("mirelle", Role::Admin, Some(&phc)).unwrap();
    drop(a);

    let at = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let server = Command::new(env!("CARGO_BIN_EXE_koma"))
        .args(["serve", "--listen", &at.to_string(), "--data"])
        .arg(&d)
        // glibc keeps a thread's freed memory for that thread. The image is
        // built with musl, which gives blocks this big back at once: as here.
        .env("MALLOC_MMAP_THRESHOLD_", "1048576")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let server = Server(server);
    while TcpStream::connect(at).is_err() {
        std::thread::sleep(Duration::from_millis(20));
    }

    let flood: Vec<_> = (0..AT_ONCE)
        .map(|n| std::thread::spawn(move || sign_in(at, &format!("bram{n}"), "wrong-password").0))
        .collect();
    std::thread::sleep(Duration::from_millis(200));
    let start = Instant::now();
    let get = "GET /signin HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    assert_eq!(ask(at, get).0, 200);
    assert!(start.elapsed() < Duration::from_secs(2), "pages go on");
    for f in flood {
        // Refused for its password, or told to try again.
        assert!(matches!(f.join().unwrap(), 401 | 503));
    }
    #[cfg(unix)]
    held_little(&server.0);

    // And then it signs in as ever.
    let (status, says) = sign_in(at, "mirelle", "starfall-moonforge");
    assert_eq!(status, 303, "{says}");
    assert!(says.to_lowercase().contains("set-cookie: koma="), "{says}");
    drop(server);
    let _ = fs::remove_dir_all(&d);
}

/// The most memory it ever held is within its bound.
#[cfg(unix)]
fn held_little(server: &std::process::Child) {
    let status = fs::read_to_string(format!("/proc/{}/status", server.id())).unwrap();
    let peak: u64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
        .unwrap();
    println!("peak: {} MiB", peak / 1024);
    assert!(peak / 1024 < MOST_MIB, "{} MiB", peak / 1024);
}
