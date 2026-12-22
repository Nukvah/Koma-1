//! Reading hostile formats in a sandbox (M11): the decoder runs in a child,
//! this binary run again as `koma decode <format> <file>`, so a crash, a
//! hang or a blow-up in it fails that book, not the worker.
//!
//! On Linux the child opens its one file, then shuts itself in: memory, CPU time and
//! file size capped (rlimits), and a seccomp filter that leaves it
//! reading, writing to its pipes and allocating; anything else (opening a
//! file, a socket, running a program, signalling another process) fails. On
//! Windows it is started shut in, its file already open
//! ([`koma_windows::sandbox`]), with the same outcome. It
//! streams the members it was asked for to its stdout, each framed with its
//! name and size. The parent caps the wall-clock time (the child is killed
//! past it), checks every frame against its own limits, and hands each
//! member to the caller as it comes, so nothing is held whole.
//!
//! Frames: `u16` name length (`0xFFFF`: the end), the name (UTF-8), `u64`
//! size, the bytes; little-endian.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Stdio;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::archive::page::PageLimits;
use crate::archive::{self, sevenz};

/// What a sandboxed decoder may do.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Address space of the child.
    pub memory: u64,
    /// CPU time of the child.
    pub cpu: Duration,
    /// Wall-clock time, after which it is killed.
    pub wall: Duration,
    /// Most members, and most bytes all of them together.
    pub members: usize,
    pub total_bytes: u64,
}

/// The largest PDF read: it is held whole in the child's memory.
pub const MAX_PDF_BYTES: u64 = 4 << 30;

impl Limits {
    /// For a PDF of `size` bytes: room for the whole file besides what
    /// drawing its pages takes, and time to draw them: a second more for
    /// every 64 KiB, up to an hour (a 20 MB book of drawn pages, 10
    /// minutes; a 200 MB one of scans, an hour).
    pub fn pdf(size: u64) -> Self {
        let base = Self::default();
        let cpu = Duration::from_secs((300 + size / (64 << 10)).min(3600));
        Self {
            memory: base.memory + size.min(MAX_PDF_BYTES),
            cpu,
            wall: cpu * 2,
            ..base
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory: 1 << 30,
            cpu: Duration::from_secs(300),
            wall: Duration::from_secs(600),
            members: 100_000,
            // As for 7z: 8 GiB declared in all, and videos may be bigger.
            total_bytes: 256 << 30,
        }
    }
}

/// The formats a child decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A 7z (CB7).
    SevenZ,
    /// A RAR (CBR), RAR 1.3 to 7.
    Rar,
    /// A PDF: each page one picture ([`crate::pdf`]).
    Pdf,
    /// A PDF read through, nothing drawn: each page sent empty (an
    /// upload's check).
    PdfCheck,
    /// A video's first key frame (`video_frame::child_frame`), at a
    /// thumbnail's size, as one PNG. Two more arguments: the video's
    /// offset in the file and its length.
    VideoFrame,
    /// Checks of the sandbox itself (`koma decode check-…`): what the child
    /// may do, sent back as a `ComicInfo.xml`; a decoder that never ends;
    /// one that asks for too much memory.
    CheckWalls,
    CheckHang,
    CheckMemory,
}

impl Format {
    fn as_str(self) -> &'static str {
        match self {
            Format::SevenZ => "7z",
            Format::Rar => "rar",
            Format::Pdf => "pdf",
            Format::PdfCheck => "pdf-check",
            Format::VideoFrame => "video-frame",
            Format::CheckWalls => "check-walls",
            Format::CheckHang => "check-hang",
            Format::CheckMemory => "check-memory",
        }
    }

    fn parse(s: &str) -> Option<Format> {
        match s {
            "7z" => Some(Format::SevenZ),
            "rar" => Some(Format::Rar),
            "pdf" => Some(Format::Pdf),
            "pdf-check" => Some(Format::PdfCheck),
            "video-frame" => Some(Format::VideoFrame),
            "check-walls" => Some(Format::CheckWalls),
            "check-hang" => Some(Format::CheckHang),
            "check-memory" => Some(Format::CheckMemory),
            _ => None,
        }
    }
}

