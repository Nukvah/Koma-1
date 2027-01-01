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
use crate::libraries::library_of;
use crate::preview;
use crate::serve::{AppState, Failure};
use rusqlite::OptionalExtension;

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
    /// The books, but those Optimize has done what it can with.
    pub books: Vec<ConvertBook>,
    /// Those: converted by Koma-1, or gone through with no page smaller.
    pub optimized: usize,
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
            let before = out.len();
            out.retain(|b| !crate::convert::optimized(b.left));
            Ok(Some(Asked {
                scope: scope.clone(),
                optimized: before - out.len(),
                books: out,
                name,
                back,
                scopes,
            }))
        })
        .await?;
    found.ok_or_else(|| refuse(me))
}

/// Pages shown in the preview's strip: the heaviest for their pixels.
const HEAVIEST: usize = 12;

/// Pages of the books that the Default preset needs more memory for than
/// the process may use (M9, wave 6): av1-tracer takes about 30 bytes a
/// pixel, so a 50 MP photo wants 1.5 GB. They are optimized all the same, one at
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

/// `GET /convert?…` (see [`Scope::parse`]), with `cmp=<preset>&p=<page>`
/// for the preview: the presets with the pages each converts, the books
/// ranked by bits per pixel to pick from, the preview of the heaviest
/// pages at 1:1, what is left as it is, when it runs, and that the
/// originals are kept.
pub async fn convert_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    use crate::ui::organise::{ConvertWeight, PreviewPage};
    let scope = Scope::parse(q.as_deref()).ok_or(Failure::NotFound)?;
    let a = asked(&state, &me, scope).await?;
    let (days, window) = state
        .accounts(|a| Ok((convert::kept_days(a), convert::window(a))))
        .await?;
    let heavy = {
        let going: Vec<&ConvertBook> = a.books.iter().filter(|b| b.left.is_none()).collect();
        heavy(&state, &going).await?
    };
    let cmp = crate::serve::query_value(q.as_deref(), "cmp")
        .and_then(|p| Preset::parse(&p))
        .unwrap_or(Preset::Default);
    let picked: usize = crate::serve::query_value(q.as_deref(), "p")
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    let going: Vec<i64> = a
        .books
        .iter()
        .filter(|b| b.left.is_none())
        .map(|b| b.id)
        .collect();
    let (weights, presets, pages, moving) = state
        .query(move |c| {
            let weights = c.book_weights(&going)?;
            let moving = c.moving_pages(&going)?;
            let mut presets = Vec::new();
            for p in Preset::ALL {
                presets.push((p, c.preset_pages(&going, p)?));
            }
            let mut pages = Vec::new();
            for h in c.heaviest_pages(&going, cmp, HEAVIEST)? {
                let version = c.copies_version(&h.hash)?.unwrap_or(crate::copies::VERSION);
                let thumb = c
                    .copies_of(&h.hash)?
                    .into_iter()
                    .find(|k| k.0 == crate::copies::Kind::Thumb)
                    .map(|(kind, width, _)| {
                        crate::copies::url(&h.hash, kind, width, version, "jpg")
                    });
                let label = c
                    .book_label(h.book)?
                    .map(|(name, number, kind, _)| {
                        crate::ui::library::book_label(&name, number, kind.as_deref())
                    })
                    .unwrap_or_default();
                let url = format!("/p/{}.{}", h.hash.to_hex(), h.format);
                pages.push(PreviewPage {
                    label: format!("{label}, page {}", h.number + 1),
                    hash: h.hash.to_hex().to_string(),
                    thumb: thumb.unwrap_or_else(|| url.clone()),
                    url,
                    format: h.format.clone(),
                    length: h.length,
                    width: h.width,
                    height: h.height,
                    bpp: h.bpp(),
                });
            }
            Ok((weights, presets, pages, moving))
        })
        .await?;
    // The heaviest for their pixels first: the most to take off.
    let mut ranked: Vec<ConvertWeight> = a
        .books
        .iter()
        .filter(|b| b.left.is_none())
        .map(|b| {
            let w = weights.iter().find(|w| w.id == b.id);
            ConvertWeight {
                id: b.id,
                label: b.label.clone(),
                size: b.size,
                bpp: w.map_or(0.0, |w| w.bpp()),
                pages: w.map_or(0, |w| w.pages),
            }
        })
        .collect();
    ranked.sort_by(|x, y| y.bpp.total_cmp(&x.bpp));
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
        ranked: &ranked,
        days,
        window: window.map(|w| w.label()),
        presets: &presets,
        cmp,
        pages: &pages,
        picked_page: picked.min(pages.len().saturating_sub(1)),
        heavy: heavy.as_ref(),
        unaccepted: crate::serve::query_value(q.as_deref(), "heavy").is_some(),
        moving,
        optimized: a.optimized,
    });
    Ok(Html(html.into_string()).into_response())
}

