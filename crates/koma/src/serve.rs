//! `koma serve`: the HTTP server. It reads the catalogue (read-only) and the
//! bytes of pages, straight from their archive or the blob store: nothing
//! is decompressed or resized at request time. The only thing it writes is
//! its own accounts.db ([`crate::accounts`]). Every request but page
//! images, assets, the health check and the ways in needs an account
//! ([`crate::auth`]), and sees only the libraries it may.
//!
//! | Route | |
//! |---|---|
//! | `GET /` | the default library (or the first): its series and collections |
//! | `GET /l/{folder}` | a library: its series and collections |
//! | `GET /recent` | what the account read lately, and what came in lately |
//! | `GET /collections?l=…` | the collections of a library, or of every library |
//! | `GET /settings`, `POST /settings` | the libraries and their settings; a change is queued for the worker |
//! | `GET /signin`, `POST /signin`, `POST /signout` | signing in and out |
//! | `GET /setup`, `POST /setup` | the first account, the admin |
//! | `GET /join/{token}`, `POST /join/{token}` | a sign-in link: choose a password |
//! | `GET /account`, `POST /account/…` | one's own account: password, devices, passkeys |
//! | `GET /users`, `POST /users/…` | accounts (the admin's) |
//! | `POST /passkey/…` | adding a passkey, signing in with one |
//! | `POST /kept` | what an account keeps: reading positions, reader settings |
//! | `GET /search?q=…&l=…&k=…` | search results, in every library or one |
//! | `GET /search/quick?q=…&l=…` | the quick search panel's results |
//! | `POST /search/recent` | keep a recent search, or forget them |
//! | `GET /a/koma.{hash}.css`, `/a/scroll.{hash}.js` | the stylesheet and the library script, cached for a year |
//! | `GET /s/{id}` | a series: its books |
//! | `GET /r/{book}/{n}` | the reader, page `n` (1-based) |
//! | `GET /r/{book}?n=…` | the page number typed in the reader (without its script) |
//! | `GET /r/{book}/end` | the end of a volume: the next one |
//! | `GET /e/{book}/{n}` | an EPUB, chapter `n` (1-based) |
//! | `GET /b/{book}` | the book's pages and their variants, for the reader's script |
//! | `GET /d/{book}` | the book's original file (a photo folder as a stored ZIP) |
//! | `GET /p/{hash}.{ext}` | a page's bytes, cached for a year |
//! | `GET /p/{hash}.{width}.v{version}.{format}` | a page variant (`jpg` or `webp`), cached for a year |
//! | `GET /updates`, `POST /updates/…` | the newer Koma-1 there is (the admin's) |
//! | `GET /healthz` | health check |

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::{Path as UrlPath, RawQuery, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_RANGE, CONTENT_SECURITY_POLICY,
    CONTENT_TYPE, ETAG, IF_NONE_MATCH, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::routing::post;
use axum::{Extension, Router};
use tokio::net::TcpListener;

use crate::accounts::Accounts;
use crate::auth::Viewer;
use crate::blobs::BlobStore;
use crate::catalog::{self, Catalog};
use crate::cli::Paths;
use crate::libraries::{self, Library};
use crate::ui::icons::Icon;
use crate::ui::parts::Tone;
use crate::{admin, auth, curate, download, kept, log, signal, ui};

/// What every request handler shares. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

struct Inner {
    library: PathBuf,
    /// The data folder (`/data`).
    data: PathBuf,
    blobs: BlobStore,
    db: PathBuf,
    /// Idle read-only connections; one is opened whenever none is free.
    idle: Mutex<Vec<Catalog>>,
    /// accounts.db, and idle connections to it.
    accounts: PathBuf,
    accounts_idle: Mutex<Vec<Accounts>>,
    auth: auth::Config,
    setup_code: OnceLock<String>,
    /// Where uploads wait for the worker, and those being written.
    staging: crate::staging::Staging,
    upload_busy: crate::upload::Busy,
    updates: crate::update::Updates,
}

impl AppState {
    pub fn new(paths: &Paths) -> Self {
        Self::with_auth(paths, auth::Config::default())
    }

    /// With sign-in through a proxy as `auth` says.
    pub fn with_auth(paths: &Paths, auth: auth::Config) -> Self {
        Self::with_updates(paths, auth, crate::update::Updates::new(false, None))
    }

    /// And looking for updates as `updates` says.
    pub fn with_updates(
        paths: &Paths,
        auth: auth::Config,
        updates: crate::update::Updates,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                library: paths.library.clone(),
                data: paths.data.clone(),
                blobs: BlobStore::new(&paths.data),
                db: paths.data.join("koma.db"),
                idle: Mutex::new(Vec::new()),
                accounts: paths.data.join("accounts.db"),
                accounts_idle: Mutex::new(Vec::new()),
                auth,
                setup_code: OnceLock::new(),
                staging: crate::staging::Staging::new(&paths.data),
                upload_busy: crate::upload::Busy::default(),
                updates,
            }),
        }
    }

    /// The data folder: the upload log is in it.
    pub(crate) fn data_dir(&self) -> &Path {
        &self.inner.data
    }

    /// The data folder.
    pub(crate) fn data(&self) -> &std::path::Path {
        &self.inner.data
    }

    pub(crate) fn staging(&self) -> &crate::staging::Staging {
        &self.inner.staging
    }

    pub(crate) fn upload_busy(&self) -> &crate::upload::Busy {
        &self.inner.upload_busy
    }

    pub fn updates(&self) -> &crate::update::Updates {
        &self.inner.updates
    }

    pub(crate) fn auth(&self) -> &auth::Config {
        &self.inner.auth
    }

    pub(crate) fn setup_code(&self, make: impl FnOnce() -> String) -> String {
        self.inner.setup_code.get_or_init(make).clone()
    }

    /// Runs `f` with an accounts.db connection on a blocking thread.
    pub(crate) async fn accounts<T, F>(&self, f: F) -> Result<T, Failure>
    where
        T: Send + 'static,
        F: FnOnce(&Accounts) -> Result<T, Failure> + Send + 'static,
    {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            let inner = &state.inner;
            let conn = inner
                .accounts_idle
                .lock()
                .ok()
                .and_then(|mut idle| idle.pop());
            let conn = match conn {
                Some(c) => c,
                None => {
                    if let Some(dir) = inner.accounts.parent() {
                        std::fs::create_dir_all(dir)
                            .map_err(|e| Failure::Internal(format!("data folder: {e}")))?;
                    }
                    Accounts::open(&inner.accounts)
                        .map_err(|e| Failure::of(e, |e| format!("accounts.db: {e}")))?
                }
            };
            let result = f(&conn);
            if let Err(Failure::Internal(_)) = result
                && let Err(e) = conn.check()
                && crate::schema::mismatch(&e).is_some()
            {
                return Err(e.into());
            }
            if let Ok(mut idle) = inner.accounts_idle.lock() {
                idle.push(conn);
            }
            result
        })
        .await
        .map_err(|_| Failure::Internal("task failed".into()))?
    }

    /// Runs `f` with a catalogue connection on a blocking thread.
    pub(crate) async fn query<T, F>(&self, f: F) -> Result<T, Failure>
    where
        T: Send + 'static,
        F: FnOnce(&Catalog) -> Result<T, Failure> + Send + 'static,
    {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            let inner = &state.inner;
            let catalog = inner.idle.lock().ok().and_then(|mut idle| idle.pop());
            let catalog = match catalog {
                Some(c) => c,
                None if !inner.db.exists() => return Err(Failure::NotScanned),
                None => Catalog::open_read_only(&inner.db)?,
            };
            let result = f(&catalog);
            // Upgraded (or put back) under this connection: not kept, and
            // the answer says which.
            if let Err(Failure::Internal(_)) = result
                && let Err(e) = catalog.check()
                && crate::schema::mismatch(&e).is_some()
            {
                return Err(e.into());
            }
            if let Ok(mut idle) = inner.idle.lock() {
                idle.push(catalog);
            }
            result
        })
        .await
        .map_err(|_| Failure::Internal("task failed".into()))?
    }
}

/// Why a request could not be answered.
pub enum Failure {
    NotFound,
    NotScanned,
    /// A database of another version of Koma-1: one the worker is still to
    /// upgrade, or one from a newer version.
    Schema(crate::schema::Mismatch),
    /// Too many passwords to check at once.
    Busy,
    /// Signed in, but not allowed: why, for the refusal page.
    Forbidden(String),
    Internal(String),
}

impl From<catalog::Error> for Failure {
    fn from(e: catalog::Error) -> Self {
        Failure::of(e, |e| e.to_string())
    }
}

