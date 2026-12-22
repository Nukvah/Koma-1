//! What stops Koma-1, and [`stop`] to do so from within.

use tokio::sync::Notify;

static STOP: Notify = Notify::const_new();
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Stops this process as a signal would: Windows asking its service to, or
/// the server its worker.
#[cfg_attr(unix, allow(dead_code))]
pub fn stop() {
    STOPPING.store(true, std::sync::atomic::Ordering::Release);
    STOP.notify_waiters();
}

/// Resolves on SIGTERM (`docker stop`), SIGINT (Ctrl-C) or [`stop`]; on
/// Windows also when its window is closed or the computer shuts down.
///
/// In a `FROM scratch` image koma runs as PID 1, where the kernel ignores
/// signals that have no handler, so this handler is what makes stopping work.
pub async fn shutdown() {
    tokio::select! {
        () = asked() => {}
        () = told() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

async fn asked() {
    let waiting = STOP.notified();
    let mut waiting = std::pin::pin!(waiting);
    // Listening first, so that a stop between the two lines is not missed.
    waiting.as_mut().enable();
    if !STOPPING.load(std::sync::atomic::Ordering::Acquire) {
        waiting.await;
    }
}

#[cfg(unix)]
async fn told() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut term) => {
            term.recv().await;
        }
        Err(_) => std::future::pending().await,
    }
}

#[cfg(windows)]
async fn told() {
    use tokio::signal::windows::{ctrl_close, ctrl_shutdown};
    match (ctrl_close(), ctrl_shutdown()) {
        (Ok(mut close), Ok(mut shutdown)) => {
            tokio::select! {
                _ = close.recv() => {}
                _ = shutdown.recv() => {}
            }
        }
        _ => std::future::pending().await,
    }
}