/// Which members are wanted, and the most bytes each may have: pages,
/// metadata files, and videos when `videos`.
pub fn wanted(name: &str, videos: bool) -> Option<u64> {
    if archive::is_hidden(name) {
        None
    } else if archive::is_page_name(name) {
        Some(PageLimits::default().max_bytes)
    } else if videos && crate::video::is_video_name(name) {
        Some(crate::video::MAX_VIDEO_BYTES)
    } else if crate::meta::layer_of(name).is_some() {
        Some(crate::meta::MAX_META_BYTES)
    } else {
        None
    }
}

/// Why a sandboxed read failed.
#[derive(Debug)]
pub enum Error {
    /// The decoder said why (its last line on stderr).
    Decoder(String),
    /// Killed: out of time, out of memory or by a signal.
    Killed(String),
    /// It sent something it should not have.
    Protocol(String),
    /// The caller's own `each` failed.
    Io(io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Decoder(why) => write!(f, "{why}"),
            Error::Killed(why) => write!(f, "the decoder was stopped: {why}"),
            Error::Protocol(why) => write!(f, "the decoder sent {why}"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

/// The program run as the child: `$KOMA_DECODER`, else this binary if it is
/// `koma`, else the `koma` next to it or one folder up (tests run from
/// `target/<profile>/deps`, beside `target/<profile>/koma`).
fn program() -> io::Result<PathBuf> {
    if let Some(p) = std::env::var_os("KOMA_DECODER") {
        return Ok(p.into());
    }
    let me = std::env::current_exe()?;
    let is_koma = |p: &Path| p.file_stem().is_some_and(|s| s == "koma");
    if is_koma(&me) {
        return Ok(me);
    }
    let dir = me.parent().unwrap_or(Path::new("."));
    for d in [Some(dir), dir.parent()].into_iter().flatten() {
        let p = d.join(format!("koma{}", std::env::consts::EXE_SUFFIX));
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no koma binary to decode with",
    ))
}

/// Reads `file` as `format` in a child, handing each wanted member (pages,
/// metadata, and videos when `videos`) to `each` with a reader of exactly
/// its bytes, in the archive's order.
pub fn read(
    format: Format,
    file: &Path,
    videos: bool,
    limits: &Limits,
    each: impl FnMut(&str, u64, &mut dyn Read) -> io::Result<()>,
) -> Result<(), Error> {
    read_with(format, file, &[], videos, limits, each)
}

/// As [`read`], with `extra` arguments for the format after the limits
/// (instead of `videos`, which is then false).
pub fn read_with(
    format: Format,
    file: &Path,
    extra: &[String],
    videos: bool,
    limits: &Limits,
    mut each: impl FnMut(&str, u64, &mut dyn Read) -> io::Result<()>,
) -> Result<(), Error> {
    let mut args: Vec<OsString> = vec![
        "decode".into(),
        format.as_str().into(),
        file.into(),
        limits.memory.to_string().into(),
        limits.cpu.as_secs().max(1).to_string().into(),
    ];
    if videos {
        args.push("videos".into());
    }
    args.extend(extra.iter().map(OsString::from));
    let (child, out, err) = decoder::Decoder::start(&args, file, limits).map_err(Error::Io)?;
    let child = Arc::new(child);
    let done = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let (done, timed_out, wall) = (done.clone(), timed_out.clone(), limits.wall);
        let child = child.clone();
        std::thread::spawn(move || {
            let step = Duration::from_millis(50);
            let mut waited = Duration::ZERO;
            while !done.load(Ordering::Acquire) {
                if waited >= wall {
                    timed_out.store(true, Ordering::Release);
                    child.kill();
                    return;
                }
                std::thread::sleep(step);
                waited += step;
            }
        })
    };
    // Its stderr, read aside so a chatty child never blocks; the last line
    // says why it failed.
    let errors = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = err.take(64 * 1024).read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let got = frames(BufReader::new(out), videos, limits, &mut each);
    if got.is_err() {
        child.kill();
    }
    let status = child.wait().map_err(Error::Io);
    done.store(true, Ordering::Release);
    let _ = watchdog.join();
    let said = errors.join().unwrap_or_default();
    // A panic ends with a note on how to see more of it.
    let said = said
        .lines()
        .rfind(|l| !l.trim().is_empty() && !l.starts_with("note: "))
        .unwrap_or_default()
        .trim()
        .to_owned();
    if timed_out.load(Ordering::Acquire) {
        return Err(Error::Killed(format!(
            "it took longer than {} s",
            limits.wall.as_secs()
        )));
    }
    let ended = status?;
    match got {
        Err(Error::Io(e)) => Err(Error::Io(e)),
        Err(e) if ended == Ended::Well => Err(e),
        Ok(()) if ended == Ended::Well => Ok(()),
        _ => Err(match ended {
            // What it said last may be why: no memory, or no stack.
            Ended::Killed(why) if !said.is_empty() => Error::Killed(format!("{why}: {said}")),
            Ended::Killed(why) => Error::Killed(why),
            _ if !said.is_empty() => Error::Decoder(said),
            Ended::Failed(code) => Error::Decoder(format!("it failed ({code})")),
            Ended::Well => unreachable!("handled above"),
        }),
    }
}

/// How a child ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Well,
    /// Its exit code.
    Failed(i32),
    /// Not by itself: why.
    Killed(String),
}

