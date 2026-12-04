//! The converter's pages and settings in `koma serve` (M9, wave 3; the
//! worker's side is [`crate::convert`]): Convert pages, opened from a
//! series' menu or its select mode, which queues a `convert` change; the
//! admin's converter settings on Jobs (how long originals are kept, the
//! night window); Run now; and asking for failed page copies to be tried
//! again.

use axum::Extension;
use axum::extract::{RawQuery, State};
use axum::response::{Html, IntoResponse, Response};
use serde_json::json;

use crate::auth::{Viewer, field, form, see_other};
use crate::convert::{self, Preset, Window, settings};
use crate::curate::{list_names, may_organise, query_ids, refuse};
use crate::estimate;
use crate::libraries::library_of;
use crate::serve::{AppState, Failure};

/// A book as Convert pages shows it.
pub struct ConvertBook {
    pub id: i64,
    pub label: String,
    pub size: u64,
    /// Why it would be left as it is, if it would.
    pub left: Option<&'static str>,
}

/// What Convert pages acts on (M9, wave 4a): books picked in a series'
/// select mode, a series, a collection or a library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Picked(Vec<i64>),
    Series(i64),
    Collection(String, String),
    Library(String),
}

impl Scope {
    /// `b=…&b=…`, `s=<id>`, `l=<folder>&c=<collection>` or `l=<folder>`.
    pub fn parse(q: Option<&str>) -> Option<Scope> {
        let books = query_ids(q, "b");
        if !books.is_empty() {
            return Some(Scope::Picked(books));
        }
        if let Some(s) = query_ids(q, "s").first() {
            return Some(Scope::Series(*s));
        }
        let library = crate::curate::query_all(q, "l").into_iter().next()?;
        Some(match crate::curate::query_all(q, "c").into_iter().next() {
            Some(c) if !c.is_empty() => Scope::Collection(library, c),
            _ => Scope::Library(library),
        })
    }

    /// The query that asks for it.
    pub fn query(&self) -> String {
        use crate::libraries::encode_path_part as enc;
        match self {
            Scope::Picked(b) => b
                .iter()
                .map(|b| format!("b={b}"))
                .collect::<Vec<_>>()
                .join("&"),
            Scope::Series(s) => format!("s={s}"),
            Scope::Collection(l, c) => format!("l={}&c={}", enc(l), enc(c)),
            Scope::Library(l) => format!("l={}", enc(l)),
        }
    }
}

/// What Convert pages acts on, read from the catalogue: its books (those
/// the viewer may convert), what it is called, where Cancel goes, and the
/// wider scopes it can switch to.
pub struct Asked {
    pub scope: Scope,
    pub books: Vec<ConvertBook>,
    /// `Harbor of Lanterns`, `the Moonforge collection`, `the Manga library`.
    pub name: String,
    /// The page it was opened from: its URL and name.
    pub back: (String, String),
    /// The scopes to switch to: label, scope, whether it is this one.
    pub scopes: Vec<(String, Scope, bool)>,
}

/// The books of a library, or of one of its collections, present and not
/// in the trash, in shelf order.
fn shelf_books(
    c: &crate::catalog::Catalog,
    library: &str,
    collection: Option<&str>,
) -> Result<Vec<i64>, crate::catalog::Error> {
    let mut stmt = c.conn.prepare_cached(
        "SELECT b.id FROM books b JOIN series s ON s.id = b.series_id
         WHERE s.library = ?1 AND (?2 IS NULL OR s.collection = ?2)
           AND b.gone IS NULL AND b.trash IS NULL AND substr(s.path, 1, 1) <> char(0)
         ORDER BY s.name COLLATE natsort, b.path COLLATE natsort",
    )?;
    stmt.query_map(rusqlite::params![library, collection], |r| r.get(0))?
        .collect()
}

