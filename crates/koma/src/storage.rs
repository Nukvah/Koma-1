//! The storage page (M9, wave 4b), the admin's: what takes the space on
//! the data drive, what converting and storing once saved, each library's
//! share, the biggest books not converted yet, and the originals kept for
//! Undo, which can be freed early.

use axum::Extension;
use axum::extract::{RawQuery, State};
use axum::response::{Html, IntoResponse, Response};
use rusqlite::OptionalExtension;
use serde_json::json;

use crate::auth::{Viewer, admin_only, field, form, see_other};
use crate::catalog::{Catalog, Error};
use crate::convert::{self, settings};
use crate::libraries::Library;
use crate::serve::{AppState, Failure};

/// A book `b` Optimize went through with no page getting smaller, its
/// file unchanged since: optimized as far as it goes.
const NOTHING_SMALLER: &str = "EXISTS (SELECT 1 FROM convert_nothing n
    WHERE n.book_id = b.id AND n.original = b.original)";

/// Books the page lists as the biggest not converted yet, or all of them.
pub const BIGGEST: usize = 5;
pub const BIGGEST_ALL: usize = 50;

/// A library's line.
pub struct LibraryLine {
    pub library: Library,
    pub books: i64,
    pub size: u64,
    pub converted: i64,
    pub saved: u64,
    /// Whether the admin may convert in it (not someone's private library).
    pub convert: bool,
}

/// A big book not converted yet.
pub struct BigBook {
    pub id: i64,
    pub series: i64,
    /// `Saltwind Academy · Volume 14`.
    pub label: String,
    /// `Manga · CBZ of PNG pages`.
    pub about: String,
    pub size: u64,
    pub colour: String,
    /// Why it can't be converted, if it can't.
    pub left: Option<&'static str>,
}

/// The originals one conversion kept.
pub struct KeptLine {
    pub op: i64,
    pub title: String,
    pub by: String,
    pub preset: String,
    pub books: i64,
    /// The originals' bytes, and the converted books'.
    pub before: u64,
    pub after: u64,
    /// When the first was kept (unix seconds).
    pub at: i64,
}

/// What `/storage` shows.
pub struct Storage {
    /// Free on the data drive, and its size.
    pub disk: Option<(u64, u64)>,
    pub books: u64,
    pub copies: u64,
    /// Page copies of the chain before schema 27 not removed yet, and
    /// their bytes (as far as known): the worker removes them as pages get
    /// their new ones.
    pub old_copies: (i64, u64),
    pub kept: (i64, u64),
    /// Things in the trash, and their bytes.
    pub trash: (i64, u64),
    pub trash_days: i64,
    pub catalogue: u64,
    /// Books converted, their bytes before and after.
    pub converted: (i64, u64, u64),
    /// Books in more than one place (or added twice) beyond the first, and
    /// the bytes that saves.
    pub once: (i64, u64),
    pub libraries: Vec<LibraryLine>,
    pub biggest: Vec<BigBook>,
    /// Books not converted yet, in all.
    pub not_converted: i64,
    pub kept_lines: Vec<KeptLine>,
    pub days: i64,
}

/// Present books: not gone, not in the trash.
const PRESENT: &str = "b.gone IS NULL AND b.trash IS NULL";

impl Catalog {
    fn one(&self, sql: &str) -> Result<u64, Error> {
        self.conn
            .query_row(sql, [], |r| r.get::<_, Option<i64>>(0))
            .map(|v| v.unwrap_or(0).max(0) as u64)
    }

