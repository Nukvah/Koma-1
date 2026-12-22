//! What Koma-1 asks of the system it runs on, where Linux and Windows
//! answer differently: reads at an offset, the drive, the memory, the CPU
//! time and the priority. The rest is the same on both.

use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;

/// Reads some of `file` at `at`, as many as it gives at once; 0: its end.
/// Several threads may read one file so. On Windows it moves the file's own
/// position: a file read this way is not also read from where it stands.
pub fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_at(file, buf, at);
    #[cfg(windows)]
    return std::os::windows::fs::FileExt::seek_read(file, buf, at);
}

/// Fills `buf` from `file` at `at`.
pub fn read_exact_at(file: &File, mut buf: &mut [u8], mut at: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match read_at(file, buf, at) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                at += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// What tells the file at `path` from every other on its drive (its inode):
/// two hard links to one file have the same.
pub fn file_id(path: &Path) -> io::Result<u64> {
    #[cfg(unix)]
    return std::fs::metadata(path).map(|m| std::os::unix::fs::MetadataExt::ino(&m));
    #[cfg(windows)]
    koma_windows::machine::file_id(path)
}

/// As [`std::fs::rename`]; see [`patiently`].
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    patiently(|| std::fs::rename(from.as_ref(), to.as_ref()))
}

/// As [`std::fs::remove_file`]; see [`patiently`].
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    patiently(|| std::fs::remove_file(path.as_ref()))
}

/// Tries again for about a second where Windows refuses: its virus scanner
/// and its search open a file as soon as it is written, and until they let
/// go of it, it can be neither renamed nor removed.
fn patiently<T>(does: impl Fn() -> io::Result<T>) -> io::Result<T> {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    let mut tries = 0;
    loop {
        match does() {
            Err(e)
                if cfg!(windows)
                    && tries < 10
                    && matches!(e.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION)) =>
            {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20 * tries));
            }
            done => return done,
        }
    }
}

/// Free bytes on the drive holding `path`, and its size.
pub fn disk(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        let s = rustix::fs::statvfs(path).ok()?;
        Some((
            s.f_bavail.saturating_mul(s.f_frsize),
            s.f_blocks.saturating_mul(s.f_frsize),
        ))
    }
    #[cfg(windows)]
    koma_windows::machine::disk(path)
}

/// The memory the process may use: its cgroup's limit, else the machine's.
pub fn memory() -> Option<u64> {
    #[cfg(unix)]
    {
        let limit = [
            "/sys/fs/cgroup/memory.max",
            "/sys/fs/cgroup/memory/memory.limit_in_bytes",
        ]
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .find_map(|s| s.trim().parse::<u64>().ok());
        let total = std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| {
            m.lines()
                .find_map(|l| l.strip_prefix("MemTotal:"))
                .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
                .map(|kb| kb * 1024)
        });
        limit.into_iter().chain(total).min()
    }
    #[cfg(windows)]
    koma_windows::machine::memory()
}

/// The CPU time the process has used so far, all its threads together.
pub fn cpu_time() -> Duration {
    #[cfg(unix)]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
        Duration::new(
            t.tv_sec.max(0) as u64,
            t.tv_nsec.clamp(0, 999_999_999) as u32,
        )
    }
    #[cfg(windows)]
    koma_windows::machine::cpu_time()
}

/// Gives the process the lowest priority (nice 19, or Windows' idle class).
pub fn lowest_priority() -> io::Result<()> {
    #[cfg(unix)]
    return rustix::process::setpriority_process(None, 19).map_err(io::Error::from);
    #[cfg(windows)]
    koma_windows::machine::lowest_priority()
}

/// This computer's address on the network it is on, if it is on one.
pub fn address() -> Option<std::net::IpAddr> {
    // Nothing is sent: "connecting" UDP only picks the way out. The address
    // is one kept for examples.
    let socket = std::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    let at = socket.local_addr().ok()?.ip();
    (!at.is_loopback() && !at.is_unspecified()).then_some(at)
}

/// Whether `e` says two paths are on different drives (EXDEV).
pub fn different_drives(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::CrossesDevices
}