/// The books asked for: those the viewer may convert, all in one series
/// when picked.
async fn asked(state: &AppState, me: &Viewer, scope: Scope) -> Result<Asked, Failure> {
    let viewer = me.clone();
    let found = state
        .query(move |c| {
            let libraries =
                crate::libraries::Library::all(c.library_keys()?, &c.library_settings()?);
            let library = |folder: &str| libraries.iter().find(|l| l.folder == folder).cloned();
            // The series the books are in, when one is.
            let (ids, series): (Vec<i64>, Option<crate::catalog::Series>) = match &scope {
                Scope::Picked(b) => {
                    let first = b.iter().find_map(|id| c.book(*id).ok().flatten());
                    let series = match first {
                        Some(f) => c.series_by_id(f.series_id)?,
                        None => None,
                    };
                    (b.clone(), series)
                }
                Scope::Series(s) => (
                    c.books(*s)?.into_iter().map(|b| b.id).collect(),
                    c.series_by_id(*s)?,
                ),
                Scope::Collection(l, col) => (shelf_books(c, l, Some(col))?, None),
                Scope::Library(l) => (shelf_books(c, l, None)?, None),
            };
            let folder = match (&scope, &series) {
                (_, Some(s)) => library_of(&s.path).to_owned(),
                (Scope::Collection(l, _) | Scope::Library(l), None) => l.clone(),
                _ => return Ok(None),
            };
            let Some(lib) = library(&folder) else {
                return Ok(None);
            };
            if !lib.visible_to(viewer.id) || !may_organise(&viewer, &folder) {
                return Ok(None);
            }
            let mut out = Vec::new();
            for id in ids {
                let Some(book) = c.book(id)? else { continue };
                if series.as_ref().is_some_and(|s| s.id != book.series_id) {
                    continue;
                }
                let Some(s) = c.series_by_id(book.series_id)? else {
                    continue;
                };
                if !viewer.sees(&s.path) || library_of(&s.path) != folder {
                    return Ok(None);
                }
                let label = match c.book_label(book.id)? {
                    Some((name, number, kind, _)) => {
                        let b = crate::ui::library::book_label(&name, number, kind.as_deref());
                        if series.is_some() {
                            b
                        } else {
                            format!("{} · {b}", s.name)
                        }
                    }
                    None => book.name.clone(),
                };
                out.push(ConvertBook {
                    id: book.id,
                    label,
                    size: book.size,
                    left: c.convert_blocker(book.id)?,
                });
            }
            let collection = match (&scope, &series) {
                (Scope::Collection(_, col), _) => Some(col.clone()),
                (_, Some(s)) => c.series_collection(s.id)?.filter(|col| !col.is_empty()),
                _ => None,
            };
            let lib_scope = Scope::Library(folder.clone());
            let col_scope = collection
                .clone()
                .map(|col| Scope::Collection(folder.clone(), col));
            let mut scopes = Vec::new();
            if let Scope::Picked(b) = &scope {
                scopes.push((format!("Picked ({})", b.len()), scope.clone(), true));
            }
            if let Some(s) = &series {
                scopes.push((
                    "This series".to_owned(),
                    Scope::Series(s.id),
                    scope == Scope::Series(s.id),
                ));
            }
            if let Some(cs) = &col_scope
                && let Scope::Collection(_, col) = cs
            {
                scopes.push((format!("{col} collection"), cs.clone(), &scope == cs));
            }
            scopes.push((
                format!("{} library", lib.name),
                lib_scope.clone(),
                scope == lib_scope,
            ));
            let (name, back) = match (&scope, &series) {
                (Scope::Picked(_) | Scope::Series(_), Some(s)) => {
                    (s.name.clone(), (format!("/s/{}", s.id), s.name.clone()))
                }
                (Scope::Collection(_, col), _) => (
                    format!("the {col} collection"),
                    (
                        format!(
                            "{}?c={}",
                            lib.url(),
                            crate::libraries::encode_path_part(col)
                        ),
                        col.clone(),
                    ),
                ),
                _ => (
                    format!("the {} library", lib.name),
                    (lib.url(), lib.name.clone()),
                ),
            };
            Ok(Some(Asked {
                scope: scope.clone(),
                books: out,
                name,
                back,
                scopes,
            }))
        })
        .await?;
    found.ok_or_else(|| refuse(me))
}

/// Pages of the books that the Default preset needs more memory for than
/// the process may use (M9, wave 6): libaom takes about 28 bytes a pixel,
/// so a 50 MP photo wants 1.7 GB. They are optimized all the same, one at
/// a time; Optimize Pages says so and asks for it to be accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heavy {
    pub pages: i64,
    /// The largest of them, as displayed.
    pub largest: (u32, u32),
    /// What the largest needs, and what the process may use.
    pub need: u64,
    pub memory: u64,
}