    /// The bytes of present books, each file once.
    fn stored_bytes(&self) -> Result<u64, Error> {
        self.one(&format!(
            "SELECT (SELECT SUM(size) FROM (SELECT MAX(b.size) AS size FROM books b
                       WHERE {PRESENT} AND b.original IS NOT NULL GROUP BY b.original))
                  + COALESCE((SELECT SUM(b.size) FROM books b WHERE {PRESENT} AND b.original IS NULL), 0)"
        ))
    }

    /// Books beyond the first with the same file, and their bytes.
    fn stored_once(&self) -> Result<(i64, u64), Error> {
        self.conn.query_row(
            &format!(
                "SELECT COALESCE(SUM(n - 1), 0), COALESCE(SUM((n - 1) * size), 0) FROM
                   (SELECT count(*) AS n, MAX(b.size) AS size FROM books b
                    WHERE {PRESENT} AND b.original IS NOT NULL GROUP BY b.original)"
            ),
            [],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
        )
    }

    /// Each library's books, bytes, books converted and bytes saved.
    fn library_lines(&self) -> Result<Vec<LibraryRow>, Error> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT s.library, count(b.id), COALESCE(SUM(b.size), 0), count(cv.book_id),
                    COALESCE(SUM(cv.before - cv.after), 0)
             FROM books b JOIN series s ON s.id = b.series_id
             LEFT JOIN converted cv ON cv.book_id = b.id
             WHERE {PRESENT} GROUP BY s.library"
        ))?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, i64>(2)? as u64,
                r.get(3)?,
                r.get::<_, i64>(4)?.max(0) as u64,
            ))
        })?
        .collect()
    }

    /// Present books not converted, the biggest first: id, series id and
    /// path, bytes.
    fn not_converted(&self, limit: usize) -> Result<Vec<(i64, i64, String, u64)>, Error> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT b.id, s.id, s.path, b.size FROM books b JOIN series s ON s.id = b.series_id
             WHERE {PRESENT} AND NOT EXISTS (SELECT 1 FROM converted cv WHERE cv.book_id = b.id)
               AND NOT {NOTHING_SMALLER}
               AND NOT EXISTS (SELECT 1 FROM chapters ch WHERE ch.book_id = b.id)
             ORDER BY b.size DESC, b.id LIMIT ?1"
        ))?;
        stmt.query_map([limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? as u64))
        })?
        .collect()
    }

    /// The format most of a book's pages are in.
    fn main_format(&self, book: i64) -> Result<Option<String>, Error> {
        self.conn
            .query_row(
                "SELECT format FROM pages WHERE book_id = ?1 GROUP BY format
                 ORDER BY count(*) DESC LIMIT 1",
                [book],
                |r| r.get(0),
            )
            .optional()
    }

    /// The originals each conversion kept: op, preset, books, their bytes
    /// before and after, when first kept. The newest first.
    pub(crate) fn kept_by_op(&self) -> Result<Vec<KeptRow>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT k.op, MAX(k.preset), count(*), SUM(k.size), SUM(b.size), MIN(k.at)
             FROM kept_originals k JOIN books b ON b.id = k.book_id
             GROUP BY k.op ORDER BY MIN(k.at) DESC",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)? as u64,
                r.get::<_, i64>(4)? as u64,
                r.get(5)?,
            ))
        })?
        .collect()
    }
}

/// A library's line from the catalogue: folder, books, bytes, books
/// converted, bytes saved.
type LibraryRow = (String, i64, u64, i64, u64);

/// A conversion's kept originals: op, preset, books, bytes before and
/// after, when first kept.
type KeptRow = (i64, String, i64, u64, u64, i64);

/// Free bytes on the drive holding `path`, and its size.
fn disk(path: &std::path::Path) -> Option<(u64, u64)> {
    let s = rustix::fs::statvfs(path).ok()?;
    Some((
        s.f_bavail.saturating_mul(s.f_frsize),
        s.f_blocks.saturating_mul(s.f_frsize),
    ))
}

/// The bytes of the catalogues: koma.db and accounts.db, with their logs.
fn catalogue_bytes(data: &std::path::Path) -> u64 {
    ["koma.db", "koma.db-wal", "accounts.db", "accounts.db-wal"]
        .iter()
        .filter_map(|f| std::fs::metadata(data.join(f)).ok())
        .map(|m| m.len())
        .sum()
}

