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
use crate::curate::{all_ids, list_names, may_organise, query_ids, refuse};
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

/// What Convert pages acts on: the series (id, name), its books, and
/// whether every one of them was asked for (the series' menu).
struct Asked {
    series: (i64, String),
    books: Vec<ConvertBook>,
    whole: bool,
}

/// The books asked for (`b`), or every book of the series `s`: those the
/// viewer may convert, all in one series.
async fn asked(state: &AppState, me: &Viewer, q: Option<&str>) -> Result<Asked, Failure> {
    let books = query_ids(q, "b");
    let series = query_ids(q, "s").first().copied();
    let viewer = me.clone();
    let found = state
        .query(move |c| {
            let ids: Vec<i64> = match series {
                Some(s) if books.is_empty() => c.books(s)?.into_iter().map(|b| b.id).collect(),
                _ => books,
            };
            let mut out = Vec::new();
            let mut in_series: Option<(i64, String)> = None;
            for id in ids {
                let Some(book) = c.book(id)? else { continue };
                let Some(s) = c.series_by_id(book.series_id)? else {
                    continue;
                };
                if !viewer.sees(&s.path) || !may_organise(&viewer, library_of(&s.path)) {
                    return Ok(None);
                }
                match &in_series {
                    Some((sid, _)) if *sid != s.id => continue,
                    None => in_series = Some((s.id, s.name.clone())),
                    _ => {}
                }
                let label = match c.book_label(book.id)? {
                    Some((name, number, kind, _)) => {
                        crate::ui::library::book_label(&name, number, kind.as_deref())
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
            Ok(in_series.map(|s| (s, out)))
        })
        .await?;
    let Some((series, books)) = found else {
        return Err(refuse(me));
    };
    Ok(Asked {
        series,
        books,
        whole: query_ids(q, "b").is_empty(),
    })
}

/// `GET /convert?s=<series>` or `?b=<book>&b=…`: the preset to convert
/// with, what is converted and what is left, when it runs, and that the
/// originals are kept.
pub async fn convert_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let a = asked(&state, &me, q.as_deref()).await?;
    let (days, window) = state
        .accounts(|a| Ok((convert::kept_days(a), convert::window(a))))
        .await?;
    let back = format!("/s/{}", a.series.0);
    let html = crate::ui::organise::convert_page(&crate::ui::organise::ConvertPage {
        theme: me.theme,
        follow: me.follow,
        back: (&back, &a.series.1),
        series: &a.series.1,
        books: &a.books,
        whole: a.whole,
        days,
        window: window.map(|w| w.label()),
    });
    Ok(Html(html.into_string()).into_response())
}

/// `POST /convert`: books `b` with `preset`, queued as one change.
pub async fn convert_apply(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let preset = Preset::parse(field(&f, "preset")).ok_or(Failure::NotFound)?;
    let q: String = all_ids(&f, "b")
        .iter()
        .map(|b| format!("b={b}"))
        .collect::<Vec<_>>()
        .join("&");
    let a = asked(&state, &me, Some(&q)).await?;
    let books: Vec<&ConvertBook> = a.books.iter().filter(|b| b.left.is_none()).collect();
    if books.is_empty() {
        return Ok(see_other(&format!("/s/{}", a.series.0)));
    }
    // Every book of the series asked for: named by the series.
    let sid = a.series.0;
    let in_series = state.query(move |c| Ok(c.books(sid)?.len())).await?;
    let whole = a.books.len() == in_series;
    let title = if whole && books.len() == a.books.len() && books.len() > 1 {
        format!("Convert {} to {}", a.series.1, preset.pages())
    } else {
        let names: Vec<&str> = books.iter().map(|b| b.label.as_str()).collect();
        format!(
            "Convert {} of {} to {}",
            list_names(&names),
            a.series.1,
            preset.pages()
        )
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
    crate::auth::admin_only(&me, "set up the converter")?;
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
        .query(|c| {
            Ok((
                c.kept_totals()?,
                c.copy_status(crate::variants::VERSION, crate::variants::WIDTHS[0])?,
            ))
        })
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