impl Failure {
    /// What `e` comes to; `says` words it for the log.
    fn of(e: catalog::Error, says: impl FnOnce(&catalog::Error) -> String) -> Self {
        match crate::schema::mismatch(&e) {
            // Made a moment ago, and still empty.
            Some(m) if m.have == 0 => Failure::NotScanned,
            Some(m) => Failure::Schema(m),
            None => Failure::Internal(says(&e)),
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Failure::NotFound => (
                StatusCode::NOT_FOUND,
                Html(crate::ui::gate::problem(
                    "Not found",
                    "There is nothing here: it may have been moved, renamed or deleted, or the link is wrong.",
                    Icon::Search,
                    Tone::Nothing,
                )),
            )
                .into_response(),
            Failure::NotScanned => (
                StatusCode::SERVICE_UNAVAILABLE,
                Html(crate::ui::gate::problem(
                    "Not ready yet",
                    "The library is being made ready: try again in a moment. If this stays, the worker is not running: start Koma-1 with koma run, or koma worker beside koma serve.",
                    Icon::Clock,
                    Tone::Retry,
                )),
            )
                .into_response(),
            Failure::Schema(m) => {
                let (title, text) = if m.newer() {
                    (
                        "Koma-1 is older than its library",
                        "A newer Koma-1 upgraded this library, and this older one cannot read it. Nothing has been changed. Start the newer version again, or restore the backup it made before the upgrade.",
                    )
                } else {
                    (
                        "Upgrading the library",
                        "Koma-1 was updated and is upgrading its library, which is soon done. If this stays, the worker (koma worker) is not running, or its log says why it stopped.",
                    )
                };
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(CACHE_CONTROL, "no-store")],
                    Html(crate::ui::gate::problem(title, text, Icon::Clock, Tone::Retry)),
                )
                    .into_response()
            }
            Failure::Busy => (
                StatusCode::SERVICE_UNAVAILABLE,
                [(axum::http::header::RETRY_AFTER, "10")],
                Html(crate::ui::gate::problem(
                    "Too many sign-ins at once",
                    "The server is checking as many passwords as it can. Wait a moment, then try again.",
                    Icon::Clock,
                    Tone::Retry,
                )),
            )
                .into_response(),
            Failure::Forbidden(why) => {
                (StatusCode::FORBIDDEN, Html(crate::ui::gate::refusal(&why))).into_response()
            }
            Failure::Internal(e) => {
                log::error("serve: request failed", &[("error", &e)]);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Html(crate::ui::gate::problem(
                        "Something went wrong",
                        "The server could not answer this. Try again; if it keeps happening, the server's log says why.",
                        Icon::TriangleAlert,
                        Tone::Wrong,
                    )),
                )
                    .into_response()
            }
        }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(library))
        .route("/l/{folder}", get(named_library))
        .route("/recent", get(recent))
        .route("/collections", get(collections))
        .route("/settings", get(admin::menu_page))
        .route(
            "/libraries",
            get(admin::libraries_page).post(admin::settings_save),
        )
        .route("/appearance", get(admin::appearance_page))
        .route(
            "/reading",
            get(admin::reading_page).post(admin::reading_save),
        )
        .route("/reading/reset", post(admin::reading_reset))
        .route("/signin", get(auth::signin_page).post(auth::signin))
        .route("/signout", post(auth::signout))
        .route("/setup", get(auth::setup_page).post(auth::setup))
        .route(
            "/libraries/new",
            get(admin::new_library_page).post(admin::new_library),
        )
        .route("/libraries/remove", post(admin::remove_library))
        .route(
            "/takeout",
            get(admin::takeout_page).post(admin::takeout_make),
        )
        .route("/takeout/remove", post(admin::takeout_remove))
        .route("/takeout/restore", post(crate::upload::restore))
        .route("/takeout/{id}/{n}", get(admin::takeout_chunk))
        .route("/join/{token}", get(auth::join_page).post(auth::join))
        .route("/account", get(admin::account_page))
        .route("/account/password", post(admin::account_password))
        .route("/account/signout", post(admin::account_signout))
        .route("/account/passkey", post(admin::account_passkey))
        .route("/users", get(admin::users_page))
        .route("/users/add", post(admin::users_add))
        .route("/users/role", post(admin::users_role))
        .route("/users/link", post(admin::users_link))
        .route("/users/remove", post(admin::users_remove))
        .route("/users/handover", post(admin::users_handover))
        .route("/passkey/new", post(auth::passkey_new))
        .route("/passkey/add", post(auth::passkey_add))
        .route("/passkey/signin/begin", post(auth::passkey_signin_begin))
        .route("/passkey/signin/finish", post(auth::passkey_signin_finish))
        .route("/kept", post(admin::kept_save))
        .route("/theme", post(crate::ui::theme::save))
        .route("/organise", post(curate::organise))
        .route("/marked/undo", post(curate::marked_undo))
        .route("/move", get(curate::move_page).post(curate::move_apply))
        .route("/many", post(curate::many))
        .route(
            "/many/move",
            get(curate::many_move_page).post(curate::many_move_apply),
        )
        .route(
            "/details",
            get(curate::details_page).post(curate::details_save),
        )
        .route("/trash", get(curate::trash_page).post(curate::trash_action))
        .route(
            "/naming",
            get(crate::rename::naming_page).post(crate::rename::naming_apply),
        )
        .route(
            "/fixup",
            get(crate::rename::fixup_page).post(crate::rename::fixup_apply),
        )
        .route("/jobs", get(curate::jobs_page))
        .route("/jobs/events", get(curate::job_events))
        .route("/jobs/converter", post(crate::optimise::converter_settings))
        .route("/jobs/copies", post(crate::optimise::retry_copies))
        .route(
            "/convert",
            get(crate::optimise::convert_page).post(crate::optimise::convert_apply),
        )
        .route("/storage", get(crate::storage::storage_page))
        .route("/storage/free", post(crate::storage::free))
        .route("/storage/keep", post(crate::storage::keep))
        .route("/updates", get(crate::update::page))
        .route("/updates/state", get(crate::update::state))
        .route("/updates/{action}", post(crate::update::act))
        .route("/convert/preview", get(crate::optimise::preview_ready))
        .route("/convert/preview/part", get(crate::optimise::preview_bytes))
        .route("/jobs/{id}/{action}", post(curate::job_action))
        .route("/add", get(crate::upload::add_page))
        .route("/uploads", get(crate::upload::log_page))
        .route("/up", post(crate::upload::start))
        .route("/up/plan", post(crate::upload::plan))
        .route("/up/commit", post(crate::upload::commit))
        .route(
            "/up/{id}",
            get(crate::upload::status)
                .patch(crate::upload::append)
                .delete(crate::upload::cancel),
        )
        .route("/up/{id}/m", axum::routing::put(crate::upload::member))
        .route("/up/{id}/done", post(crate::upload::finish))
        .route("/search", get(search))
        .route("/search/quick", get(search_quick))
        .route("/search/recent", post(search_recent))
        .route("/a/{file}", get(stylesheet))
        .route("/s/{id}", get(series))
        .route("/r/{book}", get(reader_at))
        .route("/r/{book}/end", get(finished))
        .route("/r/{book}/{page}", get(reader))
        .route("/e/{book}/{chapter}", get(epub_chapter))
        .route("/d/{book}", get(download))
        .route("/d/s/{series}", get(download_series))
        .route("/b/{book}", get(book_json))
        .route("/p/{file}", get(page_bytes))
        .route("/v/{file}", get(video_bytes))
        .route("/healthz", get(healthz))
        .fallback(not_found)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::gate,
        ))
        .with_state(state)
}

/// Every library the viewer may see, with the settings changed in the UI.
fn libraries_for(c: &Catalog, me: &Viewer) -> Result<Vec<Library>, Failure> {
    Ok(Library::all(c.library_keys()?, &c.library_settings()?)
        .into_iter()
        .filter(|l| l.visible_to(me.id))
        .collect())
}

/// A series, if the viewer may see it.
fn series_for(c: &Catalog, me: &Viewer, id: i64) -> Result<catalog::Series, Failure> {
    c.series_by_id(id)?
        .filter(|s| me.sees(&s.path))
        .ok_or(Failure::NotFound)
}

/// A book and its series, if the viewer may see them.
fn book_for(
    c: &Catalog,
    me: &Viewer,
    id: i64,
) -> Result<(catalog::Book, catalog::Series), Failure> {
    let book = c.book(id)?.ok_or(Failure::NotFound)?;
    let series = series_for(c, me, book.series_id)?;
    Ok((book, series))
}

/// Any address that is no page: the not-found page, with the way home.
async fn not_found() -> Failure {
    Failure::NotFound
}

/// `GET /healthz`: 200 if pages can be answered, else 503 and why. A new
/// server with no catalogue yet is well: it answers the setup page.
async fn healthz(State(state): State<AppState>) -> Response {
    let checked = match state.accounts(|a| Ok(a.check()?)).await {
        Ok(()) => state.query(|c| Ok(c.check()?)).await,
        Err(e) => Err(e),
    };
    let (status, says) = match checked {
        Ok(()) | Err(Failure::NotScanned) => (StatusCode::OK, "ok\n".to_owned()),
        Err(Failure::Schema(m)) => (StatusCode::SERVICE_UNAVAILABLE, format!("{m}\n")),
        Err(f) => {
            if let Failure::Internal(e) = f {
                log::error("serve: not healthy", &[("error", &e)]);
            }
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "the databases cannot be read: see the server's log\n".to_owned(),
            )
        }
    };
    (status, [(CACHE_CONTROL, "no-store")], says).into_response()
}

/// `GET /`: the first library with something in it (the default library
/// first), as [`named_library`] shows it.
async fn library(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    let ask = ask_of(query.as_deref())?;
    let notice = library_notice(&state, &me).await?;
    let reading = reading_of(&state, &me).await?;
    let note = done_note(&state, &me, query.as_deref()).await;
    let admin = me.is_admin();
    let page = state
        .query(move |c| {
            let libraries = libraries_for(c, &me)?;
            if libraries.is_empty() {
                // No library at all yet: the admin makes the first one
                // (setup's second step).
                if admin && Library::all(c.library_keys()?, &c.library_settings()?).is_empty() {
                    return Ok(None);
                }
                return Ok(Some(Html(ui::library::no_library(&me))));
            }
            // The first library with something in it; if none has, the
            // first, empty, with its Add files.
            let at = libraries.iter().position(|l| l.series > 0).unwrap_or(0);
            shelf(
                c,
                &me,
                &libraries,
                at,
                &ask,
                &reading,
                notice.as_deref(),
                note.as_ref(),
            )
            .map(Some)
        })
        .await;
    let page = match page {
        Err(Failure::NotScanned) if admin => None,
        other => other?,
    };
    Ok(match page {
        None => crate::auth::see_other("/libraries/new"),
        Some(page) => page.into_response(),
    })
}

/// How a change made from a library page went (`?done=<op>`).
async fn done_note(state: &AppState, me: &Viewer, query: Option<&str>) -> Option<ui::series::Note> {
    let op = query_value(query, "done")?.parse().ok()?;
    curate::outcome(state, me, op).await
}

/// What a library page asks for (see [`ui::library::Ask`]); a value it
/// does not have is no page.
fn ask_of(query: Option<&str>) -> Result<ui::library::Ask, Failure> {
    ui::library::Ask::parse(|k| query_value(query, k)).ok_or(Failure::NotFound)
}

/// The account's reading positions: `(book, EPUB, page or chapter, when)`.
async fn reading_of(
    state: &AppState,
    me: &Viewer,
) -> Result<std::sync::Arc<Vec<(i64, bool, i64, i64)>>, Failure> {
    let id = me.id;
    Ok(std::sync::Arc::new(
        state.accounts(move |a| Ok(a.reading(id)?)).await?,
    ))
}

/// Leave to check or hash a password, once there is room for it.
pub(crate) async fn password_turn() -> Result<crate::password::Turn, Failure> {
    crate::password::turn().await.ok_or(Failure::Busy)
}

/// What to say while no worker runs: nothing added or changed is taken up.
pub(crate) fn worker_notice(state: &AppState, me: &Viewer) -> Option<String> {
    if crate::together::worker_runs(state.data()) {
        return None;
    }
    let what = "The worker is not running: books added and changes made wait until it does.";
    Some(if me.is_admin() {
        format!(
            "{what} Start Koma-1 with <code>koma run</code>, or <code>koma worker</code> beside \
             <code>koma serve</code>; if it should be running, the server's log says why it stopped."
        )
    } else {
        format!("{what} The admin can start it.")
    })
}