async fn storage(state: &AppState, me: &Viewer, all: bool) -> Result<Storage, Failure> {
    let (days, trash_days) = state
        .accounts(|a| Ok((convert::kept_days(a), a.trash_days()?)))
        .await?;
    let viewer = me.clone();
    let limit = if all { BIGGEST_ALL } else { BIGGEST };
    let mut s = state
        .query(move |c| {
            let libraries = Library::all(c.library_keys()?, &c.library_settings()?);
            let lines = c
                .library_lines()?
                .into_iter()
                .filter_map(|(folder, books, size, converted, saved)| {
                    let library = libraries.iter().find(|l| l.folder == folder)?.clone();
                    Some(LibraryLine {
                        convert: library.visible_to(viewer.id)
                            && crate::curate::may_organise(&viewer, &folder),
                        library,
                        books,
                        size,
                        converted,
                        saved,
                    })
                })
                .collect();
            // The biggest the admin may see: not someone's private books.
            let mut biggest = Vec::new();
            for (id, series, path, size) in c.not_converted(limit * 4)? {
                if biggest.len() >= limit {
                    break;
                }
                if !viewer.sees(&path) {
                    continue;
                }
                let folder = crate::libraries::library_of(&path);
                let library = libraries
                    .iter()
                    .find(|l| l.folder == folder)
                    .map_or_else(String::new, |l| l.name.clone());
                let series_name = c.series_by_id(series)?.map(|s| s.name).unwrap_or_default();
                let label = match c.book_label(id)? {
                    Some((name, number, kind, _)) => format!(
                        "{series_name} · {}",
                        crate::ui::library::book_label(&name, number, kind.as_deref())
                    ),
                    None => series_name,
                };
                let ext = c.original(id)?.map(|o| o.1.to_uppercase());
                let format = c.main_format(id)?.map(|f| match f.as_str() {
                    "jpg" | "jpeg" => "JPEG".to_owned(),
                    f => f.to_uppercase(),
                });
                let about = match (ext, format) {
                    (Some(e), Some(f)) => format!("{library} · {e} of {f} pages"),
                    (None, Some(f)) => format!("{library} · {f} pages"),
                    (Some(e), None) => format!("{library} · {e}"),
                    (None, None) => library,
                };
                let cover = c.book_cover(id)?;
                biggest.push(BigBook {
                    id,
                    series,
                    label,
                    about,
                    size,
                    colour: crate::ui::library::tint(cover.as_ref(), series),
                    left: c.convert_blocker(id)?,
                });
            }
            let converted = c.conn.query_row(
                &format!(
                    "SELECT count(*), COALESCE(SUM(cv.before), 0), COALESCE(SUM(cv.after), 0)
                     FROM converted cv JOIN books b ON b.id = cv.book_id WHERE {PRESENT}"
                ),
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get::<_, i64>(1)? as u64,
                        r.get::<_, i64>(2)? as u64,
                    ))
                },
            )?;
            let not_converted = c.one(&format!(
                "SELECT count(*) FROM books b WHERE {PRESENT}
                   AND NOT EXISTS (SELECT 1 FROM converted cv WHERE cv.book_id = b.id)
                   AND NOT {NOTHING_SMALLER}
                   AND NOT EXISTS (SELECT 1 FROM chapters ch WHERE ch.book_id = b.id)"
            ))? as i64;
            let kept_lines = c
                .kept_by_op()?
                .into_iter()
                .map(|(op, preset, books, before, after, at)| KeptLine {
                    op,
                    title: String::new(),
                    by: String::new(),
                    preset,
                    books,
                    before,
                    after,
                    at,
                })
                .collect();
            Ok(Storage {
                disk: None,
                books: c.stored_bytes()?,
                copies: c.one("SELECT SUM(length) FROM copies")?,
                old_copies: c.old_copies_left()?,
                kept: c.kept_totals()?,
                trash: c.conn.query_row(
                    "SELECT count(*), COALESCE(SUM(size), 0) FROM trash",
                    [],
                    |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
                )?,
                trash_days: 0,
                catalogue: 0,
                converted,
                once: c.stored_once()?,
                libraries: lines,
                biggest,
                not_converted,
                kept_lines,
                days: 0,
            })
        })
        .await?;
    titled(state, &mut s.kept_lines).await?;
    s.days = days;
    s.trash_days = trash_days;
    s.disk = disk(state.data());
    s.catalogue = catalogue_bytes(state.data());
    Ok(s)
}