/// [`Heavy`] for these books, if any of their pages is.
async fn heavy(state: &AppState, books: &[&ConvertBook]) -> Result<Option<Heavy>, Failure> {
    let ids: Vec<i64> = books.iter().map(|b| b.id).collect();
    let memory = convert::memory();
    let found = state
        .query(move |c| {
            let mut stmt = c.conn.prepare_cached(
                "SELECT width, height FROM pages
                 WHERE book_id = ?1 AND format <> 'avif' AND width IS NOT NULL AND height IS NOT NULL",
            )?;
            let (mut pages, mut largest) = (0i64, (0u32, 0u32));
            for id in ids {
                let sizes = stmt.query_map([id], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?)))?;
                for size in sizes {
                    let (w, h) = size?;
                    let pixels = u64::from(w) * u64::from(h);
                    if convert::memory_for(pixels) > memory {
                        pages += 1;
                        if pixels > u64::from(largest.0) * u64::from(largest.1) {
                            largest = (w, h);
                        }
                    }
                }
            }
            Ok((pages, largest))
        })
        .await?;
    let (pages, largest) = found;
    Ok((pages > 0).then(|| Heavy {
        pages,
        largest,
        need: convert::memory_for(u64::from(largest.0) * u64::from(largest.1)),
        memory,
    }))
}

/// The estimates of every preset for the books that would be converted,
/// with their samples; the samples not done yet are asked of the worker.
async fn estimates(
    state: &AppState,
    books: &[ConvertBook],
) -> Result<Vec<(Preset, estimate::Estimate, Vec<estimate::Sample>)>, Failure> {
    let going: Vec<(i64, u64)> = books
        .iter()
        .filter(|b| b.left.is_none())
        .map(|b| (b.id, b.size))
        .collect();
    let mut all = state.query(move |c| Ok(estimate::all(c, &going)?)).await?;
    let mut out = Vec::new();
    let mut missing = Vec::new();
    for preset in Preset::ALL {
        let Some((e, samples)) = all.remove(preset.as_str()) else {
            continue;
        };
        if e.done < e.samples {
            let hashes: Vec<blake3::Hash> = samples.iter().map(|s| s.hash).collect();
            let not_done = state
                .query(move |c| {
                    let mut out = Vec::new();
                    for h in hashes {
                        if c.sample_done(&h, preset)?.is_none() {
                            out.push((h, preset));
                        }
                    }
                    Ok(out)
                })
                .await?;
            missing.extend(not_done);
        }
        out.push((preset, e, samples));
    }
    if !missing.is_empty() {
        state
            .accounts(move |a| Ok(estimate::ask(a, &missing)?))
            .await?;
    }
    Ok(out)
}

/// `GET /convert?…` (see [`Scope::parse`]), with `cmp=<preset>&p=<sample>`
/// for the compare: the presets with their estimates, a sample page before
/// and after, what is converted and what is left, when it runs, and that
/// the originals are kept.
pub async fn convert_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let scope = Scope::parse(q.as_deref()).ok_or(Failure::NotFound)?;
    let a = asked(&state, &me, scope).await?;
    let (days, window) = state
        .accounts(|a| Ok((convert::kept_days(a), convert::window(a))))
        .await?;
    let estimates = estimates(&state, &a.books).await?;
    let going: Vec<&ConvertBook> = a.books.iter().filter(|b| b.left.is_none()).collect();
    let heavy = heavy(&state, &going).await?;
    let cmp = crate::serve::query_value(q.as_deref(), "cmp")
        .and_then(|p| Preset::parse(&p))
        .unwrap_or(Preset::Default);
    let picked: usize = crate::serve::query_value(q.as_deref(), "p")
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    // The compare's samples, the least saved first, with what they came to.
    let samples: Vec<estimate::Sample> = estimates
        .iter()
        .find(|e| e.0 == cmp)
        .map(|e| e.2.clone())
        .unwrap_or_default();
    let shown = state
        .query(move |c| {
            let mut out = Vec::new();
            for s in samples {
                let done = c.sample_done(&s.hash, cmp)?;
                let version = c.copies_version(&s.hash)?.unwrap_or(crate::copies::VERSION);
                let thumb = c
                    .copies_of(&s.hash)?
                    .into_iter()
                    .find(|k| k.0 == crate::copies::Kind::Thumb)
                    .map(|(kind, width, _)| {
                        crate::copies::url(&s.hash, kind, width, version, "jpg")
                    });
                let label = c
                    .book_label(s.book)?
                    .map(|(name, number, kind, _)| {
                        crate::ui::library::book_label(&name, number, kind.as_deref())
                    })
                    .unwrap_or_default();
                out.push(crate::ui::organise::ConvertSample {
                    label: format!("{label}, page {}", s.number + 1),
                    before: (
                        format!("/p/{}.{}", s.hash.to_hex(), s.format),
                        s.format.clone(),
                        s.length,
                    ),
                    after: done.as_ref().map(|d| match &d.after {
                        Some((h, f)) => (
                            Some(format!("/convert/sample/{}.{f}", h.to_hex())),
                            f.clone(),
                            d.length,
                        ),
                        None => (None, s.format.clone(), s.length),
                    }),
                    thumb: thumb.unwrap_or_else(|| format!("/p/{}.{}", s.hash.to_hex(), s.format)),
                });
            }
            Ok(out)
        })
        .await?;
    let mut shown = shown;
    // The least saved first: what to look at to judge a preset.
    shown.sort_by(|x, y| {
        let ratio = |s: &crate::ui::organise::ConvertSample| {
            s.after
                .as_ref()
                .map_or(2.0, |a| a.2 as f64 / s.before.2.max(1) as f64)
        };
        ratio(y).total_cmp(&ratio(x))
    });
    let html = crate::ui::organise::convert_page(&crate::ui::organise::ConvertPage {
        theme: me.theme,
        follow: me.follow,
        back: (&a.back.0, &a.back.1),
        name: &a.name,
        query: &a.scope.query(),
        scopes: &a
            .scopes
            .iter()
            .map(|(label, s, on)| (label.clone(), s.query(), *on))
            .collect::<Vec<_>>(),
        picked: matches!(a.scope, Scope::Picked(_)),
        books: &a.books,
        days,
        window: window.map(|w| w.label()),
        estimates: &estimates
            .iter()
            .map(|(p, e, _)| (*p, e.clone()))
            .collect::<Vec<_>>(),
        cmp,
        samples: &shown,
        picked_sample: picked.min(shown.len().saturating_sub(1)),
        heavy: heavy.as_ref(),
        unaccepted: crate::serve::query_value(q.as_deref(), "heavy").is_some(),
    });
    Ok(Html(html.into_string()).into_response())
}

