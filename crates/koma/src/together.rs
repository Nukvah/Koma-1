//! `koma run`: the server and the worker with one command. The worker is a
//! process of its own, as in two containers: its low priority is a
//! process's, and if the system kills it for its memory the server stays
//! up. It is started again whenever it stops, and stopped with the server.

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::pin::pin;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use tokio::process::{Child, ChildStdin, Command};

use crate::log;

/// Set for a worker `koma run` started: the server's process id.
const PARENT: &str = "KOMA_PARENT";
/// The wait before a worker is started again: twice as long each time it
/// stops soon after its start.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// A worker that ran this long was all right.
const WELL_AFTER: Duration = Duration::from_secs(300);
/// How long the worker gets to finish its job when the server stops: less
/// than the ten seconds `docker stop` waits. One killed does its job again
/// at the next start.
const STOP_WITHIN: Duration = Duration::from_secs(8);

/// The worker `koma run` keeps beside the server.
pub struct Worker {
    pub data: PathBuf,
    /// As for `koma worker`.
    pub concurrency: usize,
}

impl Worker {
    fn start(&self) -> io::Result<Child> {
        let mut command = Command::new(std::env::current_exe()?);
        command.arg("worker").arg("--data").arg(&self.data);
        if self.concurrency > 0 {
            command.args(["--concurrency", &self.concurrency.to_string()]);
        }
        if let Some(file) = log::file() {
            command.env(log::FILE, file);
        }
        command
            .env(PARENT, std::process::id().to_string())
            .stdin(lifeline())
            .kill_on_drop(true)
            .spawn()
            .inspect(|child| {
                let pid = child.id().unwrap_or_default().to_string();
                log::info("run: worker started", &[("pid", &pid)]);
            })
    }

    /// Runs the worker, again whenever it stops, until `stop`. Polled on the
    /// main thread: a worker is told when the thread that started it ends.
    pub async fn keep(&self, stop: impl Future<Output = ()>) {
        let mut stop = pin!(stop);
        let mut wait = FIRST_WAIT;
        loop {
            let started = Instant::now();
            let why = match self.start() {
                Ok(mut child) => {
                    // Kept apart: waiting for a child closes its input.
                    let line = child.stdin.take();
                    tokio::select! {
                        ended = child.wait() => said(ended),
                        () = &mut stop => return end(child, line).await,
                    }
                }
                Err(e) => format!("cannot be started: {e}"),
            };
            if started.elapsed() >= WELL_AFTER {
                wait = FIRST_WAIT;
            }
            log::error(
                "run: the worker stopped; starting it again",
                &[("why", &why), ("in_seconds", &wait.as_secs().to_string())],
            );
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = &mut stop => return,
            }
            wait = (wait * 2).min(LONGEST_WAIT);
        }
    }
}

fn said(ended: io::Result<ExitStatus>) -> String {
    ended.map_or_else(|e| e.to_string(), |s| s.to_string())
}

async fn end(mut child: Child, line: Option<ChildStdin>) {
    ask_to_stop(&child, line);
    if tokio::time::timeout(STOP_WITHIN, child.wait())
        .await
        .is_err()
    {
        log::info(
            "run: the worker's job is cut short; it is done again at the next start",
            &[],
        );
        let _ = child.kill().await;
    }
}

/// The worker's standard input. On Windows, where nothing can send it a
/// signal and it is not told when its parent ends, a pipe: closed, by the
/// server or with it, it says stop.
fn lifeline() -> std::process::Stdio {
    if cfg!(windows) {
        std::process::Stdio::piped()
    } else {
        std::process::Stdio::null()
    }
}

#[cfg(unix)]
fn ask_to_stop(child: &Child, _: Option<ChildStdin>) {
    use rustix::process::{Pid, Signal};
    if let Some(pid) = child.id().and_then(|p| Pid::from_raw(p.cast_signed())) {
        let _ = rustix::process::kill_process(pid, Signal::TERM);
    }
}

#[cfg(windows)]
fn ask_to_stop(_: &Child, line: Option<ChildStdin>) {
    drop(line);
}

/// For a worker: if `koma run` started it, it stops when that does, however
/// it ends.
#[cfg(windows)]
pub fn follow_server() -> bool {
    if std::env::var_os(PARENT).is_some() {
        std::thread::spawn(|| {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            crate::signal::stop();
        });
    }
    true
}

/// For a worker: if `koma run` started it, it stops when that does, however
/// it ends, and is the first the system stops when memory runs out. Returns
/// false if the server is gone already.
#[cfg(unix)]
pub fn follow_server() -> bool {
    use rustix::process::Signal;
    let Some(parent) = std::env::var(PARENT)
        .ok()
        .and_then(|p| p.parse::<i32>().ok())
    else {
        return true;
    };
    let _ = rustix::process::set_parent_process_death_signal(Some(Signal::TERM));
    let _ = std::fs::write("/proc/self/oom_score_adj", "500");
    rustix::process::getppid().is_some_and(|p| p.as_raw_nonzero().get() == parent)
}

/// Whether a worker (or a scan) runs on `data`: it holds the lock. Asked by
/// taking the lock for a moment, which a worker just starting waits out.
pub fn worker_runs(data: &std::path::Path) -> bool {
    let Ok(f) = std::fs::File::open(data.join("worker.lock")) else {
        return false;
    };
    matches!(f.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock))
}
