//! A newer Koma-1. Once a day the server asks GitHub for the last release's
//! signed text ([`koma_update`]), and tells the admin, and nobody else, if it
//! is newer. Nothing is sent but the request itself, and nothing is ever
//! installed without a person: from Docker, the page says how; installed by
//! the Windows installer, the server downloads the new installer when the
//! admin asks, checks it, and leaves it for the icon by the clock, which asks
//! the person at the computer and starts it (`crates/koma-tray`).
//!
//! `--update-check off` (or `/updates`) turns the looking off.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Extension;
use axum::extract::{Path as UrlPath, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{Html, IntoResponse, Response};
use koma_update::{Sum, Update};

use crate::accounts::now;
use crate::auth::{Viewer, admin_only, field, form, safe_next, see_other};
use crate::log;
use crate::serve::{AppState, Failure, query_value};

/// Where Koma-1's releases are.
pub const RELEASES: &str = "https://github.com/Nukvah/Koma-1/releases";
/// The version this is.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Between two looks, in seconds, however often Koma-1 is started.
const EVERY: i64 = 86_400;
/// The first look: not in the way of the start.
const FIRST: Duration = Duration::from_secs(20);
/// How often it is seen whether a look is due.
const TICK: Duration = Duration::from_secs(3600);

// Kept in accounts.db, by `Accounts::setting`.
/// `off`, or not there.
const CHECK: &str = "update-check";
/// The last release's signed text.
const SEEN: &str = "update-seen";
/// When it was last looked for, in unix seconds.
const LOOKED: &str = "update-looked";
/// The version whose note the admin hid.
const HIDDEN: &str = "update-hidden";

/// What the admin's pages say of a newer version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub version: String,
    /// The library pages say nothing of it.
    pub hidden: bool,
}

/// How far an update is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    None,
    /// Its installer comes in: this many bytes so far.
    Downloading(u64),
    /// It waits for the person at the computer.
    Ready,
    /// It could not be had: why.
    Failed(String),
}

impl Step {
    pub fn name(&self) -> &'static str {
        match self {
            Step::None => "none",
            Step::Downloading(_) => "downloading",
            Step::Ready => "ready",
            Step::Failed(_) => "failed",
        }
    }
}

/// What is known now.
#[derive(Clone, Debug, Default)]
pub struct Now {
    /// Turned off by the admin.
    pub off: bool,
    /// The newer version, with its signed text.
    pub newer: Option<(Update, String)>,
    /// When it was last looked for.
    pub looked: Option<i64>,
    /// Why the last look came to nothing.
    pub failed: Option<String>,
    hidden: Option<String>,
    pub step: Step,
}

/// Looking for updates, and fetching one.
#[derive(Clone)]
pub struct Updates {
    inner: Arc<Inner>,
}

struct Inner {
    /// `--update-check`.
    allowed: bool,
    /// Where an installer is left for the icon; `None` if this Koma-1 was
    /// not installed by one.
    folder: Option<PathBuf>,
    releases: String,
    keys: Vec<[u8; 32]>,
    current: String,
    now: Mutex<Now>,
}

impl Updates {
    pub fn new(allowed: bool, folder: Option<PathBuf>) -> Self {
        Self::from(allowed, folder, RELEASES, koma_update::KEYS, CURRENT)
    }