/// What a library page says above its books: a guest's own notice first.
async fn library_notice(state: &AppState, me: &Viewer) -> Result<Option<String>, Failure> {
    let own = guest_notice(state, me).await?;
    let guest = me.role == crate::accounts::Role::Guest;
    Ok(own.or_else(|| {
        // A guest adds and changes nothing.
        (!guest).then(|| worker_notice(state, me)).flatten()
    }))
}

/// For a guest whose private libraries went to the trash when it was made
/// one: what it is told on `/` and `/account` (see [`crate::ui::settings::demotion_notice`]).
pub(crate) async fn guest_notice(state: &AppState, me: &Viewer) -> Result<Option<String>, Failure> {
    if me.role != crate::accounts::Role::Guest {
        return Ok(None);
    }
    let id = me.id;
    let d = state.accounts(move |a| Ok(a.demotion(id)?)).await?;
    Ok(d.and_then(|d| crate::ui::settings::demotion_notice(&d, crate::accounts::now())))
}

/// `GET /l/<folder>`: one library, as a grid of covers (its collections as
/// stacks first, then its own series) or a table. `?c=<collection>` shows
/// one collection's series; `view=table`, `show=reading|unread`,
/// `sort=[-]<key>` and `page=<n>` as [`ui::library::Ask`] has them.
async fn named_library(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(folder): UrlPath<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    let ask = ask_of(query.as_deref())?;
    let notice = library_notice(&state, &me).await?;
    let reading = reading_of(&state, &me).await?;
    let note = done_note(&state, &me, query.as_deref()).await;
    state
        .query(move |c| {
            let libraries = libraries_for(c, &me)?;
            let at = libraries
                .iter()
                .position(|l| !l.folder.is_empty() && l.folder == folder)
                .ok_or(Failure::NotFound)?;
            Ok(shelf(
                c,
                &me,
                &libraries,
                at,
                &ask,
                &reading,
                notice.as_deref(),
                note.as_ref(),
            )?
            .into_response())
        })
        .await
}

/// One page of a library: every series of it (or of one collection) with
/// how far the account is, filtered and sorted; then covers, authors and
/// genres looked up only for what the page shows.
#[allow(clippy::too_many_arguments)]
fn shelf(
    c: &Catalog,
    me: &Viewer,
    libraries: &[Library],
    at: usize,
    ask: &ui::library::Ask,
    reading: &[(i64, bool, i64, i64)],
    notice: Option<&str>,
    note: Option<&ui::series::Note>,
) -> Result<Html<String>, Failure> {
    use std::collections::HashMap;
    use ui::library::{Entry, Tile};
    let library = &libraries[at];
    let organise = curate::may_organise(me, &library.folder);
    if ask.select.is_some() && !organise {
        return Err(curate::refuse(me));
    }
    let cosplay = library.kind == libraries::Kind::Cosplay;
    let collections = c.collections(&library.folder)?;
    if let Some(name) = &ask.collection
        && !collections.iter().any(|(n, ..)| n == name)
    {
        return Err(Failure::NotFound);
    }
    let mut rows = c.series_rows(&library.folder, ask.collection.as_deref())?;
    if ask.sort.key.needs_terms() {
        c.series_terms(&mut rows)?;
    }

    // How far the account is in each series.
    let (positions, last) = positions_by_series(c, reading)?;
    let epub: HashMap<i64, bool> = reading.iter().map(|r| (r.0, r.1)).collect();
    let now = crate::accounts::now();
    let series = rows.len();
    let mut entries: Vec<Entry> = rows
        .into_iter()
        .map(|r| entry_of(r, &positions, now))
        .collect();
    // The banner and "Also reading": on the grid's first page, browsing
    // the whole library.
    let mut read_on = Vec::new();
    if ask.view == ui::library::View::Grid
        && ask.page == 1
        && ask.collection.is_none()
        && ask.select.is_none()
    {
        let mut going: Vec<&Entry> = entries
            .iter()
            .filter(|e| last.contains_key(&e.id))
            .collect();
        going.sort_by_key(|e| std::cmp::Reverse(last[&e.id].0));
        for e in going.into_iter().take(4) {
            read_on.extend(read_on_of(c, e, last[&e.id], &epub)?);
        }
    }
    // One collection: its card over its series.
    let head = match &ask.collection {
        Some(name) => {
            let all: Vec<&Entry> = entries.iter().collect();
            let mut p = pile_of(me, library, name, &all);
            p.size = c.collection_size(&library.folder, name)?;
            for (id, cover) in &mut p.covers {
                *cover = series_cover(c, *id)?;
            }
            let latest = all
                .iter()
                .filter_map(|e| last.get(&e.id).map(|l| (*e, *l)))
                .max_by_key(|(_, l)| l.0);
            if let Some((e, l)) = latest {
                p.read_on = read_on_of(c, e, l, &epub)?;
            }
            Some(p)
        }
        None => None,
    };
    let names: Vec<String> = collections.iter().map(|(n, ..)| n.clone()).collect();
    entries.retain(|e| ask.filter.keeps(e.reading));
    ask.sort.apply(&mut entries);

    // A cosplay library browsed: its cosplayers as cards, over every set.
    let mut people = Vec::new();
    if cosplay && ask.stacks() && ask.select.is_none() && ask.page == 1 {
        for (name, ..) in &collections {
            let mut theirs: Vec<&Entry> = entries
                .iter()
                .filter(|e| e.collection.as_deref() == Some(name.as_str()))
                .collect();
            if theirs.is_empty() {
                continue;
            }
            theirs.sort_by_key(|e| std::cmp::Reverse(e.added));
            let mut covers = Vec::new();
            for e in theirs.iter().take(3) {
                covers.push((e.id, series_cover(c, e.id)?));
            }
            people.push(ui::library::Person {
                name: name.clone(),
                sets: theirs.len() as i64,
                variants: theirs.iter().map(|e| e.books).sum(),
                photos: theirs.iter().map(|e| e.pages - e.videos).sum(),
                videos: theirs.iter().map(|e| e.videos).sum(),
                covers,
                latest: (theirs[0].name.clone(), theirs[0].books),
            });
        }
    }
    // Browsing it all by title: the collections as stacks, then the series
    // in none (a cosplay library: every set, under its cosplayers).
    let stacks: Vec<_> = if ask.stacks() && !(cosplay && ask.select.is_none()) {
        entries.retain(|e| e.collection.is_none());
        collections
    } else {
        Vec::new()
    };
    let total = stacks.len() + entries.len();
    let skip = ((ask.page - 1) * ask.per_page()).saturating_sub(stacks.len());
    let per = ask.per_page();
    let start = (ask.page - 1) * per;
    if start >= total && ask.page > 1 {
        return Err(Failure::NotFound);
    }
    let mut tiles = Vec::with_capacity(per);
    for (name, series, books, first) in stacks.into_iter().skip(start).take(per) {
        tiles.push(Tile::Collection {
            cover: series_cover(c, first)?,
            name,
            series,
            books,
        });
    }
    let room = per - tiles.len();
    let table = ask.view == ui::library::View::Table;
    for mut e in entries.into_iter().skip(skip).take(room) {
        e.cover = series_cover(c, e.id)?;
        if table && !ask.sort.key.needs_terms() {
            (e.authors, e.genres) = c.terms(e.id)?;
        }
        tiles.push(Tile::Series(e));
    }

    // What the worker is busy with, in the libraries the account sees.
    let mut ingest = Vec::new();
    if me.role != crate::accounts::Role::Guest {
        for (kind, count, path) in c.job_summary()? {
            let folder = libraries::library_of(&path);
            if let Some(l) = libraries.iter().find(|l| l.folder == folder) {
                ingest.push(ui::library::Ingest {
                    what: if kind == "index" {
                        "Adding to"
                    } else {
                        "Preparing pages in"
                    },
                    count,
                    library: l.name.clone(),
                });
            }
        }
    }

    Ok(Html(ui::library::shelf(&ui::library::Shelf {
        me,
        libraries,
        library,
        ask,
        tiles: &tiles,
        total,
        series,
        ingest: &ingest,
        notice,
        reading: &read_on,
        collections: &names,
        head: head.as_ref(),
        organise,
        note,
        people: &people,
    })))
}

/// Where the account reads on in series `e`: its book read last and not
/// finished, `(when, book, at, of)`.
fn read_on_of(
    c: &Catalog,
    e: &ui::library::Entry,
    (_, book, at, of): (i64, i64, i64, i64),
    epub: &std::collections::HashMap<i64, bool>,
) -> Result<Option<ui::library::ReadOn>, Failure> {
    let Some((name, number, kind, _)) = c.book_label(book)? else {
        return Ok(None);
    };
    Ok(Some(ui::library::ReadOn {
        series_id: e.id,
        series: e.name.clone(),
        books: e.books,
        book: ui::library::book_label(&name, number, kind.as_deref()),
        book_id: book,
        at,
        of,
        epub: epub.get(&book).copied().unwrap_or(false),
        cover: c.book_cover(book)?,
    }))
}

/// A collection of `library` from its series (natural order): its counts,
/// and its first three series by id (covers still to look up).
fn pile_of(
    me: &Viewer,
    library: &Library,
    name: &str,
    series: &[&ui::library::Entry],
) -> ui::library::Pile {
    use ui::library::Reading;
    ui::library::Pile {
        name: name.to_owned(),
        library: library.clone(),
        series: series.len() as i64,
        books: series.iter().map(|e| e.books).sum(),
        size: 0,
        reading: series
            .iter()
            .filter(|e| matches!(e.reading, Reading::At { .. }))
            .count() as i64,
        new: series
            .iter()
            .filter(|e| e.reading == Reading::Unread { new: true })
            .count() as i64,
        covers: series.iter().take(3).map(|e| (e.id, None)).collect(),
        read_on: None,
        may_add: curate::may_organise(me, &library.folder),
    }
}

/// The account's positions by series (`(at, of, when)` each), and each
/// series' book read last and not finished (`(when, book, at, of)`).
#[allow(clippy::type_complexity)]
fn positions_by_series(
    c: &Catalog,
    reading: &[(i64, bool, i64, i64)],
) -> Result<
    (
        std::collections::HashMap<i64, Vec<(i64, i64, i64)>>,
        std::collections::HashMap<i64, (i64, i64, i64, i64)>,
    ),
    Failure,