/// The child, on Linux: it opens its file, then shuts itself in
/// ([`confine`]).
#[cfg(unix)]
mod decoder {
    use super::{Command, Ended, File, Limits, OsString, Path, Stdio, io, program};
    use rustix::process::{Pid, Signal, kill_process};
    use std::os::fd::OwnedFd;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::Mutex;

    pub struct Decoder {
        pid: Pid,
        child: Mutex<std::process::Child>,
    }

    impl Decoder {
        pub fn start(args: &[OsString], _: &Path, _: &Limits) -> io::Result<(Self, File, File)> {
            let mut child = Command::new(program()?)
                .args(args)
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            let out = OwnedFd::from(child.stdout.take().expect("piped"));
            let err = OwnedFd::from(child.stderr.take().expect("piped"));
            Ok((
                Self {
                    pid: Pid::from_child(&child),
                    child: Mutex::new(child),
                },
                out.into(),
                err.into(),
            ))
        }

        /// Ends it, waited for or not: the watchdog calls this while
        /// another thread waits.
        pub fn kill(&self) {
            let _ = kill_process(self.pid, Signal::KILL);
        }

        pub fn wait(&self) -> io::Result<Ended> {
            let status = self.child.lock().expect("not poisoned").wait()?;
            Ok(match (status.code(), status.signal()) {
                (Some(0), _) => Ended::Well,
                (Some(code), _) => Ended::Failed(code),
                (None, Some(9)) => Ended::Killed("out of memory or killed".into()),
                (None, Some(24)) => Ended::Killed("out of CPU time".into()),
                (None, Some(n)) => Ended::Killed(format!("signal {n}")),
                (None, None) => Ended::Killed("no exit code".into()),
            })
        }
    }
}

/// The child, on Windows: started shut in, with its file open as its
/// standard input ([`koma_windows::sandbox`]).
#[cfg(windows)]
mod decoder {
    use super::{Ended, File, Limits, OsString, Path, io, program};
    use koma_windows::sandbox::{self, KILLED};

    /// How Windows ends a process past its CPU time: both seen.
    const QUOTA: [u32; 2] = [1816, 0xC000_0044];

    pub struct Decoder(sandbox::Child);

    impl Decoder {
        pub fn start(
            args: &[OsString],
            file: &Path,
            limits: &Limits,
        ) -> io::Result<(Self, File, File)> {
            let cpu = limits.cpu.as_secs().max(1);
            let file = File::open(file)?;
            let (child, pipes) = sandbox::spawn(&program()?, args, &file, limits.memory, cpu)?;
            Ok((Self(child), pipes.stdout, pipes.stderr))
        }

        pub fn kill(&self) {
            self.0.kill();
        }