/// `GET /convert/estimate?…`: whether every sample of the page's estimates
/// is done (its script reloads the page then), as JSON.
pub async fn estimate_ready(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let scope = Scope::parse(q.as_deref()).ok_or(Failure::NotFound)?;
    let a = asked(&state, &me, scope).await?;
    let e = estimates(&state, &a.books).await?;
    let ready = e.iter().all(|(_, e, _)| e.done == e.samples);
    let (done, total) = e
        .iter()
        .fold((0, 0), |(d, t), (_, e, _)| (d + e.done, t + e.samples));
    Ok((
        [
            (axum::http::header::CACHE_CONTROL, "no-store"),
            (axum::http::header::CONTENT_TYPE, "application/json"),
        ],
        json!({ "ready": ready, "done": done, "total": total }).to_string(),
    )
        .into_response())
}

/// `GET /convert/sample/<hash>.<ext>`: a sample page as a preset made it,
/// for the compare. Only converted samples are served.
pub async fn sample_bytes(
    State(state): State<AppState>,
    axum::extract::Path(file): axum::extract::Path<String>,
) -> Result<Response, Failure> {
    let (hex, ext) = file.split_once('.').ok_or(Failure::NotFound)?;
    let hash = blake3::Hash::from_hex(hex).map_err(|_| Failure::NotFound)?;
    let content_type = match ext {
        "avif" => "image/avif",
        "webp" => "image/webp",
        _ => return Err(Failure::NotFound),
    };
    let ext = ext.to_owned();
    let path = state.blobs().path(&hash, &ext);
    let bytes = state
        .query(move |c| {
            if !c.is_sample(&hash, &ext)? {
                return Err(Failure::NotFound);
            }
            std::fs::read(&path).map_err(|_| Failure::NotFound)
        })
        .await?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CACHE_CONTROL, "private, max-age=86400"),
        ],
        bytes,
    )
        .into_response())
}