> {
    use std::collections::HashMap;
    let ids: Vec<i64> = reading.iter().map(|r| r.0).collect();
    let when: HashMap<i64, (i64, i64)> = reading.iter().map(|r| (r.0, (r.2, r.3))).collect();
    let mut positions: HashMap<i64, Vec<(i64, i64, i64)>> = HashMap::new();
    let mut last: HashMap<i64, (i64, i64, i64, i64)> = HashMap::new();
    if !ids.is_empty() {
        for (book, series, pages, _) in c.books_brief(&ids)? {
            if let Some(&(at, t)) = when.get(&book) {
                positions.entry(series).or_default().push((at, pages, t));
                if at < pages && last.get(&series).is_none_or(|l| l.0 < t) {
                    last.insert(series, (t, book, at, pages));
                }
            }
        }
    }
    Ok((positions, last))
}

/// A series as the library shows it, with how far the account is.
fn entry_of(
    r: catalog::SeriesRow,
    positions: &std::collections::HashMap<i64, Vec<(i64, i64, i64)>>,
    now: i64,
) -> ui::library::Entry {
    let p = positions.get(&r.series.id).map_or(&[][..], Vec::as_slice);
    ui::library::Entry {
        id: r.series.id,
        collection: libraries::collection_of(&r.series.path).map(str::to_owned),
        name: r.series.name,
        books: r.books,
        pages: r.pages,
        videos: r.videos,
        added: r.added,
        authors: r.authors,
        genres: r.genres,
        reading: ui::library::Reading::of(r.books, r.latest, now, p),
        read_at: p.iter().map(|x| x.2).max().unwrap_or(0),
        cover: None,
    }
}

/// Series shown on `/recent`, read lately and added lately.
const RECENT: usize = 24;

/// `GET /recent`: what the account read lately, then what came in lately,
/// in every library it sees.
async fn recent(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Html<String>, Failure> {
    let reading = reading_of(&state, &me).await?;
    state
        .query(move |c| {
            let libraries = libraries_for(c, &me)?;
            let (positions, _) = positions_by_series(c, &reading)?;
            let now = crate::accounts::now();
            let mut all = Vec::new();
            let mut latest = std::collections::HashMap::new();
            for l in &libraries {
                for r in c.series_rows(&l.folder, None)? {
                    latest.insert(r.series.id, r.latest);
                    all.push(entry_of(r, &positions, now));
                }
            }
            let mut read: Vec<_> = all.iter().filter(|e| e.read_at > 0).cloned().collect();
            read.sort_by_key(|e| std::cmp::Reverse(e.read_at));
            read.truncate(RECENT);
            all.sort_by_key(|e| std::cmp::Reverse(latest[&e.id]));
            all.truncate(RECENT);
            for e in read.iter_mut().chain(all.iter_mut()) {
                e.cover = series_cover(c, e.id)?;
            }
            Ok(Html(ui::library::recent(&me, &libraries, &read, &all)))
        })
        .await
}

/// `GET /collections?l=<folder>`: the collections of one library, or of
/// every library the account sees.
async fn collections(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(query): RawQuery,
) -> Result<Html<String>, Failure> {
    let folder = query_value(query.as_deref(), "l");
    let reading = reading_of(&state, &me).await?;
    state
        .query(move |c| {
            let libraries = libraries_for(c, &me)?;
            let current = match &folder {
                Some(f) => Some(
                    libraries
                        .iter()
                        .position(|l| &l.folder == f)
                        .ok_or(Failure::NotFound)?,
                ),
                None => None,
            };
            let (positions, _) = positions_by_series(c, &reading)?;
            let now = crate::accounts::now();
            let mut with = Vec::new();
            let mut piles = Vec::new();
            for (i, l) in libraries.iter().enumerate() {
                let names = c.collections(&l.folder)?;
                if names.is_empty() {
                    continue;
                }
                with.push(l);
                if current.is_some_and(|at| at != i) {
                    continue;
                }
                let entries: Vec<_> = c
                    .series_rows(&l.folder, None)?
                    .into_iter()
                    .map(|r| entry_of(r, &positions, now))
                    .collect();
                for (name, ..) in names {
                    let of: Vec<_> = entries
                        .iter()
                        .filter(|e| e.collection.as_deref() == Some(name.as_str()))
                        .collect();
                    let mut p = pile_of(&me, l, &name, &of);
                    for (id, cover) in &mut p.covers {
                        *cover = series_cover(c, *id)?;
                    }
                    piles.push(p);
                }
            }
            Ok(Html(ui::library::collections_page(
                &me,
                &libraries,
                current.map(|at| &libraries[at]),
                &with,
                &piles,
            )))
        })
        .await
}

/// A series' cover: its first book's.
fn series_cover(c: &Catalog, series_id: i64) -> Result<Option<catalog::Cover>, Failure> {
    Ok(match c.first_book(series_id)? {
        Some(book) => c.book_cover(book)?,
        None => None,
    })
}

/// Most hits read for one search: what the results page counts.
const SEARCH_HITS: usize = 1000;

/// What a search finds, as the panel and the results page show it: every
/// library the account sees is searched (for the results page's library
/// pills), `library` (by index) picks what is shown. At most `series` and
/// `books` are looked up in full. A book found only by its file's name,
/// whose series was found too, is left out: its series stands for it.
#[allow(clippy::too_many_arguments)]
fn find(
    c: &Catalog,
    me: &Viewer,
    libraries: &[Library],
    terms: &[crate::search::Term],
    library: Option<usize>,
    reading: &[(i64, bool, i64, i64)],
    series_max: usize,
    books_max: usize,
    terms_max: usize,
) -> Result<ui::search::Found, Failure> {
    use std::collections::{HashMap, HashSet};
    use ui::search::{BookHit, Found, Going, SeriesHit, TermHit};
    let mut found = Found::default();
    if terms.is_empty() {
        return Ok(found);
    }
    let plan = crate::search::plan(terms);
    let hits = c.search_hits(plan.fts.as_deref(), &plan.likes, me.id, SEARCH_HITS)?;
    let index: HashMap<&str, usize> = libraries
        .iter()
        .enumerate()
        .map(|(i, l)| (l.folder.as_str(), i))
        .collect();
    let series_found: HashSet<i64> = hits
        .iter()
        .filter(|h| h.series)
        .map(|h| h.series_id)
        .collect();
    let mut counts = vec![0usize; libraries.len()];
    let mut series_ids = Vec::new();
    let mut book_ids = Vec::new();
    for h in &hits {
        let Some(&at) = index.get(h.library.as_str()) else {
            continue;
        };
        if !h.series && !h.titled && series_found.contains(&h.series_id) {
            continue;
        }
        counts[at] += 1;
        if library.is_some_and(|l| l != at) {
            continue;
        }
        if h.series {
            series_ids.push((h.id, at));
        } else {
            book_ids.push((h.id, at));
        }
    }
    found.by_library = counts.into_iter().enumerate().collect();
    found.series_total = series_ids.len();
    found.books_total = book_ids.len();

    let positions: HashMap<i64, (i64, i64)> = reading.iter().map(|r| (r.0, (r.2, r.3))).collect();
    let now = crate::accounts::now();
    for &(id, at) in series_ids.iter().take(series_max) {
        let Some(s) = c.series_by_id(id)? else {
            continue;
        };
        let numbers = c.book_numbers(id)?;
        let books = c.books(id)?;
        let volumes: Vec<ui::series::Volume> = books
            .iter()
            .map(|b| {
                let (number, kind) = numbers.get(&b.id).cloned().unwrap_or_default();
                ui::series::Volume {
                    id: b.id,
                    label: ui::library::book_label(&b.name, number, kind.as_deref()),
                    number,
                    length: b.page_count,
                    epub: b.text,
                    size: b.size,
                    progress: ui::series::Progress::of(
                        positions.get(&b.id).copied(),
                        b.page_count,
                        b.added,
                        now,
                    ),
                    cover: None,
                    videos: (0, 0),
                }
            })
            .collect();
        let Some(first) = volumes.first() else {
            continue;
        };
        let start = ui::series::Start::of(&volumes);
        let done = volumes
            .iter()
            .filter(|v| v.progress == ui::series::Progress::Done)
            .count();
        let going = if done == volumes.len() {
            Going::Done
        } else if volumes
            .iter()
            .all(|v| matches!(v.progress, ui::series::Progress::Unread { .. }))
        {
            Going::Unread {
                new: volumes
                    .iter()
                    .any(|v| v.progress == ui::series::Progress::Unread { new: true }),
            }
        } else {
            let v = match start {
                ui::series::Start::On(i) | ui::series::Start::Next(i) => &volumes[i],
                ui::series::Start::FromStart => first,
            };
            let percent = match v.progress {
                ui::series::Progress::At { percent, .. } => percent,
                _ => 0,
            };
            Going::Reading {
                book: v.label.clone(),
                percent,
            }
        };
        found.series.push(SeriesHit {
            id,
            name: s.name,
            library: at,
            books: volumes.len() as i64,
            going,
            read_on: start.url(&volumes),
            cover: series_cover(c, id)?,
        });
    }
    for &(id, at) in book_ids.iter().take(books_max) {
        let Some(b) = c.found_book(id)? else {
            continue;
        };
        let label = ui::library::book_label(&b.name, b.number, b.kind.as_deref());
        let title = match (b.title.is_empty(), label == b.name) {
            (true, _) => b.name.clone(),
            (false, true) => b.title.clone(),
            (false, false) => format!("{}: {}", ui::library::short_book(&label), b.title),
        };
        found.books.push(BookHit {
            id,
            title,
            series: b.series,
            library: at,
            length: b.pages,
            epub: b.text,
            progress: ui::series::Progress::of(positions.get(&id).copied(), b.pages, b.added, now),
            cover: c.book_cover(id)?,
        });
    }
    // People, genres and tags named like the first term that looks
    // anywhere.
    if let Some(t) = terms.iter().find(|t| t.field == crate::search::Field::Any) {
        found.terms = c
            .matching_terms(
                &crate::search::like_pattern(&t.text),
                library.map(|i| libraries[i].folder.as_str()),
                me.id,
                terms_max,
            )?
            .into_iter()
            .map(|(kind, name, books)| TermHit { kind, name, books })
            .collect();
    }
    Ok(found)
}

/// The library `?l=` names, by index; `Err` if the account sees none by
/// that name.
fn library_asked(libraries: &[Library], folder: Option<&str>) -> Result<Option<usize>, Failure> {
    match folder {
        Some(f) => libraries
            .iter()
            .position(|l| l.folder == f)
            .map(Some)
            .ok_or(Failure::NotFound),
        None => Ok(None),
    }
}

/// `GET /search?q=<query>&l=<library folder>&k=<kind>`: every result,
/// series, books, then people, genres and tags; the search is kept as a
/// recent one (unless the browser only prefetched the page). See
/// [`crate::search`] and [`ui::search`].
async fn search(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    headers: axum::http::HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Html<String>, Failure> {
    let q = query_value(query.as_deref(), "q").unwrap_or_default();
    let folder = query_value(query.as_deref(), "l");
    let kind = ui::search::Kind::parse(&query_value(query.as_deref(), "k").unwrap_or_default());
    let prefetch = headers
        .get("sec-purpose")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("prefetch"));
    let id = me.id;
    let kept = q.trim().to_owned();
    let recent = state
        .accounts(move |a| {
            if !kept.is_empty() && !prefetch {
                a.remember_search(id, &kept)?;
            }
            Ok(a.recent_searches(id)?)
        })
        .await?;
    let reading = reading_of(&state, &me).await?;
    state
        .query(move |c| {
            let libraries = libraries_for(c, &me)?;
            let library = library_asked(&libraries, folder.as_deref())?;
            let terms = crate::search::parse(&q);
            let needles: Vec<&str> = terms.iter().map(|t| t.text.as_str()).collect();
            use ui::search::{ALL_BOOKS, ALL_SERIES, ALL_TERMS, Kind, PAGE_BOOKS, PAGE_SERIES};
            // Every kind counts all it found; only what is shown is looked
            // up. People and tags are counted by what is read of them.
            let (series, books) = match kind {
                Kind::All => (PAGE_SERIES, PAGE_BOOKS),
                Kind::Series => (ALL_SERIES, 0),
                Kind::Volumes => (0, ALL_BOOKS),
                Kind::Tags => (0, 0),
            };
            let found = find(
                c, &me, &libraries, &terms, library, &reading, series, books, ALL_TERMS,
            )?;
            Ok(Html(ui::search::results_page(&ui::search::ResultsPage {
                me: &me,
                libraries: &libraries,
                query: &q,
                needles: &needles,
                library,
                kind,
                found: &found,
                recent: &recent,
            })))
        })
        .await
}

/// `GET /search/quick?q=<query>&l=<library folder>`: what the quick
/// search panel shows as you type, as a piece of HTML; with nothing typed,
/// the recent searches.
async fn search_quick(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    let q = query_value(query.as_deref(), "q").unwrap_or_default();
    let folder = query_value(query.as_deref(), "l");
    let terms = crate::search::parse(&q);
    let recent = if terms.is_empty() {
        let id = me.id;
        state.accounts(move |a| Ok(a.recent_searches(id)?)).await?
    } else {
        Vec::new()
    };
    let reading = if terms.is_empty() {
        Default::default()
    } else {
        reading_of(&state, &me).await?
    };
    let body = state
        .query(move |c| {
            let libraries = libraries_for(c, &me)?;
            let library = library_asked(&libraries, folder.as_deref())?;
            let needles: Vec<&str> = terms.iter().map(|t| t.text.as_str()).collect();
            use ui::search::{QUICK_BOOKS, QUICK_SERIES, QUICK_TERMS};
            let found = find(
                c,
                &me,
                &libraries,
                &terms,
                library,
                &reading,
                QUICK_SERIES,
                QUICK_BOOKS,
                QUICK_TERMS,
            )?;
            Ok(ui::search::quick(&ui::search::Quick {
                query: &q,
                needles: &needles,
                libraries: &libraries,
                library,
                found: &found,
                recent: &recent,
            }))
        })
        .await?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response())
}