    /// With releases, keys and a version of one's own: for tests.
    pub fn from(
        allowed: bool,
        folder: Option<PathBuf>,
        releases: &str,
        keys: &[[u8; 32]],
        current: &str,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                // Without a key, no release could be believed.
                allowed: allowed && !keys.is_empty(),
                folder,
                releases: releases.to_owned(),
                keys: keys.to_vec(),
                current: current.to_owned(),
                now: Mutex::default(),
            }),
        }
    }

    /// Whether it may look at all (`--update-check`).
    pub fn allowed(&self) -> bool {
        self.inner.allowed
    }

    /// Whether it can run a new installer (on Windows).
    pub fn installs(&self) -> bool {
        self.inner.folder.is_some()
    }

    pub fn current(&self) -> &str {
        &self.inner.current
    }

    fn lock(&self) -> MutexGuard<'_, Now> {
        self.inner
            .now
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn now(&self) -> Now {
        self.lock().clone()
    }

    /// For the admin's pages.
    pub fn notice(&self) -> Option<Notice> {
        let now = self.lock();
        let version = now.newer.as_ref()?.0.version.to_string();
        Some(Notice {
            hidden: now.hidden.as_ref() == Some(&version),
            version,
        })
    }

    /// `text` as an update newer than this Koma-1; `None`: it is not newer.
    fn read(&self, text: &str) -> Result<Option<Update>, String> {
        let update = Update::read(text, &self.inner.keys)?;
        Ok(update.newer_than(&self.inner.current).then_some(update))
    }

    /// Takes up what accounts.db keeps: another server on the same data may
    /// have changed it.
    pub async fn load(&self, state: &AppState) -> Result<(), Failure> {
        let kept = state
            .accounts(|a| {
                Ok([
                    a.setting(CHECK)?,
                    a.setting(SEEN)?,
                    a.setting(LOOKED)?,
                    a.setting(HIDDEN)?,
                ])
            })
            .await?;
        let [check, seen, looked, hidden] = kept;
        let newer = seen
            .filter(|_| self.allowed())
            .and_then(|text| Some((self.read(&text).ok()??, text)));
        let mut now = self.lock();
        now.off = check.as_deref() == Some("off");
        now.looked = looked.and_then(|t| t.parse().ok());
        now.newer = newer.filter(|_| !now.off);
        now.hidden = hidden;
        Ok(())
    }

    /// Looks for a newer version now. Why it could not is in [`Now::failed`].
    pub async fn look(&self, state: &AppState) -> Result<(), Failure> {
        let updates = self.clone();
        let found = tokio::task::spawn_blocking(move || {
            let text = updates.last_release()?;
            if let Some(text) = &text {
                updates.read(text)?;
            }
            Ok::<_, String>(text)
        })
        .await
        .map_err(|_| Failure::Internal("task failed".into()))?;
        let text = match found {
            Ok(text) => text,
            Err(why) => {
                let known = self.lock().failed.replace(why.clone());
                // Once, not every hour a server without the internet runs.
                if known.as_ref() != Some(&why) {
                    log::info("update: cannot look for a newer version", &[("why", &why)]);
                }
                return Ok(());
            }
        };
        state
            .accounts(move |a| {
                match &text {
                    Some(text) => a.set_setting(SEEN, text)?,
                    None => a.remove_setting(SEEN)?,
                }
                Ok(a.set_setting(LOOKED, &now().to_string())?)
            })
            .await?;
        self.lock().failed = None;
        self.load(state).await
    }

    /// The last release's signed text; `None`: nothing is released yet.
    fn last_release(&self) -> Result<Option<String>, String> {
        let url = format!(
            "{}/latest/download/{}",
            self.inner.releases,
            koma_update::FILE
        );
        let Some(mut body) = get(&url)? else {
            return Ok(None);
        };
        let mut text = String::new();
        body.by_ref()
            .take(koma_update::MAX_TEXT)
            .read_to_string(&mut text)
            .map_err(|e| format!("GitHub's answer broke off: {e}"))?;
        Ok(Some(text))
    }

    /// Starts to download the newer installer, unless one is on its way.
    /// False: there is nothing to download, or nothing to run it.
    fn start(&self) -> bool {
        let Some(folder) = self.inner.folder.clone() else {
            return false;
        };
        let mut now = self.lock();
        let Some((update, text)) = now.newer.clone() else {
            return false;
        };
        if matches!(now.step, Step::Downloading(_)) {
            return true;
        }
        now.step = Step::Downloading(0);
        drop(now);
        let updates = self.clone();
        tokio::task::spawn_blocking(move || {
            let step = match updates.fetch(&folder, &update, &text) {
                Ok(()) => {
                    let version = update.version.to_string();
                    log::info(
                        "update: downloaded, for the icon to install",
                        &[("version", &version)],
                    );
                    Step::Ready
                }
                Err(why) => {
                    log::error("update: not downloaded", &[("why", &why)]);
                    clear(&folder);
                    Step::Failed(why)
                }
            };
            updates.lock().step = step;
        });
        true
    }

    /// Downloads the installer of `update` into `folder`. The signed text
    /// goes in last: with it there, the installer is whole.
    fn fetch(&self, folder: &Path, update: &Update, text: &str) -> Result<(), String> {
        let disk = |e: io::Error| format!("it could not be saved: {e}");
        clear(folder);
        fs::create_dir_all(folder).map_err(disk)?;
        let name = update.installer();
        let url = format!(
            "{}/download/v{}/{name}",
            self.inner.releases, update.version
        );
        let mut body = get(&url)?.ok_or("GitHub does not have it")?;
        let part = folder.join("part");
        let mut out = fs::File::create(&part).map_err(disk)?;
        let mut sum = Sum::default();
        let mut buf = vec![0; 64 << 10];
        loop {
            let n = body
                .read(&mut buf)
                .map_err(|e| format!("the download broke off: {e}"))?;
            if n == 0 {
                break;
            }
            sum.add(&buf[..n]);
            if sum.size > update.size {
                break;
            }
            out.write_all(&buf[..n]).map_err(disk)?;
            self.lock().step = Step::Downloading(sum.size);
        }
        if !sum.is(update) {
            return Err(
                "what came is not the file Koma-1's makers signed, so it was deleted".into(),
            );
        }
        out.sync_all().map_err(disk)?;
        drop(out);
        crate::system::rename(&part, folder.join(name)).map_err(disk)?;
        fs::write(&part, text).map_err(disk)?;
        crate::system::rename(&part, folder.join(koma_update::FILE)).map_err(disk)
    }

    /// At the start: an update downloaded before still waits, unless it is
    /// this version by now.
    fn take_up(&self) {
        let Some(folder) = &self.inner.folder else {
            return;
        };
        let waits = fs::read_to_string(folder.join(koma_update::FILE))
            .is_ok_and(|text| matches!(self.read(&text), Ok(Some(_))));
        if waits {
            self.lock().step = Step::Ready;
        } else {
            clear(folder);
        }
    }
}