        pub fn wait(&self) -> io::Result<Ended> {
            Ok(match self.0.wait()? {
                0 => Ended::Well,
                KILLED => Ended::Killed("out of memory or killed".into()),
                code if QUOTA.contains(&code) => Ended::Killed("out of CPU time".into()),
                // An error of the processor's or of Windows'.
                code if code >= 0xC000_0000 => Ended::Killed(format!("error {code:#x}")),
                code => Ended::Failed(code.cast_signed()),
            })
        }
    }
}

/// Reads the child's frames, each checked against `limits` and [`wanted`].
fn frames(
    mut r: impl Read,
    videos: bool,
    limits: &Limits,
    each: &mut impl FnMut(&str, u64, &mut dyn Read) -> io::Result<()>,
) -> Result<(), Error> {
    let bad = |why: &str| Error::Protocol(why.to_owned());
    let mut count = 0usize;
    let mut total = 0u64;
    loop {
        let mut len = [0u8; 2];
        r.read_exact(&mut len).map_err(|_| bad("no end"))?;
        let len = u16::from_le_bytes(len);
        if len == 0xFFFF {
            let mut rest = [0u8; 1];
            return match r.read(&mut rest) {
                Ok(0) => Ok(()),
                _ => Err(bad("bytes after the end")),
            };
        }
        if len == 0 || len > 4096 {
            return Err(bad("a name of a wrong length"));
        }
        let mut name = vec![0u8; len as usize];
        r.read_exact(&mut name).map_err(|_| bad("a cut name"))?;
        let name = String::from_utf8(name).map_err(|_| bad("a name that is not UTF-8"))?;
        let mut size = [0u8; 8];
        r.read_exact(&mut size).map_err(|_| bad("a cut size"))?;
        let size = u64::from_le_bytes(size);
        let Some(max) = wanted(&name, videos) else {
            return Err(Error::Protocol(format!("{name}, which was not asked for")));
        };
        count += 1;
        total = total.saturating_add(size);
        if size > max || count > limits.members || total > limits.total_bytes {
            return Err(Error::Protocol(format!("{name}, over its limits")));
        }
        let mut body = (&mut r).take(size);
        each(&name, size, &mut body).map_err(Error::Io)?;
        // Whatever `each` left unread is skipped, to the next frame.
        io::copy(&mut body, &mut io::sink()).map_err(|_| bad("a cut member"))?;
        if body.limit() != 0 {
            return Err(bad("a cut member"));
        }
    }
}

// ---- the child

/// `koma decode <format> <file> <memory> <cpu seconds> [videos | <format's arguments>]`: run by
/// [`read`], never by hand. Exit 0 when every frame and the end were sent.
pub fn child(args: &[OsString]) -> ExitCode {
    match child_run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            let _ = writeln!(io::stderr(), "{why}");
            ExitCode::from(2)
        }
    }
}