/// `POST /search/recent`: `q` kept as the account's latest search (the
/// quick search panel's, when a result is opened from it), or `clear=1`
/// to forget them all. The panel's script sends `X-Koma-Fetch` and gets
/// nothing back; the sidebar's Clear comes back to the search page.
async fn search_recent(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = crate::auth::form(&body);
    let q: String = crate::auth::field(&f, "q")
        .trim()
        .chars()
        .take(200)
        .collect();
    let clear = crate::auth::field(&f, "clear") == "1";
    let id = me.id;
    state
        .accounts(move |a| {
            if clear {
                a.forget_searches(id)?;
            } else if !q.is_empty() {
                a.remember_search(id, &q)?;
            }
            Ok(())
        })
        .await?;
    if headers.contains_key("x-koma-fetch") {
        return Ok(axum::http::StatusCode::NO_CONTENT.into_response());
    }
    Ok(crate::auth::see_other("/search"))
}

/// The value of `key` in a URL query string, percent-decoded (`+` as a
/// space). `None` if absent or not valid UTF-8 once decoded.
pub(crate) fn query_value(query: Option<&str>, key: &str) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == key).then(|| percent_decode(v)).flatten()
    })
}

pub(crate) fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// `GET /a/<name>.<hash>.<ext>`: stylesheets, scripts and fonts
/// ([`crate::ui::assets`]), cached for good
/// (their URLs change with their content).
async fn stylesheet(UrlPath(file): UrlPath<String>) -> Result<Response, Failure> {
    let url = format!("/a/{file}");
    let Some(asset) = crate::ui::assets::get(&url) else {
        return Err(Failure::NotFound);
    };
    let (content_type, body) = (asset.content_type, asset.body);
    Ok((
        [
            (CONTENT_TYPE, content_type),
            (CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        body,
    )
        .into_response())
}

/// Other series by a series' first author shown in its sidebar.
const MORE_BY: usize = 6;

/// `GET /s/<id>`: a series and its books, with the account's progress.
/// `?order=desc` lists them last first; `?select` (`=all`, `=unread`) is
/// select mode; `?done=<change>` notes a change just made, `?marked` books
/// just marked read or unread.
async fn series(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(id): UrlPath<i64>,
    RawQuery(q): RawQuery,
) -> Result<Html<String>, Failure> {
    use ui::series::{MoreBy, Pick, Progress, SeriesPage, Volume};
    let q = q.as_deref();
    let select = query_value(q, "select").map(|v| Pick::parse(&v));
    let reversed = query_value(q, "order").as_deref() == Some("desc");
    let variant = query_value(q, "v").and_then(|v| v.parse::<i64>().ok());
    let reading = reading_of(&state, &me).await?;
    let viewer = me.clone();
    let (libraries, series, books, about, more_by, photos) = state
        .query(move |c| {
            let series = series_for(c, &viewer, id)?;
            let numbers = c.book_numbers(id)?;
            let libraries = libraries_for(c, &viewer)?;
            let cosplay = libraries.iter().any(|l| {
                l.folder == libraries::library_of(&series.path)
                    && l.kind == libraries::Kind::Cosplay
            });
            let mut books = Vec::new();
            for mut book in c.books(id)? {
                // A variant renamed in its details goes by that name.
                if cosplay
                    && let Some(t) = c
                        .edits(book.id)?
                        .into_iter()
                        .find(|(f, _)| f == "title")
                        .and_then(|(_, v)| serde_json::from_str::<String>(&v).ok())
                        .filter(|t| !t.trim().is_empty())
                {
                    book.name = t;
                }
                let cover = c.book_cover(book.id)?;
                let (number, kind) = numbers.get(&book.id).cloned().unwrap_or_default();
                let videos = c.videos_of(book.id)?;
                let videos = (
                    videos.len() as i64,
                    videos.iter().filter_map(|v| v.duration_ms).sum::<u64>(),
                );
                books.push((book, number, kind, cover, videos));
            }
            if books.is_empty() {
                return Err(Failure::NotFound);
            }
            let about = c.series_about(id)?;
            let more_by = match about.authors.first() {
                Some(author) => {
                    let mut more = Vec::new();
                    for (sid, path, name, count) in c.series_by_author(author, id, 50)? {
                        if more.len() < MORE_BY && viewer.sees(&path) {
                            more.push((sid, name, count, series_cover(c, sid)?));
                        }
                    }
                    Some(MoreBy {
                        author: author.clone(),
                        series: more,
                    })
                }
                None => None,
            };
            // A cosplay set: its photos, for the grid.
            let folder = libraries::library_of(&series.path);
            let mut photos = Vec::new();
            if select.is_none()
                && libraries
                    .iter()
                    .any(|l| l.folder == folder && l.kind == libraries::Kind::Cosplay)
            {
                for (b, ..) in &books {
                    if variant.is_none_or(|v| v == b.id) {
                        photos.push((b.id, reader_pages(c, b.id)?, c.videos_of(b.id)?));
                    }
                }
            }
            Ok((libraries, series, books, about, more_by, photos))
        })
        .await?;
    let folder = libraries::library_of(&series.path);
    let library = libraries
        .iter()
        .find(|l| l.folder == folder)
        .ok_or(Failure::NotFound)?;
    let positions: std::collections::HashMap<i64, (i64, i64)> =
        reading.iter().map(|r| (r.0, (r.2, r.3))).collect();
    let now = crate::accounts::now();
    let volumes: Vec<Volume> = books
        .into_iter()
        .map(|(b, number, kind, cover, videos)| Volume {
            id: b.id,
            label: ui::library::book_label(&b.name, number, kind.as_deref()),
            number,
            length: b.page_count,
            epub: b.text,
            size: b.size,
            progress: Progress::of(positions.get(&b.id).copied(), b.page_count, b.added, now),
            cover,
            videos,
        })
        .collect();
    let note = match query_value(q, "done").and_then(|d| d.parse().ok()) {
        Some(op) => curate::outcome(&state, &me, op).await,
        None if query_value(q, "marked").is_some() => curate::marked_note(&state, &me, id).await?,
        None => None,
    };
    Ok(Html(ui::series::series_page(&SeriesPage {
        me: &me,
        libraries: &libraries,
        library,
        id,
        name: &series.name,
        collection: libraries::collection_of(&series.path),
        about: &about,
        volumes: &volumes,
        reversed,
        more_by: more_by.as_ref(),
        organise: curate::may_organise(&me, folder),
        select,
        note: note.as_ref(),
        photos: &photos,
        variant: variant.filter(|v| volumes.iter().any(|x| x.id == *v)),
    })))
}

/// A book's label ("Volume 7", else its name) from its details.
fn label_of(c: &Catalog, book: &catalog::Book) -> Result<String, Failure> {
    Ok(match c.book_label(book.id)? {
        Some((name, number, kind, _)) => ui::library::book_label(&name, number, kind.as_deref()),
        None => book.name.clone(),
    })
}

/// The books before and after `book` in its series.
fn neighbours(
    c: &Catalog,
    book: &catalog::Book,
) -> Result<(Option<ui::reader::Neighbour>, Option<ui::reader::Neighbour>), Failure> {
    let books = c.books(book.series_id)?;
    let at = books.iter().position(|b| b.id == book.id);
    let near = |i: Option<usize>| -> Result<Option<ui::reader::Neighbour>, Failure> {
        match i.and_then(|i| books.get(i)) {
            Some(b) => Ok(Some(ui::reader::Neighbour {
                id: b.id,
                label: label_of(c, b)?,
                epub: b.text,
            })),
            None => Ok(None),
        }
    };
    Ok((
        near(at.and_then(|i| i.checked_sub(1)))?,
        near(at.map(|i| i + 1))?,
    ))
}

/// A book's reading direction: its own, else its library's. `true`: right
/// to left.
fn right_to_left(c: &Catalog, book_id: i64, library: &Library) -> Result<bool, Failure> {
    Ok(match c.book_direction(book_id)? {
        Some(d) => d == "rtl",
        None => library.direction == libraries::Direction::RightToLeft,
    })
}

/// `GET /r/<book>/<n>`: page `n` of a book, in the reader. An EPUB is read
/// as text, from where the account left it.
async fn reader(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath((book_id, number)): UrlPath<(i64, usize)>,
) -> Result<Response, Failure> {
    let viewer = me.clone();
    let found = state
        .query(move |c| {
            // Only what the page shows: this page and its variants (the
            // script gets them all once, from /b/<book>).
            let (book, series) = book_for(c, &viewer, book_id)?;
            if book.text {
                return Ok(Err(book.page_count));
            }
            // Pages and a photo set's videos, in the set's order (M10).
            let total = usize::try_from(book.page_count).unwrap_or(0);
            if number == 0 || number > total {
                return Err(Failure::NotFound);
            }
            let mut videos = c.videos_of(book_id)?;
            let order = crate::pack::media_order(total.saturating_sub(videos.len()), &videos);
            let page = match order.get(number - 1) {
                Some(crate::pack::Media::Video(j)) => Err(videos.swap_remove(*j)),
                Some(crate::pack::Media::Page(i)) => {
                    let page = c.page(book_id, *i as i64)?.ok_or(Failure::NotFound)?;
                    let copies = c.copies_of(&page.hash)?;
                    let version = c
                        .copies_version(&page.hash)?
                        .unwrap_or(crate::copies::VERSION);
                    Ok(ui::reader::PageImage::new(&page, &copies, version))
                }
                None => return Err(Failure::NotFound),
            };
            let library = library_of_series(c, &viewer, &series)?;
            let rtl = right_to_left(c, book_id, &library)?;
            let label = label_of(c, &book)?;
            let cover = c.book_cover(book_id)?;
            let (prev, next) = neighbours(c, &book)?;
            Ok(Ok((
                book, series, page, total, rtl, library, label, cover, prev, next,
            )))
        })
        .await?;
    let id = me.id;
    let (book, series, page, total, rtl, library, label, cover, prev, next) = match found {
        Ok(found) => found,
        Err(chapters) => {
            let keys = vec![format!("epos:{book_id}")];
            let kept = state.accounts(move |a| Ok(a.kept(id, &keys)?)).await?;
            let at = kept
                .first()
                .and_then(|(_, v)| v.split(':').next()?.parse::<i64>().ok())
                .filter(|&c| c >= 1 && c <= chapters)
                .unwrap_or(1);
            return Ok(auth::see_other(&format!("/e/{book_id}/{at}")));
        }
    };
    let keys = kept::reader_keys(book.id, series.id);
    let kept = state.accounts(move |a| Ok(a.kept(id, &keys)?)).await?;
    Ok(Html(ui::reader::reader(&ui::reader::Reader {
        me: &me,
        series_id: series.id,
        series: &series.name,
        book_id: book.id,
        label: &label,
        library: &library,
        cover: cover.as_ref(),
        shown: match &page {
            Ok(p) => ui::reader::Shown::Page(p),
            Err(v) => ui::reader::Shown::Video(v),
        },
        number,
        total,
        settings: ui::reader::Settings::of(&kept, series.id, rtl),
        prev: prev.as_ref(),
        next: next.as_ref(),
        seen: kept.iter().any(|(k, _)| k == "seen"),
        kept: &kept::to_json(&kept),
    }))
    .into_response())
}

/// The library a series is in, with its settings.
fn library_of_series(
    c: &Catalog,
    me: &Viewer,
    series: &catalog::Series,
) -> Result<Library, Failure> {
    let folder = libraries::library_of(&series.path);
    libraries_for(c, me)?
        .into_iter()
        .find(|l| l.folder == folder)
        .ok_or(Failure::NotFound)
}

/// `GET /r/<book>?n=<page>`: the page number typed in the reader, without
/// its script: that page, the nearest there is.
async fn reader_at(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(book_id): UrlPath<i64>,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    let (book, _) = state.query(move |c| book_for(c, &me, book_id)).await?;
    let n: i64 = query_value(query.as_deref(), "n")
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(1);
    let n = n.clamp(1, book.page_count.max(1));
    let to = if book.text {
        format!("/e/{book_id}/{n}")
    } else {
        format!("/r/{book_id}/{n}")
    };
    Ok(auth::see_other(&to))
}

/// The set after `series` in a cosplay library, in the library's order
/// (natural, by path: the cosplayer's next set, else the next cosplayer's
/// first), with its first variant; the viewer must see it.
fn next_set(
    c: &Catalog,
    viewer: &Viewer,
    series: &catalog::Series,
    library: &Library,
) -> Result<Option<(catalog::Series, catalog::Book)>, Failure> {
    let mut sets: Vec<catalog::Series> = c
        .series()?
        .into_iter()
        .filter(|s| libraries::library_of(&s.path) == library.folder)
        .collect();
    sets.sort_by(|a, b| crate::natsort::compare_paths(&a.path, &b.path));
    let Some(at) = sets.iter().position(|s| s.id == series.id) else {
        return Ok(None);
    };
    for s in sets.into_iter().skip(at + 1) {
        if series_for(c, viewer, s.id).is_err() {
            continue;
        }
        if let Some(b) = c.books(s.id)?.into_iter().next() {
            return Ok(Some((s, b)));
        }
    }
    Ok(None)
}

/// Other series the account is reading on the end page.
const OTHERS_AT_THE_END: usize = 2;

/// `GET /r/<book>/end`: the end of a volume (or of an EPUB): the next one,
/// where the series is, other series being read.
async fn finished(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(book_id): UrlPath<i64>,
) -> Result<Response, Failure> {
    use std::collections::HashMap;
    let reading = reading_of(&state, &me).await?;
    let viewer = me.clone();
    let positions = reading.clone();
    let page = state
        .query(move |c| {
            let reading = positions;
            let (book, series) = book_for(c, &viewer, book_id)?;
            let library = library_of_series(c, &viewer, &series)?;
            let rtl = right_to_left(c, book_id, &library)?;
            let books = c.books(series.id)?;
            let index = books
                .iter()
                .position(|b| b.id == book_id)
                .ok_or(Failure::NotFound)?;
            let at: HashMap<i64, i64> = reading.iter().map(|r| (r.0, r.2)).collect();
            let done: Vec<bool> = books
                .iter()
                .enumerate()
                .map(|(i, b)| i == index || at.get(&b.id).is_some_and(|&p| p >= b.page_count))
                .collect();
            let labels: Vec<String> = books
                .iter()
                .map(|b| label_of(c, b))
                .collect::<Result<_, _>>()?;
            let words = if labels.iter().all(|l| l.starts_with("Volume ")) {
                ("volume", "volumes")
            } else if labels.iter().all(|l| l.starts_with("Chapter ")) {
                ("chapter", "chapters")
            } else {
                library.kind.words().book
            };
            let cover = c.book_cover(book_id)?;
            let mut next_book = books.get(index + 1).cloned();
            // A cosplay set's last variant goes on into the next set: the
            // cosplayer's next, else the next cosplayer's first (M10).
            let mut next_label = next_book.as_ref().map(|_| labels[index + 1].clone());
            let mut elsewhere = None;
            if next_book.is_none()
                && library.kind == libraries::Kind::Cosplay
                && let Some((s, b)) = next_set(c, &viewer, &series, &library)?
            {
                let variants = c.books(s.id)?.len();
                let by = s.path.rsplit('/').nth(1).unwrap_or_default();
                elsewhere = Some(format!("Next set · {by}"));
                next_label = Some(if variants > 1 {
                    format!("{} · {}", s.name, label_of(c, &b)?)
                } else {
                    s.name.clone()
                });
                next_book = Some(b);
            }
            let next_cover = match &next_book {
                Some(b) => c.book_cover(b.id)?,
                None => None,
            };
            // Other series being read, the latest first.
            let (_, last) = positions_by_series(c, &reading)?;
            let mut going: Vec<(i64, (i64, i64, i64, i64))> =
                last.into_iter().filter(|(s, _)| *s != series.id).collect();
            going.sort_by_key(|(_, l)| std::cmp::Reverse(l.0));
            let mut others = Vec::new();
            for (sid, (_, b, at, of)) in going {
                if others.len() == OTHERS_AT_THE_END {
                    break;
                }
                let Ok(s) = series_for(c, &viewer, sid) else {
                    continue;
                };
                let Some(other) = c.book(b)? else { continue };
                let epub = other.text;
                others.push((
                    if epub {
                        format!("/e/{b}/{}", at.max(1))
                    } else {
                        format!("/r/{b}/{}", at.max(1))
                    },
                    s.name,
                    sid,
                    label_of(c, &other)?,
                    (at * 100 / of.max(1)).clamp(1, 99),
                    c.book_cover(b)?,
                ));
            }
            Ok((
                book, series, rtl, done, index, labels, words, cover, next_book, next_label,
                elsewhere, next_cover, others,
            ))
        })
        .await?;
    let (
        book,
        series,
        rtl,
        done,
        index,
        labels,
        words,
        cover,
        next_book,
        next_label,
        elsewhere,
        next_cover,
        others,
    ) = page;
    let next = next_book.as_ref().map(|b| ui::reader::UpNext {
        id: b.id,
        label: next_label.as_deref().unwrap_or_default(),
        length: b.page_count,
        epub: b.text,
        cover: next_cover.as_ref(),
        at: reading
            .iter()
            .find(|r| r.0 == b.id)
            .map(|r| r.2)
            .filter(|&at| at > 1 && at < b.page_count),
        elsewhere: elsewhere.as_deref(),
    });
    let others: Vec<ui::reader::Other<'_>> = others
        .iter()
        .map(
            |(url, name, sid, label, percent, cover)| ui::reader::Other {
                url: url.clone(),
                series: name,
                series_id: *sid,
                book: label.clone(),
                percent: *percent,
                cover: cover.as_ref(),
            },
        )
        .collect();
    Ok(Html(ui::reader::finished(&ui::reader::Finished {
        me: &me,
        series_id: series.id,
        series: &series.name,
        book_id: book.id,
        label: &labels[index],
        epub: book.text,
        length: book.page_count,
        cover: cover.as_ref(),
        next,
        done: &done,
        index,
        words,
        others: &others,
        rtl,
    }))
    .into_response())
}

/// What an EPUB chapter page may load: its own stylesheets, script and
/// pictures, nothing else. The chapter is cleaned at ingest; this is the
/// second wall.
const EPUB_CSP: &str = "default-src 'none'; img-src 'self'; style-src 'self'; \
     font-src 'self'; script-src 'self'; connect-src 'self'; base-uri 'none'; \
     form-action 'none'; frame-ancestors 'none'";

/// `GET /e/<book>/<n>`: chapter `n` (1-based) of an EPUB.
async fn epub_chapter(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath((book_id, number)): UrlPath<(i64, usize)>,
) -> Result<Response, Failure> {
    let blobs = state.inner.blobs.clone();
    let (id, keys) = (me.id, kept::epub_keys(book_id));
    let kept = state.accounts(move |a| Ok(a.kept(id, &keys)?)).await?;
    let page = state
        .query(move |c| {
            let (book, series) = book_for(c, &me, book_id)?;
            let total = usize::try_from(book.page_count).unwrap_or(0);
            if !book.text || number == 0 || number > total {
                return Err(Failure::NotFound);
            }
            let chapter = c
                .chapter(book_id, number as i64 - 1)?
                .ok_or(Failure::NotFound)?;
            let html = std::fs::read_to_string(blobs.path(&chapter.hash, "html"))
                .map_err(|e| Failure::Internal(format!("chapter: {e}")))?;
            let toc = c.toc(book_id)?;
            let lengths = c.chapter_lengths(book_id)?;
            let language = c.book_language(book_id)?;
            let label = label_of(c, &book)?;
            Ok(ui::epub::chapter(&ui::epub::Chapter {
                me: &me,
                series_id: series.id,
                series: &series.name,
                book_id,
                label: &label,
                number,
                total,
                html: &html,
                toc: &toc,
                lengths: &lengths,
                language: &language,
                text: ui::epub::Text::of(&kept),
                kept: &kept::to_json(&kept),
            }))
        })
        .await?;
    Ok((
        [
            (CONTENT_TYPE, "text/html; charset=utf-8"),
            (CONTENT_SECURITY_POLICY, EPUB_CSP),
        ],
        page,
    )
        .into_response())
}

/// A book's pages with their copies, for the reader.
fn reader_pages(c: &Catalog, book_id: i64) -> Result<Vec<ui::reader::PageImage>, Failure> {
    type Copies = (i64, Vec<(crate::copies::Kind, u32, u32)>);
    let mut made: std::collections::HashMap<i64, Copies> = Default::default();
    for (number, kind, width, height, version) in c.book_copies(book_id)? {
        let e = made.entry(number).or_insert((version, Vec::new()));
        e.1.push((kind, width, height));
    }
    Ok(c.pages(book_id)?
        .iter()
        .map(|p| {
            let (version, copies) = made
                .remove(&p.number)
                .unwrap_or((crate::copies::VERSION, Vec::new()));
            ui::reader::PageImage::new(p, &copies, version)
        })
        .collect())
}

/// `GET /b/<book>`: the book's pages and their variants, and a photo set's
/// videos, for the reader's script (see [`html::reader_json`]).
async fn book_json(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(book_id): UrlPath<i64>,
) -> Result<Response, Failure> {
    let (pages, videos) = state
        .query(move |c| {
            book_for(c, &me, book_id)?;
            Ok((reader_pages(c, book_id)?, c.videos_of(book_id)?))
        })
        .await?;
    Ok((
        [
            (CONTENT_TYPE, "application/json"),
            (CACHE_CONTROL, "no-cache"),
        ],
        ui::reader::pages_json(&pages, &videos),
    )
        .into_response())
}

/// A download of `len` bytes named `name`: the whole, or the one byte
/// range the request asks for (`Range`, answered 206; one outside it 416),
/// so a download cut off resumes. `work(from, to, out)` writes those bytes.
pub(crate) fn ranged(
    headers: &HeaderMap,
    len: u64,
    name: &str,
    media_type: &'static str,
    work: impl FnOnce(u64, u64, &mut dyn std::io::Write) -> io::Result<()> + Send + 'static,
) -> Result<Response, Failure> {
    let asked = headers.get(RANGE).and_then(|v| v.to_str().ok());
    let (status, from, to) = match crate::zipstream::range(asked, len) {
        Ok(None) => (StatusCode::OK, 0, len),
        Ok(Some((from, to))) => (StatusCode::PARTIAL_CONTENT, from, to),
        Err(crate::zipstream::Unsatisfiable) => {
            return Ok((
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(CONTENT_RANGE, format!("bytes */{len}"))],
            )
                .into_response());
        }
    };
    let body = download::spawn(to - from, move |out| work(from, to, out));
    let disposition = HeaderValue::from_str(&download::disposition(name))
        .map_err(|e| Failure::Internal(e.to_string()))?;
    let mut response = (
        status,
        [
            (CONTENT_TYPE, HeaderValue::from_static(media_type)),
            (CONTENT_DISPOSITION, disposition),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (ACCEPT_RANGES, HeaderValue::from_static("bytes")),
        ],
        axum::body::Body::new(body),
    )
        .into_response();
    if status == StatusCode::PARTIAL_CONTENT {
        response.headers_mut().insert(
            CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {from}-{}/{len}", to - 1))
                .map_err(|e| Failure::Internal(e.to_string()))?,
        );
    }
    Ok(response)
}

/// `GET /d/s/<series>`: the series' books, each its original as it is, in
/// one stored ZIP made while it is sent (`<Series>/<book file>`), with byte
/// ranges: nothing is written on the server. Anyone who may read the series
/// may. `?b=<book>` (again for more) sends only those books.
async fn download_series(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(series_id): UrlPath<i64>,
    RawQuery(q): RawQuery,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let only = curate::query_ids(q.as_deref(), "b");
    let inner = Arc::clone(&state.inner);
    let (layout, name) = state
        .query(move |c| {
            let series = series_for(c, &me, series_id)?;
            let folder = series.name.replace('/', "_");
            let mut items = Vec::new();
            for book in c.books(series_id)? {
                if !only.is_empty() && !only.contains(&book.id) {
                    continue;
                }
                let (Some((hash, ext)), Some(crc)) =
                    (c.original(book.id)?, c.original_crc(book.id)?)
                else {
                    return Err(Failure::Internal(
                        "a book of this series is not ready for a download yet: try again after \
                         the worker's next start"
                            .into(),
                    ));
                };
                let file = book
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&book.path)
                    .to_owned();
                items.push(crate::zipstream::Item {
                    name: format!("{folder}/{file}"),
                    len: book.size,
                    crc,
                    source: crate::zipstream::Source::File(inner.blobs.path(&hash, &ext)),
                });
            }
            if items.is_empty() {
                return Err(Failure::NotFound);
            }
            let layout = crate::zipstream::Layout::new(items).map_err(Failure::Internal)?;
            Ok((layout, format!("{folder}.zip")))
        })
        .await?;
    let len = layout.len();
    ranged(
        &headers,
        len,
        &name,
        "application/zip",
        move |from, to, out| layout.write(from, to, out),
    )
}