/// `POST /convert`: books `b` with `preset`, queued as one change; `scope`
/// (its query) names it.
pub async fn convert_apply(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let preset = Preset::parse(field(&f, "preset")).ok_or(Failure::NotFound)?;
    let scope = Scope::parse(Some(field(&f, "scope"))).ok_or(Failure::NotFound)?;
    let a = asked(&state, &me, scope).await?;
    let books: Vec<&ConvertBook> = a.books.iter().filter(|b| b.left.is_none()).collect();
    if books.is_empty() {
        return Ok(see_other(&a.back.0));
    }
    // Pages that need more memory than there is go only once that is
    // accepted; without it the page is shown again, the warning marked.
    if preset == Preset::Default
        && field(&f, "heavy") != "1"
        && heavy(&state, &books).await?.is_some()
    {
        return Ok(see_other(&format!("/convert?{}&heavy=1", a.scope.query())));
    }
    let title = match &a.scope {
        Scope::Picked(_) => {
            let names: Vec<&str> = books.iter().map(|b| b.label.as_str()).collect();
            format!(
                "Optimize {} of {} to {}",
                list_names(&names),
                a.name,
                preset.pages()
            )
        }
        _ => format!("Optimize {} to {}", a.name, preset.pages()),
    };
    let ids: Vec<i64> = books.iter().map(|b| b.id).collect();
    let (id, name) = (me.id, me.name.clone());
    let payload = json!({ "books": ids, "preset": preset.as_str() }).to_string();
    let op = state
        .accounts(move |a| Ok(a.queue_op(id, &name, "convert", &payload, &title)?))
        .await?;
    crate::log::info(
        "serve: conversion queued",
        &[("change", &op.to_string()), ("by", &me.name)],
    );
    Ok(see_other("/jobs"))
}

/// `POST /jobs/converter` (the admin): `days` originals are kept, or the
/// night window (`window` on or off, from `start` to `end`, `tz` minutes
/// behind UTC as the browser says).
pub async fn converter_settings(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    crate::auth::admin_only(&me, "set up page optimizing")?;
    let f = form(&body);
    if !field(&f, "days").is_empty() {
        let days: i64 = field(&f, "days").parse().map_err(|_| Failure::NotFound)?;
        if !convert::KEEP_CHOICES.contains(&days) {
            return Err(Failure::NotFound);
        }
        state
            .accounts(move |a| Ok(a.set_setting(settings::KEPT_DAYS, &days.to_string())?))
            .await?;
    }
    match field(&f, "window") {
        "off" => {
            state
                .accounts(|a| Ok(a.remove_setting(settings::WINDOW)?))
                .await?
        }
        "on" => {
            let w = Window::parse(&format!(
                "{},{},{}",
                field(&f, "start"),
                field(&f, "end"),
                field(&f, "tz").parse::<i32>().unwrap_or(0)
            ))
            .ok_or(Failure::NotFound)?;
            state
                .accounts(move |a| Ok(a.set_setting(settings::WINDOW, &w.store())?))
                .await?;
        }
        _ => {}
    }
    Ok(see_other("/jobs#converter"))
}

/// `POST /jobs/copies` (the admin): pages whose copies failed are tried
/// again, at the worker's next look.
pub async fn retry_copies(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    crate::auth::admin_only(&me, "try page copies again")?;
    let now = crate::accounts::now().to_string();
    state
        .accounts(move |a| Ok(a.set_setting(settings::RETRY_COPIES, &now)?))
        .await?;
    Ok(see_other("/jobs?copies#copies"))
}

/// The preset a library's new uploads are converted with, from its
/// editor's `convert` field (`off`, or a preset): kept in accounts.db at
/// once, not queued (nothing changes in the catalogue).
pub async fn set_upload_preset(state: &AppState, folder: &str, value: &str) -> Result<(), Failure> {
    let key = settings::uploads(folder);
    match Preset::parse(value) {
        Some(p) => {
            state
                .accounts(move |a| Ok(a.set_setting(&key, p.as_str())?))
                .await
        }
        None if value == "off" => state.accounts(move |a| Ok(a.remove_setting(&key)?)).await,
        None => Ok(()),
    }
}

/// The admin's converter settings and page copies, for Jobs.
pub struct Converter {
    pub days: i64,
    pub window: Option<Window>,
    /// Originals kept, and their bytes.
    pub kept: (i64, u64),
    pub copies: crate::catalog::CopyStatus,
}

pub async fn converter(state: &AppState) -> Result<Converter, Failure> {
    let (days, window) = state
        .accounts(|a| Ok((convert::kept_days(a), convert::window(a))))
        .await?;
    let (kept, copies) = match state
        .query(|c| Ok((c.kept_totals()?, c.copy_status(crate::copies::VERSION)?)))
        .await
    {
        Err(Failure::NotScanned) => Default::default(),
        other => other?,
    };
    Ok(Converter {
        days,
        window,
        kept,
        copies,
    })
}