fn child_run(args: &[OsString]) -> Result<(), String> {
    let arg = |i: usize| args.get(i).and_then(|a| a.to_str());
    let format = arg(0).and_then(Format::parse).ok_or("no such format")?;
    let path = args.get(1).ok_or("no file")?;
    let memory: u64 = arg(2)
        .and_then(|a| a.parse().ok())
        .ok_or("no memory limit")?;
    let cpu: u64 = arg(3).and_then(|a| a.parse().ok()).ok_or("no CPU limit")?;
    let videos = arg(4) == Some("videos");
    let file = given(path).map_err(|e| format!("cannot open it: {e}"))?;
    confine(memory, cpu)?;
    let mut out = BufWriter::with_capacity(1 << 20, io::stdout().lock());
    match format {
        Format::SevenZ => {
            let want = |m: &sevenz::Member| -> Option<u64> {
                if m.is_dir {
                    None
                } else {
                    wanted(&m.name, videos)
                }
            };
            sevenz::read(
                BufReader::new(file),
                &sevenz::Limits::default(),
                want,
                |m, data| send(&mut out, &m.name, m.size, data),
            )
            .map_err(|e| e.to_string())?;
        }
        Format::Rar => rar(file, videos, RAR_WORKSPACE, &mut out)?,
        Format::Pdf | Format::PdfCheck => {
            // Parsed whole: hayro reads a PDF from memory.
            let mut bytes = Vec::new();
            file.take(MAX_PDF_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("cannot read it: {e}"))?;
            if bytes.len() as u64 > MAX_PDF_BYTES {
                return Err("a PDF over 4 GiB".into());
            }
            crate::pdf::pages(bytes, format == Format::PdfCheck, |name, data| {
                send(&mut out, name, data.len() as u64, &mut &data[..])
            })?;
        }
        Format::VideoFrame => {
            let number = |i: usize| -> Result<u64, String> {
                arg(i)
                    .and_then(|a| a.parse().ok())
                    .ok_or_else(|| "no video offset or length".to_owned())
            };
            let png = crate::video_frame::child_frame(&file, number(4)?, number(5)?)?;
            send(&mut out, "frame.png", png.len() as u64, &mut &png[..])
                .map_err(|e| e.to_string())?;
        }
        Format::CheckWalls => {
            let opens = File::open(path).is_ok();
            let makes = File::create("koma-sandbox-check").is_ok();
            // Where Windows' sockets cannot even start, std panics.
            let connects = std::panic::catch_unwind(|| {
                std::net::TcpStream::connect(("127.0.0.1", 9)).is_ok()
                    || std::net::UdpSocket::bind(("127.0.0.1", 0)).is_ok()
            })
            .unwrap_or(false);
            let program = if cfg!(windows) {
                r"C:\Windows\System32\whoami.exe"
            } else {
                "/bin/true"
            };
            let runs = Command::new(program).status().is_ok();
            let said = format!(
                "<x opens=\"{opens}\" makes=\"{makes}\" connects=\"{connects}\" runs=\"{runs}\"/>"
            );
            send(
                &mut out,
                "ComicInfo.xml",
                said.len() as u64,
                &mut said.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
        }
        Format::CheckHang => {
            let mut n = 0u64;
            loop {
                n = std::hint::black_box(n.wrapping_add(1));
            }
        }
        Format::CheckMemory => {
            let mut held: Vec<Vec<u8>> = Vec::new();
            loop {
                held.push(vec![1u8; 64 << 20]);
            }
        }
    }
    out.write_all(&0xFFFFu16.to_le_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| e.to_string())
}

/// The members of a RAR, in archive order. Its extractor gives no member's
/// size before its bytes, so each wanted one is held (within its limit)
/// until the extractor moves on to the next, which it does only once the
/// member's checksum has passed; the last is sent once the whole archive is.
fn rar<R: Read + io::Seek + Send + 'static>(
    file: R,
    videos: bool,
    workspace: u64,
    out: &mut impl Write,
) -> Result<(), String> {
    use std::cell::RefCell;
    use std::rc::Rc;
    let options = || {
        rars::ArchiveReadOptions::default()
            .with_max_reader_workspace_bytes(workspace)
            .with_max_member_output_bytes(crate::video::MAX_VIDEO_BYTES)
            .with_threads(1)
    };
    let archive = rars::ArchiveReader::read_reader_with_options(file, options())
        .map_err(|e| format!("not a RAR it can read: {e}"))?;
    let encoding = archive.detect_legacy_name_encoding();
    // The member being held: its name, its bytes, its limit.
    type Held = Rc<RefCell<Option<(String, Vec<u8>, u64)>>>;
    let held: Held = Rc::new(RefCell::new(None));
    struct Holding(Held);
    impl Write for Holding {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut held = self.0.borrow_mut();
            let Some((_, bytes, max)) = held.as_mut() else {
                return Ok(buf.len());
            };
            if bytes.len() as u64 + buf.len() as u64 > *max {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a member over its limit",
                ));
            }
            bytes.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut failed: Option<io::Error> = None;
    let sent = |out: &mut dyn Write, held: &Held| -> io::Result<()> {
        if let Some((name, bytes, _)) = held.borrow_mut().take() {
            send(out, &name, bytes.len() as u64, &mut bytes.as_slice())?;
        }
        Ok(())
    };
    let mut out: &mut dyn Write = out;
    let read = archive.extract_to_with_options(options(), |meta| {
        if let Err(e) = sent(&mut out, &held) {
            failed = Some(e);
            return Err(rars::Error::from(io::Error::other("cannot send")));
        }
        if !meta.is_directory {
            let name = rars::filename::decoded_name(&meta.name, meta.name_is_unicode, encoding)
                .ok()
                .and_then(|n| String::from_utf8(n.into_owned()).ok())
                .map(|n| n.replace('\\', "/"));
            if let Some(name) = name
                && let Some(max) = wanted(&name, videos)
            {
                *held.borrow_mut() = Some((name, Vec::new(), max));
            }
        }
        Ok(Box::new(Holding(held.clone())))
    });
    if let Some(e) = failed {
        return Err(e.to_string());
    }
    read.map_err(|e| e.to_string())?;
    sent(&mut out, &held).map_err(|e| e.to_string())
}