/// `GET /d/<book>`: the book's original file, sent as it is (with byte
/// ranges); a photo folder not packed yet as a stored ZIP of its images,
/// made while it is sent.
async fn download(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(book_id): UrlPath<i64>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let inner = Arc::clone(&state.inner);
    let found = state
        .query(move |c| {
            let (book, _) = book_for(c, &me, book_id)?;
            if book.photos {
                let mut entries = Vec::new();
                for page in c.pages(book_id)? {
                    let file = page.file.ok_or(Failure::NotFound)?;
                    let name = file.rsplit('/').next().unwrap_or(&file).to_owned();
                    // In the blob store, or not yet: its image in the library.
                    let path = match page.offset {
                        None => inner.blobs.path(&page.hash, &page.format),
                        Some(_) => inside(&inner.library, &file)?,
                    };
                    entries.push(download::Entry {
                        name,
                        path,
                        len: page.length,
                    });
                }
                // Too big for a plain ZIP: copy the folder instead.
                let len = download::zip_len(&entries).ok_or(Failure::NotFound)?;
                let body = download::spawn(len, move |out| download::write_zip(&entries, out));
                Ok(Err((body, format!("{}.zip", book.name))))
            } else {
                let path = match c.original(book_id)? {
                    Some((hash, ext)) => inner.blobs.path(&hash, &ext),
                    None => inside(&inner.library, &book.path)?,
                };
                let file_name = book
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&book.path)
                    .to_owned();
                Ok(Ok((path, book.size, file_name)))
            }
        })
        .await?;
    match found {
        Ok((path, len, name)) => ranged(
            &headers,
            len,
            &name,
            download::media_type(&name),
            move |from, to, out| download::copy_range(&path, len, from, to, out),
        ),
        // A photo folder not packed yet: whole, no ranges.
        Err((body, name)) => {
            let disposition = HeaderValue::from_str(&download::disposition(&name))
                .map_err(|e| Failure::Internal(e.to_string()))?;
            Ok((
                [
                    (CONTENT_TYPE, HeaderValue::from_static("application/zip")),
                    (CONTENT_DISPOSITION, disposition),
                    (CACHE_CONTROL, HeaderValue::from_static("no-store")),
                ],
                axum::body::Body::new(body),
            )
                .into_response())
        }
    }
}