/// Empties the folder an update waits in.
fn clear(folder: &Path) {
    // The text first: without it the icon sees no update.
    let _ = crate::system::remove_file(folder.join(koma_update::FILE));
    for f in fs::read_dir(folder).into_iter().flatten().flatten() {
        if let Err(e) = crate::system::remove_file(f.path()) {
            log::error("update: a file stays", &[("error", &e.to_string())]);
        }
    }
}

/// What `url` answers with; `None`: it has nothing there.
fn get(url: &str) -> Result<Option<impl Read + use<>>, String> {
    #[expect(
        deprecated,
        reason = "it lacks post-quantum key exchange, which keeps secrets: a release has none"
    )]
    let crypto = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(crypto))
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        // Through every redirect too. (Tests have a server of their own.)
        .https_only(url.starts_with("https:"))
        .http_status_as_error(false)
        // No version: it is nobody's business who is behind.
        .user_agent("Koma-1")
        .timeout_resolve(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .build()
        .new_agent();
    let answer = agent
        .get(url)
        .call()
        .map_err(|e| format!("GitHub cannot be reached: {e}"))?;
    match answer.status().as_u16() {
        200 => Ok(Some(answer.into_body().into_reader())),
        404 => Ok(None),
        other => Err(format!("GitHub answered with an error ({other})")),
    }
}

/// Looks once a day, for as long as the server runs.
pub async fn keep_looking(state: AppState) {
    let updates = state.updates().clone();
    if !updates.allowed() {
        return;
    }
    updates.take_up();
    // A database that cannot be read is told of elsewhere.
    let _ = updates.load(&state).await;
    tokio::time::sleep(FIRST).await;
    loop {
        if updates.load(&state).await.is_ok() {
            let known = updates.now();
            // A clock set back does not stop it.
            let due = known
                .looked
                .is_none_or(|t| !(0..EVERY).contains(&(now() - t)));
            if due && !known.off {
                let _ = updates.look(&state).await;
            }
        }
        tokio::time::sleep(TICK).await;
    }
}

// The admin's page.

/// `GET /updates[?done=…]`.
pub async fn page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Html<String>, Failure> {
    use crate::ui::{assets, settings::Here, updates};
    admin_only(&me, "see the updates")?;
    let done = match query_value(q.as_deref(), "done").as_deref() {
        Some("installed") => Some(format!(
            "Koma-1 is updated: this is version {}.",
            state.updates().current()
        )),
        Some("on") => Some("Koma-1 looks for a newer version once a day.".to_owned()),
        Some("off") => Some("Koma-1 no longer looks for newer versions.".to_owned()),
        _ => None,
    };
    let u = state.updates();
    let main = updates::page(&updates::Page {
        current: u.current(),
        allowed: u.allowed(),
        installs: u.installs(),
        now: &u.now(),
        done: done.as_deref(),
    });
    let head = maud::html! { script type="module" src=(assets::updates_js_url()) {} };
    Ok(Html(
        crate::admin::settings_page(&state, &me, Here::Updates, head, main).await?,
    ))
}

/// `GET /updates/state`: the version, and how far an update is.
pub async fn state(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    admin_only(&me, "see the updates")?;
    let now = state.updates().now();
    let json = serde_json::json!({
        "version": state.updates().current(),
        "step": now.step.name(),
        "percent": percent(&now),
    });
    Ok((
        [
            (CONTENT_TYPE, "application/json"),
            (CACHE_CONTROL, "no-store"),
        ],
        json.to_string(),
    )
        .into_response())
}

/// How much of the installer is there, of 100.
pub fn percent(now: &Now) -> u64 {
    match (&now.step, &now.newer) {
        (Step::Downloading(at), Some((u, _))) => (at * 100).checked_div(u.size).unwrap_or(0),
        _ => 0,
    }
}

/// `POST /updates/look`, `on`, `off`, `hide` (a version's note) and
/// `install` (on Windows: downloads it, and the icon asks).
pub async fn act(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(action): UrlPath<String>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "update Koma-1")?;
    let updates = state.updates();
    let f = form(&body);
    let to = match action.as_str() {
        "look" if updates.allowed() => {
            updates.look(&state).await?;
            "/updates".to_owned()
        }
        "on" | "off" => {
            let off = action == "off";
            state
                .accounts(move |a| {
                    if off {
                        a.set_setting(CHECK, "off")?;
                    } else {
                        a.remove_setting(CHECK)?;
                    }
                    Ok(())
                })
                .await?;
            updates.load(&state).await?;
            format!("/updates?done={action}")
        }
        "hide" => {
            let version = field(&f, "version").chars().take(32).collect::<String>();
            state
                .accounts(move |a| Ok(a.set_setting(HIDDEN, &version)?))
                .await?;
            updates.load(&state).await?;
            safe_next(Some(field(&f, "back")))
        }
        "install" if updates.start() => "/updates".to_owned(),
        _ => return Err(Failure::NotFound),
    };
    Ok(see_other(&to))
}