/// The most a RAR's decoder may hold: a dictionary of 4 GiB (RAR 5) or
/// more (RAR 7) is refused.
const RAR_WORKSPACE: u64 = 512 << 20;

/// For the fuzz targets only, not an API: the child's RAR reader on `bytes`
/// (its decoder held to `workspace` bytes), its frames read back by the
/// parent's reader as a book would be. Returns whether it was read.
#[doc(hidden)]
pub fn fuzz_rar(bytes: Vec<u8>, workspace: u64) -> bool {
    let mut out = Vec::new();
    let read = rar(io::Cursor::new(bytes), true, workspace, &mut out);
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    let framed = fuzz_frames(&out);
    // Whatever the child sends, the parent can read back.
    assert!(
        read.is_err() || framed,
        "the child's own frames were refused"
    );
    read.is_ok()
}

/// For the fuzz targets only, not an API: the parent's frame reader on
/// `bytes`, as if a child had sent them. Returns whether they were all
/// read; a member's bytes are never more than its frame says.
#[doc(hidden)]
pub fn fuzz_frames(bytes: &[u8]) -> bool {
    let limits = Limits {
        members: 1000,
        total_bytes: 64 << 20,
        ..Limits::default()
    };
    frames(bytes, true, &limits, &mut |_, size, data| {
        let n = io::copy(data, &mut io::sink())?;
        assert!(n <= size, "{n} bytes from a member of {size}");
        Ok(())
    })
    .is_ok()
}

/// One frame: the member's header, then exactly `size` bytes of `data`.
fn send(
    out: &mut (impl Write + ?Sized),
    name: &str,
    size: u64,
    data: &mut dyn Read,
) -> io::Result<()> {
    let name = name.as_bytes();
    if name.is_empty() || name.len() > 4096 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a name too long",
        ));
    }
    out.write_all(&(name.len() as u16).to_le_bytes())?;
    out.write_all(name)?;
    out.write_all(&size.to_le_bytes())?;
    let sent = io::copy(&mut data.take(size), out)?;
    if sent != size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a member is not the size it says",
        ));
    }
    Ok(())
}

/// The file to read: opened while it still can be.
#[cfg(unix)]
fn given(path: &std::ffi::OsStr) -> io::Result<File> {
    File::open(path)
}

/// The file to read: its standard input, opened by the parent.
#[cfg(windows)]
fn given(_: &std::ffi::OsStr) -> io::Result<File> {
    use std::os::windows::io::AsHandle;
    Ok(io::stdin().as_handle().try_clone_to_owned()?.into())
}

/// Gives up what the child was only lent to start: its limits are its
/// parent's to set, and are.
#[cfg(windows)]
fn confine(_memory: u64, _cpu: u64) -> Result<(), String> {
    koma_windows::sandbox::confine().map_err(|e| format!("cannot shut itself in: {e}"))
}