/// What a `/p/` file name asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PageFile {
    /// `<hash>.<ext>`: the page as it is.
    Page,
    /// `<hash>.<kind>.<width>.c<version>.<format>`: a copy (crate::copies),
    /// in one of the formats of its kind and version
    /// ([`crate::copies::formats`]).
    Copy(crate::copies::Kind, u32, i64),
    /// `<hash>.<width>.v<version>.<ext>`: a copy of the chain before
    /// (`old_copies`), until the worker removes it.
    Old(u32, i64),
}

/// A `/p/` file name after the hash: what it asks for, and its extension.
fn page_file(rest: &str) -> Option<(PageFile, &str)> {
    let parts: Vec<&str> = rest.split('.').collect();
    match parts.as_slice() {
        [ext] => Some((PageFile::Page, ext)),
        [kind, w, v, ext] => {
            let kind = crate::copies::Kind::parse(kind)?;
            let version = v.strip_prefix('c').and_then(number)?;
            let version = i64::from(version);
            crate::copies::formats(kind, version)
                .contains(ext)
                .then_some((PageFile::Copy(kind, number(w)?, version), *ext))
        }
        [w, v, ext] => {
            let version = v.strip_prefix('v').and_then(number)?;
            Some((PageFile::Old(number(w)?, i64::from(version)), *ext))
        }
        _ => None,
    }
}