/// The changes that kept the originals: their titles and who made them.
async fn titled(state: &AppState, lines: &mut [KeptLine]) -> Result<(), Failure> {
    let ops: Vec<i64> = lines.iter().map(|k| k.op).collect();
    let titles = state
        .accounts(move |a| {
            let mut out = Vec::new();
            for op in ops {
                out.push(a.op(op)?.map(|o| (o.title, o.by)));
            }
            Ok(out)
        })
        .await?;
    for (k, t) in lines.iter_mut().zip(titles) {
        if let Some((title, by)) = t {
            k.title = title;
            k.by = by;
        }
    }
    Ok(())
}

/// The originals optimizations kept for Undo, one line per optimization
/// (the newest first), and how many days they are kept (0: until freed):
/// what the trash lists with its own items.
pub async fn kept_lines(state: &AppState) -> Result<(Vec<KeptLine>, i64), Failure> {
    let days = state.accounts(|a| Ok(convert::kept_days(a))).await?;
    let mut lines = match state
        .query(|c| {
            Ok(c.kept_by_op()?
                .into_iter()
                .map(|(op, preset, books, before, after, at)| KeptLine {
                    op,
                    title: String::new(),
                    by: String::new(),
                    preset,
                    books,
                    before,
                    after,
                    at,
                })
                .collect::<Vec<_>>())
        })
        .await
    {
        Err(Failure::NotScanned) => Vec::new(),
        other => other?,
    };
    titled(state, &mut lines).await?;
    Ok((lines, days))
}

/// `GET /storage[?all][&done=<op>]` (the admin).
pub async fn storage_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    admin_only(&me, "see the storage page")?;
    let all = q
        .as_deref()
        .is_some_and(|q| q.split('&').any(|p| p == "all"));
    let s = match storage(&state, &me, all).await {
        Err(Failure::NotScanned) => return Err(Failure::NotScanned),
        other => other?,
    };
    let done = match crate::serve::query_value(q.as_deref(), "done").and_then(|d| d.parse().ok()) {
        Some(op) => crate::curate::outcome(&state, &me, op)
            .await
            .map(|n| crate::ui::series::note(&n)),
        None => None,
    };
    let main = crate::ui::admin::storage(&s, all, done);
    let html = crate::admin::settings_page(
        &state,
        &me,
        crate::ui::settings::Here::Storage,
        maud::html! {},
        main,
    )
    .await?;
    Ok(Html(html).into_response())
}

/// `POST /storage/free` (the admin): `op=<id>`, the originals one
/// conversion kept, or `all`; freed for good, so Undo of those ends.
pub async fn free(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "free kept originals")?;
    let f = form(&body);
    let (payload, title) = match field(&f, "op").parse::<i64>() {
        Ok(op) => (
            json!({ "op": op }),
            "Free the originals one optimization kept",
        ),
        Err(_) if field(&f, "all") == "1" => (json!({}), "Free every kept original"),
        Err(_) => return Err(Failure::NotFound),
    };
    let (op, _) = crate::curate::queue(&state, &me, "free-kept", payload, title.to_owned()).await?;
    // Freed from the trash, back to it.
    let back = if field(&f, "back") == "trash" {
        "/trash"
    } else {
        "/storage"
    };
    Ok(crate::curate::back_to(back, op))
}

/// `POST /storage/keep` (the admin): `days` kept originals are kept.
pub async fn keep(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "set how long originals are kept")?;
    let f = form(&body);
    let days: i64 = field(&f, "days").parse().map_err(|_| Failure::NotFound)?;
    if !convert::KEEP_CHOICES.contains(&days) {
        return Err(Failure::NotFound);
    }
    state
        .accounts(move |a| Ok(a.set_setting(settings::KEPT_DAYS, &days.to_string())?))
        .await?;
    Ok(see_other("/storage#kept"))
}