/// The part of a page a preview asks for (`pg`, `preset`, `x`, `y`, `w`,
/// `ht`), if the viewer may convert the page's book: the part, cut to the
/// page, and the page.
async fn preview_part(
    state: &AppState,
    me: &Viewer,
    q: Option<&str>,
) -> Result<(preview::Part, preview::HeavyPage), Failure> {
    let value = |k: &str| crate::serve::query_value(q, k);
    let number = |k: &str| -> Result<u32, Failure> {
        value(k)
            .and_then(|v| v.parse().ok())
            .ok_or(Failure::NotFound)
    };
    let hash = value("pg")
        .and_then(|h| blake3::Hash::from_hex(h).ok())
        .ok_or(Failure::NotFound)?;
    let preset = value("preset")
        .and_then(|p| Preset::parse(&p))
        .ok_or(Failure::NotFound)?;
    let (x, y, w, h) = (number("x")?, number("y")?, number("w")?, number("ht")?);
    let viewer = me.clone();
    let page = state
        .query(move |c| {
            let book: Option<(i64, String)> = c
                .conn
                .query_row(
                    "SELECT b.id, s.path FROM pages p JOIN books b ON b.id = p.book_id
                     JOIN series s ON s.id = b.series_id
                     WHERE p.hash = ?1 AND b.gone IS NULL AND b.trash IS NULL LIMIT 1",
                    [hash.as_bytes()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((book, path)) = book else {
                return Ok(None);
            };
            if !viewer.sees(&path) || !may_organise(&viewer, library_of(&path)) {
                return Ok(None);
            }
            Ok(c.page_of(&[book], &hash)?)
        })
        .await?
        .ok_or(Failure::NotFound)?;
    if w == 0 || h == 0 || x >= page.width || y >= page.height {
        return Err(Failure::NotFound);
    }
    let part = preview::Part {
        hash,
        preset,
        x,
        y,
        w: w.min(preview::MOST_SIDE).min(page.width - x),
        h: h.min(preview::MOST_SIDE).min(page.height - y),
    };
    Ok((part, page))
}

/// `GET /convert/preview?pg=<page>&preset=…&x=…&y=…&w=…&ht=…`: the part
/// of a page in view, as the preset makes it, as JSON: not ready yet (the
/// worker is asked, a lease the page renews as it looks), what it came to
/// and where to fetch it, or that the preset leaves the page as it is.
pub async fn preview_ready(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let (part, page) = preview_part(&state, &me, q.as_deref()).await?;
    let made = state.query(move |c| Ok(c.preview_made(&part)?)).await?;
    let body = match made {
        None => {
            state.accounts(move |a| Ok(preview::ask(a, part)?)).await?;
            json!({ "ready": false })
        }
        Some(m) => {
            let pixels = u64::from(part.w) * u64::from(part.h);
            json!({
                "ready": true,
                "x": part.x, "y": part.y, "w": part.w, "h": part.h,
                "format": m.format,
                "length": m.length,
                "bpp": m.format.as_ref().map(|_| preview::bpp(m.length, pixels)),
                "page_bpp": page.bpp(),
                "ms": m.ms,
                "url": m.format.as_ref().map(|_| format!(
                    "/convert/preview/part?pg={}&preset={}&x={}&y={}&w={}&ht={}",
                    part.hash.to_hex(), part.preset.as_str(), part.x, part.y, part.w, part.h
                )),
            })
        }
    };
    Ok((
        [
            (axum::http::header::CACHE_CONTROL, "no-store"),
            (axum::http::header::CONTENT_TYPE, "application/json"),
        ],
        body.to_string(),
    )
        .into_response())
}

/// `GET /convert/preview/part?…`: a part's bytes, once made.
pub async fn preview_bytes(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let (part, _) = preview_part(&state, &me, q.as_deref()).await?;
    let (bytes, format) = state
        .query(move |c| Ok(c.preview_bytes(&part)?))
        .await?
        .ok_or(Failure::NotFound)?;
    let content_type = match format.as_str() {
        "avif" => "image/avif",
        "webp" => "image/webp",
        _ => return Err(Failure::NotFound),
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CACHE_CONTROL, "private, max-age=3600"),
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
    // The books ticked in the list (`pick` says the list was there).
    let only: Vec<i64> = f
        .iter()
        .filter(|(k, _)| k == "only")
        .filter_map(|(_, v)| v.parse().ok())
        .collect();
    let picking = !field(&f, "pick").is_empty();
    let books: Vec<&ConvertBook> = a
        .books
        .iter()
        .filter(|b| b.left.is_none() && (!picking || only.contains(&b.id)))
        .collect();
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
        _ if picking && books.len() < a.books.iter().filter(|b| b.left.is_none()).count() => {
            let names: Vec<&str> = books.iter().map(|b| b.label.as_str()).collect();
            format!(
                "Optimize {} of {} to {}",
                list_names(&names),
                a.name,
                preset.pages()
            )
        }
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