/// Shuts the child in: rlimits, then (Linux) seccomp.
#[cfg(unix)]
fn confine(memory: u64, cpu: u64) -> Result<(), String> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let cap = |r: Resource, n: u64, hard: u64| {
        setrlimit(
            r,
            Rlimit {
                current: Some(n),
                maximum: Some(hard),
            },
        )
        .map_err(|e| format!("cannot limit itself: {e}"))
    };
    cap(Resource::As, memory, memory)?;
    // Past its CPU time it gets SIGXCPU, which ends it; a second later,
    // SIGKILL.
    cap(Resource::Cpu, cpu, cpu + 1)?;
    cap(Resource::Fsize, 0, 0)?;
    cap(Resource::Core, 0, 0)?;
    #[cfg(target_os = "linux")]
    seccomp()?;
    Ok(())
}

/// Allows what decoding needs (reading, writing to the pipes, memory,
/// threads' futexes, time, signals' return) and fails anything else with
/// EPERM: no opening files, sockets, programs or signals to others.
#[cfg(target_os = "linux")]
fn seccomp() -> Result<(), String> {
    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, TargetArch};
    use std::collections::BTreeMap;
    let arch = if cfg!(target_arch = "x86_64") {
        TargetArch::x86_64
    } else if cfg!(target_arch = "aarch64") {
        TargetArch::aarch64
    } else {
        return Ok(()); // rlimits only
    };
    let mut allowed = vec![
        libc::SYS_read,
        libc::SYS_readv,
        libc::SYS_pread64,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_lseek,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_newfstatat,
        libc::SYS_statx,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_futex,
        libc::SYS_sched_yield,
        libc::SYS_getrandom,
        libc::SYS_clock_gettime,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ];
    allowed.sort_unstable();
    allowed.dedup();
    let rules: BTreeMap<i64, Vec<seccompiler::SeccompRule>> =
        allowed.into_iter().map(|s| (s, Vec::new())).collect();
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Errno(libc::EPERM as u32),
        SeccompAction::Allow,
        arch,
    )
    .map_err(|e| format!("cannot make its filter: {e}"))?;
    let program: BpfProgram = filter
        .try_into()
        .map_err(|e| format!("cannot make its filter: {e:?}"))?;
    seccompiler::apply_filter(&program).map_err(|e| format!("cannot apply its filter: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(name: &str, body: &[u8]) -> Vec<u8> {
        let mut f = (name.len() as u16).to_le_bytes().to_vec();
        f.extend(name.as_bytes());
        f.extend((body.len() as u64).to_le_bytes());
        f.extend(body);
        f
    }

    fn collect(stream: &[u8]) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let mut got = Vec::new();
        frames(stream, false, &Limits::default(), &mut |name, _, r| {
            let mut b = Vec::new();
            r.read_to_end(&mut b)?;
            got.push((name.to_owned(), b));
            Ok(())
        })?;
        Ok(got)
    }

    #[test]
    fn frames_are_read_and_checked() {
        let end = 0xFFFFu16.to_le_bytes();
        let ok = [
            frame("01.jpg", b"one"),
            frame("ComicInfo.xml", b"<x/>"),
            end.to_vec(),
        ]
        .concat();
        let got = collect(&ok).unwrap();
        assert_eq!(got[0], ("01.jpg".into(), b"one".to_vec()));
        assert_eq!(got.len(), 2);
        for (stream, why) in [
            ([frame("01.jpg", b"one")].concat(), "no end"),
            (
                [frame("run.sh", b"x"), end.to_vec()].concat(),
                "not asked for",
            ),
            (
                [frame("clip.mp4", b"x"), end.to_vec()].concat(),
                "videos not asked for",
            ),
            (frame("01.jpg", b"one")[..9].to_vec(), "cut"),
            (
                [end.to_vec(), b"x".to_vec()].concat(),
                "bytes after the end",
            ),
        ] {
            assert!(matches!(collect(&stream), Err(Error::Protocol(_))), "{why}");
        }
        // A size over the member's limit is refused before its bytes.
        let mut big = 7u16.to_le_bytes().to_vec();
        big.extend(b"big.jpg");
        big.extend((PageLimits::default().max_bytes + 1).to_le_bytes());
        assert!(matches!(collect(&big), Err(Error::Protocol(_))));
    }
}