/// `GET /p/<hash>.<ext>`: the page's bytes, from the archive in place or
/// from the blob store, or one of its copies ([`PageFile`]), for anyone who
/// may read a book holding it. The URL names the content, so the browser
/// keeps it for good; a shared cache, which could hand it to anyone, does
/// not keep it.
async fn page_bytes(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(file): UrlPath<String>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let (hex, rest) = file.split_once('.').ok_or(Failure::NotFound)?;
    let hash = blake3::Hash::from_hex(hex).map_err(|_| Failure::NotFound)?;
    let (want, ext) = page_file(rest).ok_or(Failure::NotFound)?;
    let content_type = content_type(ext).ok_or(Failure::NotFound)?;
    let etag = match want {
        PageFile::Page => format!("\"{hex}\""),
        _ => format!("\"{hex}.{rest}\""),
    };
    if headers
        .get(IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return Ok((StatusCode::NOT_MODIFIED, [(ETAG, etag)]).into_response());
    }

    let ext = ext.to_owned();
    let inner = Arc::clone(&state.inner);
    let bytes = state
        .query(move |c| {
            if !c.page_seen(&hash, |series| me.sees(series))? {
                return Err(Failure::NotFound);
            }
            let copy = match want {
                PageFile::Page => None,
                PageFile::Copy(kind, width, version) => c
                    .has_copy(&hash, kind, width, version)?
                    .then(|| inner.blobs.copy_path_of(&hash, kind, width, version, &ext)),
                PageFile::Old(width, version) => c
                    .has_old_copy(&hash, width, version, &ext)?
                    .then(|| inner.blobs.variant_path(&hash, width, version, &ext)),
            };
            match (&want, copy) {
                (PageFile::Page, _) => {}
                (_, None) => return Err(Failure::NotFound),
                (_, Some(path)) => {
                    return std::fs::read(&path)
                        .map_err(|e| Failure::Internal(format!("{}: {e}", path.display())));
                }
            }
            let page = c.page_by_hash(&hash)?.ok_or(Failure::NotFound)?;
            if page.format != ext {
                return Err(Failure::NotFound);
            }
            let read = match (page.offset, &page.original) {
                // Inside its book's file, in the blob store.
                (Some(offset), Some((book, ext))) => {
                    read_range(&inner.blobs.path(book, ext), offset, page.length)
                }
                // A book not in the blob store yet: its file in the library.
                (Some(offset), None) => {
                    let path = inside(&inner.library, &page.book_path)?;
                    read_range(&path, offset, page.length)
                }
                (None, _) => std::fs::read(inner.blobs.path(&hash, &page.format)),
            };
            read.map_err(|e| Failure::Internal(format!("{}: {e}", page.book_path)))
        })
        .await?;
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static(content_type)),
        (
            CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=31536000, immutable"),
        ),
        (
            ETAG,
            HeaderValue::from_str(&etag).map_err(|e| Failure::Internal(e.to_string()))?,
        ),
    ];
    Ok((headers, bytes).into_response())
}

/// `GET /v/<hash>.<ext>`: a photo set's video as it is (M10), for anyone who
/// may read a book holding it. Immutable like a page, and sent in byte
/// ranges (`Range`, 206), as players ask, straight from its book's file.
async fn video_bytes(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath(file): UrlPath<String>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let (hex, ext) = file.split_once('.').ok_or(Failure::NotFound)?;
    let hash = blake3::Hash::from_hex(hex).map_err(|_| Failure::NotFound)?;
    let content_type = crate::video::content_type(ext).ok_or(Failure::NotFound)?;
    let etag = format!("\"{hex}\"");
    if headers
        .get(IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return Ok((StatusCode::NOT_MODIFIED, [(ETAG, etag)]).into_response());
    }
    let ext = ext.to_owned();
    let inner = Arc::clone(&state.inner);
    // The file it is in, and where in it.
    let (path, base, len) = state
        .query(move |c| {
            let place = c
                .video_by_hash(&hash)?
                .into_iter()
                .find(|(book, _)| book_for(c, &me, *book).is_ok())
                .map(|(_, place)| place)
                .ok_or(Failure::NotFound)?;
            if place.format != ext {
                return Err(Failure::NotFound);
            }
            Ok(match (place.offset, &place.original) {
                (Some(offset), Some((book, book_ext))) => {
                    (inner.blobs.path(book, book_ext), offset, place.length)
                }
                (Some(offset), None) => (
                    inside(&inner.library, &place.book_path)?,
                    offset,
                    place.length,
                ),
                (None, _) => (inner.blobs.path(&hash, &place.format), 0, place.length),
            })
        })
        .await?;
    let asked = headers.get(RANGE).and_then(|v| v.to_str().ok());
    let (status, from, to) = match crate::zipstream::range(asked, len) {
        Ok(None) => (StatusCode::OK, 0, len),
        Ok(Some((from, to))) => (StatusCode::PARTIAL_CONTENT, from, to),
        Err(crate::zipstream::Unsatisfiable) => {
            return Ok((
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(CONTENT_RANGE, format!("bytes */{len}"))],
            )
                .into_response());
        }
    };
    let body = download::spawn(to - from, move |out| {
        use std::io::{Read as _, Seek as _, SeekFrom};
        let mut f = std::fs::File::open(&path)?;
        f.seek(SeekFrom::Start(base + from))?;
        let copied = io::copy(&mut f.take(to - from), out)?;
        if copied != to - from {
            return Err(io::Error::other(
                "a video is shorter than the catalogue says",
            ));
        }
        Ok(())
    });
    let mut response = (
        status,
        [
            (CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (
                CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=31536000, immutable"),
            ),
            (ACCEPT_RANGES, HeaderValue::from_static("bytes")),
            (
                ETAG,
                HeaderValue::from_str(&etag).map_err(|e| Failure::Internal(e.to_string()))?,
            ),
        ],
        axum::body::Body::new(body),
    )
        .into_response();
    if status == StatusCode::PARTIAL_CONTENT {
        response.headers_mut().insert(
            CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {from}-{}/{len}", to - 1))
                .map_err(|e| Failure::Internal(e.to_string()))?,
        );
    }
    Ok(response)
}

/// A variant's width or version as written in a URL: digits only, no
/// leading zero, so each variant has exactly one URL.
fn number(w: &str) -> Option<u32> {
    if w.is_empty() || w.len() > 5 || w.starts_with('0') || !w.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    w.parse().ok()
}

/// Joins a catalogue path onto the library, refusing anything that could
/// step outside it.
fn inside(root: &Path, rel: &str) -> Result<PathBuf, Failure> {
    let rel = Path::new(rel);
    if rel.components().all(|c| matches!(c, Component::Normal(_))) {
        Ok(root.join(rel))
    } else {
        Err(Failure::Internal(format!(
            "unsafe path in catalogue: {}",
            rel.display()
        )))
    }
}

fn read_range(path: &Path, offset: u64, length: u64) -> io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; usize::try_from(length).map_err(io::Error::other)?];
    crate::system::read_exact_at(&file, &mut buf, offset)?;
    Ok(buf)
}

fn content_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "jpg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "jxl" => "image/jxl",
        "heic" => "image/heic",
        _ => return None,
    })
}

/// Serves on `listener` until `shutdown` resolves, then finishes open requests.
pub async fn serve<F>(listener: TcpListener, state: AppState, shutdown: F) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    // The reading progress restored takeouts hand over, kept for their
    // accounts: at the start, then every few seconds.
    let restored = state.clone();
    tokio::spawn(async move {
        loop {
            let data = restored.data_dir().to_path_buf();
            if !crate::restore::pending(&data).is_empty() {
                let _ = restored
                    .accounts(move |a| Ok(crate::restore::apply_progress(&data, a)))
                    .await;
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
    .await
}

/// `koma serve`, and `koma run`, which keeps `worker` beside it.
pub fn run(
    listen: SocketAddr,
    paths: &Paths,
    auth_config: auth::Config,
    updates: crate::update::Updates,
    worker: Option<crate::together::Worker>,
) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            log::error("serve: cannot start runtime", &[("error", &e.to_string())]);
            return ExitCode::FAILURE;
        }
    };
    let state = AppState::with_updates(paths, auth_config, updates);
    let result = runtime.block_on(async {
        let listener = TcpListener::bind(listen).await?;
        // It goes on: the pages and /healthz say so too.
        if let Err(e) = crate::schema::none_newer(&paths.data) {
            log::error("serve: cannot answer pages", &[("error", &e.to_string())]);
        }
        // No account yet: the code to make the admin, in the log from the start.
        match state.accounts(|a| Ok(a.count()?)).await {
            Ok(0) => drop(auth::setup_code(&state)),
            _ => auth::keep_for_the_desktop(&paths.data, None),
        }
        log::info(
            "serve: listening",
            &[
                ("addr", &listener.local_addr()?.to_string()),
                ("library", &paths.library.to_string_lossy()),
                ("data", &paths.data.to_string_lossy()),
            ],
        );
        tokio::spawn(crate::update::keep_looking(state.clone()));
        let Some(worker) = worker else {
            return serve(listener, state, signal::shutdown()).await;
        };
        let (over, serve_over) = tokio::sync::oneshot::channel::<()>();
        let served = async {
            let result = serve(listener, state, signal::shutdown()).await;
            drop(over);
            result
        };
        let stop = async {
            tokio::select! {
                () = signal::shutdown() => {}
                _ = serve_over => {}
            }
        };
        tokio::join!(served, worker.keep(stop)).0
    });
    match result {
        Ok(()) => {
            log::info("serve: stopped", &[]);
            ExitCode::SUCCESS
        }
        Err(e) => {
            log::error(
                "serve: failed",
                &[("addr", &listen.to_string()), ("error", &e.to_string())],
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_library() {
        let root = Path::new("/library");
        assert!(inside(root, "Starfall/v01.cbz").is_ok());
        assert!(inside(root, "../etc/passwd").is_err());
        assert!(inside(root, "/etc/passwd").is_err());
        assert!(inside(root, "a/./b.cbz").is_ok()); // "." is dropped by components()
    }
}
