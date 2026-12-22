//! The organising pages (docs/UI: organise, settings):
//! what those who organise see and send. Every change is checked here (who may make
//! it, where it may go), queued in accounts.db for the worker
//! ([`crate::organise`]), and waited for a moment, so a quick one shows at
//! once; a long one carries on in the background, on `/jobs`.

use std::collections::HashMap;
use std::time::Duration;

use axum::Extension;
use axum::extract::{Path as UrlPath, RawQuery, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{Html, IntoResponse, Response};
use serde_json::{Value, json};

use crate::accounts::{Op, Role};
use crate::auth::{Viewer, field, form, see_other};
use crate::catalog::Catalog;
use crate::journal::OpState;
use crate::libraries::{Library, library_of, owner_of};
use crate::organise;
use crate::serve::{AppState, Failure};

/// Whether `me` may organise what is in `library`. One rule: a shared
/// library is the admin's, a private one its owner's (by account id, from
/// its row), if a user or the admin: a guest keeps no library.
pub fn may_organise(me: &Viewer, library: &str) -> bool {
    match me.owner_of(library) {
        Some(owner) => owner == me.id && me.role >= Role::User,
        None => me.is_admin(),
    }
}

pub(crate) fn refuse(me: &Viewer) -> Failure {
    let you = format!("You are signed in as {}, a {}.", me.name, me.role.as_str());
    Failure::Forbidden(match me.role {
        Role::Guest => format!("Guests read; they change nothing. {you}"),
        _ => format!(
            "Only the admin organises the shared libraries; a user organises their own. {you}"
        ),
    })
}

/// All values of `key` in a form.
pub(crate) fn all(f: &[(String, String)], key: &str) -> Vec<String> {
    f.iter()
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .collect()
}

pub(crate) fn all_ids(f: &[(String, String)], key: &str) -> Vec<i64> {
    all(f, key).iter().filter_map(|v| v.parse().ok()).collect()
}

/// The values of `key` in a query string.
pub(crate) fn query_all(q: Option<&str>, key: &str) -> Vec<String> {
    q.unwrap_or_default()
        .split('&')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (k == key)
                .then(|| crate::serve::percent_decode(v))
                .flatten()
        })
        .collect()
}

pub(crate) fn query_ids(q: Option<&str>, key: &str) -> Vec<i64> {
    query_all(q, key)
        .iter()
        .filter_map(|v| v.parse().ok())
        .collect()
}

/// Queues a change and waits up to a few seconds for the worker to finish
/// it. Returns its id and, if it finished, its state.
pub(crate) async fn queue(
    state: &AppState,
    me: &Viewer,
    kind: &str,
    payload: Value,
    title: String,
) -> Result<(i64, Option<OpState>), Failure> {
    let (id, name, kind) = (me.id, me.name.clone(), kind.to_owned());
    let payload = payload.to_string();
    let t = title.clone();
    let op = state
        .accounts(move |a| Ok(a.queue_op(id, &name, &kind, &payload, &t)?))
        .await?;
    crate::log::info(
        "serve: change queued",
        &[("change", &title), ("by", &me.name)],
    );
    Ok((op, wait(state, op).await?))
}

/// A change's end, if the worker finishes it within three seconds.
pub(crate) async fn wait(state: &AppState, op: i64) -> Result<Option<OpState>, Failure> {
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let s = match state.query(move |c| Ok(c.op_state(op)?)).await {
            Ok(s) => s,
            Err(Failure::NotScanned) => None,
            Err(e) => return Err(e),
        };
        if let Some(s) = s
            && matches!(s.state.as_str(), "done" | "failed" | "cancelled")
        {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

/// Where to go after a change: `back` with `?done=<op>`.
pub(crate) fn back_to(back: &str, op: i64) -> Response {
    let back = crate::auth::safe_next(Some(back));
    let sep = if back.contains('?') { '&' } else { '?' };
    see_other(&format!("{back}{sep}done={op}"))
}

/// How a change of the account's went: done (with its Undo, if it can be
/// undone), failed and why, or still going. `None` if it is not one of
/// its own.
pub async fn outcome(state: &AppState, me: &Viewer, op: i64) -> Option<crate::ui::series::Note> {
    use crate::ui::series::Note;
    let me_id = me.id;
    let o = state
        .accounts(move |a| Ok(a.op(op)?))
        .await
        .ok()
        .flatten()?;
    if o.account != Some(me_id) {
        return None;
    }
    let s = state
        .query(move |c| Ok(c.op_state(op)?))
        .await
        .ok()
        .flatten();
    let title = &o.title;
    Some(match s.as_ref().map(|s| s.state.as_str()) {
        Some("done") => Note::Done {
            text: format!("Done: {title}."),
            undo: organise::undoable(&o.kind).then(|| (format!("/jobs/{op}/undo"), op.to_string())),
        },
        Some("failed") => Note::Failed(format!(
            "{title}: {}",
            s.map(|s| s.message).unwrap_or_default()
        )),
        _ => Note::Going(format!("{title}: going on in the background.")),
    })
}

/// What the account keeps of the books it marked read or unread last, so
/// it can put them back: `{"s": series, "read": bool, "books": [labels],
/// "was": [[key, value or null, when or null]]}`.
const MARKED: &str = "marked";

/// The note after marking books of series `id` read or unread, with its
/// Undo; `None` if what was marked last is not of it.
pub async fn marked_note(
    state: &AppState,
    me: &Viewer,
    id: i64,
) -> Result<Option<crate::ui::series::Note>, Failure> {
    let account = me.id;
    let kept = state
        .accounts(move |a| Ok(a.kept(account, &[MARKED.to_owned()])?))
        .await?;
    let Some(v) = kept
        .first()
        .and_then(|(_, v)| serde_json::from_str::<Value>(v).ok())
    else {
        return Ok(None);
    };
    if v["s"].as_i64() != Some(id) {
        return Ok(None);
    }
    let labels: Vec<&str> = v["books"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    Ok(Some(crate::ui::series::Note::Done {
        text: marked_text(&labels, v["read"].as_bool().unwrap_or(true)),
        undo: Some(("/marked/undo".into(), id.to_string())),
    }))
}

/// "Marked volumes 5 and 6 as read."
pub(crate) fn marked_text(labels: &[&str], read: bool) -> String {
    let how = if read { "read" } else { "unread" };
    let numbers: Option<Vec<&str>> = labels.iter().map(|l| l.strip_prefix("Volume ")).collect();
    let what = match numbers {
        Some(n) if n.len() == 1 => format!("volume {}", n[0]),
        Some(n) if !n.is_empty() => {
            let (last, rest) = n.split_last().unwrap_or((&"", &[]));
            format!("volumes {} and {last}", rest.join(", "))
        }
        _ => list_names(labels),
    };
    format!("Marked {what} as {how}.")
}

/// `POST /marked/undo`: puts back what the books marked last were.
pub async fn marked_undo(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    let account = me.id;
    let series = state
        .accounts(move |a| {
            let kept = a.kept(account, &[MARKED.to_owned()])?;
            let Some(v) = kept
                .first()
                .and_then(|(_, v)| serde_json::from_str::<Value>(v).ok())
            else {
                return Ok(None);
            };
            let was: Vec<(String, Option<(String, i64)>)> = v["was"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|w| {
                            let key = w[0].as_str()?;
                            // Only reading positions are put back.
                            if !(key.starts_with("pos:") || key.starts_with("epos:")) {
                                return None;
                            }
                            let value = w[1].as_str().zip(w[2].as_i64());
                            Some((key.to_owned(), value.map(|(v, t)| (v.to_owned(), t))))
                        })
                        .collect()
                })
                .unwrap_or_default();
            a.put_back(account, &was)?;
            a.unkeep(account, &[MARKED.to_owned()])?;
            Ok(v["s"].as_i64())
        })
        .await?;
    Ok(match series {
        Some(s) => see_other(&format!("/s/{s}?select")),
        None => see_other("/"),
    })
}

/// What the account has read of `books`: per book, the page or chapter
/// reached and whether it is finished.
pub async fn progress(
    state: &AppState,
    me: &Viewer,
    books: &[(i64, i64, bool)],
) -> Result<HashMap<i64, (i64, bool)>, Failure> {
    let keys: Vec<String> = books
        .iter()
        .map(|&(id, _, epub)| format!("{}:{id}", if epub { "epos" } else { "pos" }))
        .collect();
    let id = me.id;
    let kept: HashMap<String, String> = state
        .accounts(move |a| Ok(a.kept(id, &keys)?))
        .await?
        .into_iter()
        .collect();
    let mut out = HashMap::new();
    for &(book, total, epub) in books {
        let key = format!("{}:{book}", if epub { "epos" } else { "pos" });
        if let Some(v) = kept.get(&key) {
            let at: i64 = v
                .split(':')
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            if at > 0 {
                // An EPUB is read once its last chapter is opened.
                out.insert(book, (at, at >= total));
            }
        }
    }
    Ok(out)
}

/// Every library, and those the viewer sees.
pub(crate) fn libraries(c: &Catalog, me: &Viewer) -> Result<Vec<Library>, Failure> {
    Ok(Library::all(c.library_keys()?, &c.library_settings()?)
        .into_iter()
        .filter(|l| l.visible_to(me.id))
        .collect())
}

// Select mode's actions.

/// `POST /organise`: `action` (read, unread, move, details, trash,
/// trash-series), books `b`, series `s`.
pub async fn organise(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let action = field(&f, "action").to_owned();
    let books = all_ids(&f, "b");
    let series = field(&f, "s").parse::<i64>().unwrap_or(0);
    let back = format!("/s/{series}");
    let viewer = me.clone();
    let b2 = books.clone();
    // The books, as the viewer may see them: (id, pages, epub, series
    // path, name, what it is called).
    let (found, series_found) = state
        .query(move |c| {
            let mut found = Vec::new();
            for id in b2 {
                let Some(book) = c.book(id)? else { continue };
                let Some(s) = c.series_by_id(book.series_id)? else {
                    continue;
                };
                if viewer.sees(&s.path) {
                    let label = match c.book_label(book.id)? {
                        Some((name, number, kind, _)) => {
                            crate::ui::library::book_label(&name, number, kind.as_deref())
                        }
                        None => book.name.clone(),
                    };
                    found.push((
                        book.id,
                        book.page_count,
                        book.text,
                        s.path,
                        book.name,
                        label,
                    ));
                }
            }
            let s = c.series_by_id(series)?.filter(|s| viewer.sees(&s.path));
            Ok((found, s))
        })
        .await?;
    let qs = |key: &str| -> String {
        found
            .iter()
            .map(|b| format!("{key}={}", b.0))
            .collect::<Vec<_>>()
            .join("&")
    };
    match action.as_str() {
        "read" | "unread" => {
            if found.is_empty() {
                return Ok(see_other(&format!("{back}?select")));
            }
            let (id, read) = (me.id, action == "read");
            let list: Vec<(i64, i64, bool)> = found.iter().map(|b| (b.0, b.1, b.2)).collect();
            let labels: Vec<String> = found.iter().map(|b| b.5.clone()).collect();
            state
                .accounts(move |a| {
                    let key = |book: i64, epub: bool| {
                        format!("{}:{book}", if epub { "epos" } else { "pos" })
                    };
                    let keys: Vec<String> = list.iter().map(|&(b, _, e)| key(b, e)).collect();
                    // What they were, to put back on Undo.
                    let before: HashMap<String, (String, i64)> = a
                        .kept_at(id, &keys)?
                        .into_iter()
                        .map(|(k, v, t)| (k, (v, t)))
                        .collect();
                    let was: Vec<Value> = keys
                        .iter()
                        .map(|k| match before.get(k) {
                            Some((v, t)) => json!([k, v, t]),
                            None => json!([k, null, null]),
                        })
                        .collect();
                    for (book, total, epub) in list {
                        let key = key(book, epub);
                        if read {
                            let v = if epub {
                                format!("{total}:0")
                            } else {
                                total.to_string()
                            };
                            a.keep(id, &[(key, v)], false)?;
                        } else {
                            a.unkeep(id, &[key])?;
                        }
                    }
                    let record = json!({ "s": series, "read": read, "books": labels, "was": was });
                    a.keep(id, &[(MARKED.to_owned(), record.to_string())], false)?;
                    Ok(())
                })
                .await?;
            Ok(see_other(&format!("{back}?select&marked")))
        }
        "move" | "details" | "convert" if found.is_empty() => {
            Ok(see_other(&format!("{back}?select")))
        }
        "move" => Ok(see_other(&format!("/move?{}", qs("b")))),
        "convert" => Ok(see_other(&format!("/convert?{}", qs("b")))),
        "details" => Ok(see_other(&format!("/details?{}", qs("b")))),
        "trash" => {
            if found.iter().any(|b| !may_organise(&me, library_of(&b.3))) {
                return Err(refuse(&me));
            }
            if found.is_empty() {
                return Ok(see_other(&format!("{back}?select")));
            }
            let names: Vec<&str> = found.iter().map(|b| b.4.as_str()).collect();
            let title = format!("Trash {}", list_names(&names));
            let ids: Vec<i64> = found.iter().map(|b| b.0).collect();
            let (op, _) = queue(&state, &me, "trash", json!({ "books": ids }), title).await?;
            Ok(back_to(&back, op))
        }
        "trash-series" => {
            let s = series_found.ok_or(Failure::NotFound)?;
            if !may_organise(&me, library_of(&s.path)) {
                return Err(refuse(&me));
            }
            let title = format!("Trash the series {}", s.name);
            let (op, _) = queue(&state, &me, "trash", json!({ "series": [s.id] }), title).await?;
            Ok(back_to("/trash", op))
        }
        _ => Err(Failure::NotFound),
    }
}

/// `A, B and 3 more`.
pub(crate) fn list_names(names: &[&str]) -> String {
    match names.len() {
        0 => "nothing".into(),
        1..=3 => names.join(", "),
        n => format!("{}, {} and {} more", names[0], names[1], n - 2),
    }
}

// Moving.

/// What a move asks, from the query (`GET /move`) or the form (`POST`):
/// books `b`, or a series `s`; to a series `to`, or a library `l`,
/// collection `c` and name `name` (`to=new`); or (a series) merged `into`
/// another. `q` finds a series by name; `skip` leaves a clashing file out.
struct MoveAsk {
    books: Vec<i64>,
    series: Option<i64>,
    to: Option<i64>,
    /// `to=new`: a new series.
    new: bool,
    into: Option<i64>,
    library: Option<String>,
    collection: Option<String>,
    name: String,
    query: String,
    skip: Vec<i64>,
}

impl MoveAsk {
    fn from(get: &dyn Fn(&str) -> Vec<String>) -> Self {
        let one = |k: &str| {
            get(k)
                .into_iter()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let id = |k: &str| one(k).parse::<i64>().ok();
        let ids = |k: &str| get(k).iter().filter_map(|v| v.parse().ok()).collect();
        Self {
            books: ids("b"),
            series: id("s"),
            to: id("to"),
            new: one("to") == "new",
            into: id("into"),
            library: get("l").into_iter().next(),
            collection: get("c").into_iter().next().map(|c| c.trim().to_owned()),
            name: one("name"),
            query: one("q"),
            skip: ids("skip"),
        }
    }

    /// The change's kind and payload, if a destination was given.
    fn change(&self) -> Option<(&'static str, Value)> {
        let collection = self.collection.clone().unwrap_or_default();
        if let Some(s) = self.series {
            if let Some(into) = self.into {
                return Some(("merge", json!({ "from": s, "into": into })));
            }
            let library = self.library.as_ref()?;
            return Some((
                "series",
                json!({ "series": s, "library": library, "collection": collection, "name": self.name }),
            ));
        }
        let to = match (self.to, &self.library) {
            (Some(id), _) if !self.new => json!({ "series": id }),
            (_, Some(l)) if !self.name.is_empty() && (self.new || self.to.is_none()) => {
                json!({ "library": l, "collection": collection, "name": self.name })
            }
            _ => return None,
        };
        Some((
            "move",
            json!({ "books": self.books, "to": to, "skip": self.skip }),
        ))
    }
}

/// A series' library, collection and name, from its path.
fn split_series_path(path: &str) -> (&str, &str, &str) {
    let lib = library_of(path);
    let rest = path
        .strip_prefix(lib)
        .map(|r| r.trim_start_matches('/'))
        .unwrap_or(path);
    let (collection, name) = rest.rsplit_once('/').unwrap_or(("", rest));
    (lib, collection, name)
}

/// How many series the move page lists at once.
const TARGETS_SHOWN: usize = 40;

/// What the move page needs from the catalogue.
struct MoveData {
    /// The books moved: (id, name, label, series id, series path, size).
    books: Vec<(i64, String, String, i64, String, u64)>,
    series: Option<crate::catalog::Series>,
    /// The series' bytes, when a whole series moves.
    series_size: u64,
    places: Vec<crate::ui::organise::Place>,
    library: String,
    kind: crate::libraries::Kind,
    collections: Vec<String>,
    collection: String,
    name: String,
    targets: Vec<crate::ui::organise::Target>,
    more: usize,
    /// The name of the series chosen, for the change's title.
    target_name: Option<String>,
    plan: Option<Result<organise::Plan, String>>,
}

async fn move_data(state: &AppState, me: &Viewer, ask: &MoveAsk) -> Result<MoveData, Failure> {
    use crate::ui::organise::{Place, Target};
    let viewer = me.clone();
    let (books, series, to, into) = (ask.books.clone(), ask.series, ask.to, ask.into);
    let (library, collection, name, query) = (
        ask.library.clone(),
        ask.collection.clone(),
        ask.name.clone(),
        ask.query.to_lowercase(),
    );
    let mut ask_change = ask.change();
    state
        .query(move |c| {
            let all = libraries(c, &viewer)?;
            let mut found = Vec::new();
            for id in books {
                let book = c.book(id)?.ok_or(Failure::NotFound)?;
                let s = c.series_by_id(book.series_id)?.ok_or(Failure::NotFound)?;
                if !viewer.sees(&s.path) {
                    return Err(Failure::NotFound);
                }
                if !may_organise(&viewer, library_of(&s.path)) {
                    return Err(refuse(&viewer));
                }
                let label = match c.book_label(book.id)? {
                    Some((name, number, kind, _)) => {
                        crate::ui::library::book_label(&name, number, kind.as_deref())
                    }
                    None => book.name.clone(),
                };
                found.push((book.id, book.name, label, s.id, s.path, book.size));
            }
            let series = match series {
                Some(id) => {
                    let s = c
                        .series_by_id(id)?
                        .filter(|s| viewer.sees(&s.path))
                        .ok_or(Failure::NotFound)?;
                    if !may_organise(&viewer, library_of(&s.path)) {
                        return Err(refuse(&viewer));
                    }
                    Some(s)
                }
                None => None,
            };
            if found.is_empty() && series.is_none() {
                return Err(Failure::NotFound);
            }
            let series_size = match &series {
                Some(s) => c.books(s.id)?.iter().map(|b| b.size).sum(),
                None => 0,
            };
            // Where it is now: the series moved, or the first book's.
            let here_path = series
                .as_ref()
                .map(|s| s.path.clone())
                .or_else(|| found.first().map(|b| b.4.clone()))
                .unwrap_or_default();
            let here_ids: Vec<i64> = match &series {
                Some(s) => vec![s.id],
                None => found.iter().map(|b| b.3).collect(),
            };
            let (here_lib, here_collection, here_name) = split_series_path(&here_path);
            let places: Vec<Place> = all
                .iter()
                .filter(|l| may_organise(&viewer, &l.folder))
                .map(|l| Place {
                    folder: l.folder.clone(),
                    name: l.name.clone(),
                    colour: l.colour.1,
                })
                .collect();
            let library = library
                .filter(|l| {
                    places.iter().any(|p| &p.folder == l)
                        || (owner_of(l) == Some(viewer.name.as_str())
                            && !viewer.owners.contains_key(l.as_str())
                            && viewer.role >= Role::User)
                })
                .unwrap_or_else(|| here_lib.to_owned());
            let lib = all.iter().find(|l| l.folder == library);
            let kind = lib.map_or(crate::libraries::Kind::Manga, |l| l.kind);
            let colour = lib.map_or("var(--accent)", |l| l.colour.1);
            let collections: Vec<String> =
                c.collections(&library)?.into_iter().map(|x| x.0).collect();
            let collection = collection.unwrap_or_else(|| {
                if library == here_lib {
                    here_collection.to_owned()
                } else {
                    String::new()
                }
            });
            let name = if name.is_empty() && series.is_some() {
                here_name.to_owned()
            } else {
                name
            };
            // The series listed: those matching what was typed, anywhere in
            // the library, else the collection's.
            let chosen = to.or(into);
            let mut targets = Vec::new();
            let mut more = 0;
            let mut target_name = None;
            for (s, n) in c.series_in_library(&library)? {
                if s.path.starts_with('\0') {
                    continue;
                }
                if Some(s.id) == chosen {
                    target_name = Some(s.name.clone());
                }
                let (_, coll, _) = split_series_path(&s.path);
                let fits = if query.is_empty() {
                    coll == collection
                } else {
                    s.name.to_lowercase().contains(&query)
                };
                if !fits && Some(s.id) != chosen {
                    continue;
                }
                if targets.len() >= TARGETS_SHOWN && Some(s.id) != chosen {
                    more += 1;
                    continue;
                }
                targets.push(Target {
                    id: s.id,
                    here: here_ids.contains(&s.id),
                    collection: if query.is_empty() {
                        String::new()
                    } else {
                        coll.to_owned()
                    },
                    name: s.name,
                    books: n,
                    colour,
                });
            }
            // The destination must be somewhere the viewer may organise.
            for id in to.into_iter().chain(into) {
                let t = c.series_by_id(id)?.ok_or(Failure::NotFound)?;
                if !viewer.sees(&t.path) || !may_organise(&viewer, library_of(&t.path)) {
                    return Err(refuse(&viewer));
                }
                if target_name.is_none() {
                    target_name = Some(t.name);
                }
            }
            // A series with nothing asked yet: where it is, as the plan's
            // starting point.
            if series.is_some() && ask_change.is_none() {
                ask_change = Some((
                    "series",
                    json!({ "series": series.as_ref().map(|s| s.id), "library": library, "collection": collection, "name": name }),
                ));
            }
            if let Some((_, p)) = &ask_change
                && let Some(l) = p
                    .get("library")
                    .or_else(|| p.get("to").and_then(|t| t.get("library")))
                    .and_then(Value::as_str)
            {
                // A new private library, made by moving books into it: in
                // the viewer's own folder, with no row yet (the worker makes
                // it, the viewer's).
                let new_own = !viewer.owners.contains_key(l)
                    && owner_of(l) == Some(viewer.name.as_str())
                    && viewer.role >= Role::User;
                if !all.iter().any(|x| x.folder == l) && !new_own {
                    return Err(Failure::NotFound);
                }
                if !new_own && !may_organise(&viewer, l) {
                    return Err(refuse(&viewer));
                }
            }
            let plan = ask_change.map(|(kind, p)| organise::plan(c, kind, &p));
            Ok(MoveData {
                books: found,
                series,
                series_size,
                places,
                library,
                kind,
                collections,
                collection,
                name,
                targets,
                more,
                target_name,
                plan,
            })
        })
        .await
}

/// `A, B and C`.
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "volume", "chapter", or the library's word for a book, when every book
/// moved is one.
fn book_word(d: &MoveData) -> (&'static str, &'static str) {
    let all = |p: &str| !d.books.is_empty() && d.books.iter().all(|b| b.2.starts_with(p));
    if all("Volume ") {
        ("volume", "volumes")
    } else if all("Chapter ") {
        ("chapter", "chapters")
    } else {
        d.kind.words().book
    }
}

fn move_html(me: &Viewer, ask: &MoveAsk, d: &MoveData, error: Option<&str>) -> String {
    use crate::ui::organise::{MovePage, PlanRow, move_page};
    let word = book_word(d);
    let (heading, sub, back) = match &d.series {
        Some(s) => {
            let (lib, coll, _) = split_series_path(&s.path);
            let lib = d
                .places
                .iter()
                .find(|p| p.folder == lib)
                .map_or(lib.to_owned(), |p| p.name.clone());
            (
                format!("Move or rename {}", s.name),
                if coll.is_empty() {
                    lib
                } else {
                    format!("{lib} / {coll}")
                },
                (format!("/s/{}", s.id), s.name.clone()),
            )
        }
        None => {
            let series_name = d.books[0]
                .4
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned();
            let labels: Vec<String> = d.books.iter().map(|b| b.2.clone()).collect();
            let sub = if labels
                .iter()
                .all(|l| l.starts_with("Volume ") || l.starts_with("Chapter "))
                && labels.len() > 1
            {
                let w = if labels[0].starts_with("Volume ") {
                    "Volumes"
                } else {
                    "Chapters"
                };
                let nums: Vec<String> = labels
                    .iter()
                    .map(|l| l.split_once(' ').map_or(l.clone(), |x| x.1.to_owned()))
                    .collect();
                format!("{w} {} of {series_name}", and_list(&nums))
            } else {
                format!(
                    "{} of {series_name}",
                    list_names(&labels.iter().map(String::as_str).collect::<Vec<_>>())
                )
            };
            (
                format!(
                    "Move {}",
                    crate::ui::library::plural(d.books.len() as i64, word)
                ),
                sub,
                (format!("/s/{}?select", d.books[0].3), series_name),
            )
        }
    };
    let rows: Vec<PlanRow> = match &d.plan {
        Some(Ok(p)) => p
            .steps
            .iter()
            .map(|s| PlanRow {
                book: s.book,
                from: s.from.clone(),
                to: s.to.clone(),
                clash: s.clash,
                skip: s.skip,
            })
            .collect(),
        _ => Vec::new(),
    };
    let plan = match &d.plan {
        Some(Ok(_)) => Some(Ok(&rows[..])),
        Some(Err(e)) => Some(Err(e.as_str())),
        None => None,
    };
    let size = match &d.series {
        Some(_) => d.series_size,
        None => d
            .books
            .iter()
            .filter(|b| !ask.skip.contains(&b.0))
            .map(|b| b.5)
            .sum(),
    };
    let ids: Vec<i64> = d.books.iter().map(|b| b.0).collect();
    move_page(&MovePage {
        theme: me.theme,
        follow: me.follow,
        back: (&back.0, &back.1),
        heading: &heading,
        sub: &sub,
        series: d.series.as_ref().map(|s| s.id),
        books: &ids,
        word,
        places: &d.places,
        library: &d.library,
        collections: &d.collections,
        collection: &d.collection,
        name: &d.name,
        query: &ask.query,
        targets: &d.targets,
        more: d.more,
        to: if d.series.is_some() {
            ask.into
        } else {
            ask.to.filter(|_| !ask.new)
        },
        new: ask.new,
        plan,
        size,
        error,
    })
    .into_string()
}

/// `GET /move`: where to, then the plan as a dry run.
pub async fn move_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let get = |k: &str| query_all(q.as_deref(), k);
    let ask = MoveAsk::from(&get);
    let d = move_data(&state, &me, &ask).await?;
    Ok(Html(move_html(&me, &ask, &d, None)).into_response())
}

/// `POST /move`: carries out the plan.
pub async fn move_apply(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let get = |k: &str| all(&f, k);
    let ask = MoveAsk::from(&get);
    let d = move_data(&state, &me, &ask).await?;
    let Some((kind, payload)) = ask.change() else {
        let mut q: Vec<String> = ask.books.iter().map(|b| format!("b={b}")).collect();
        if let Some(s) = ask.series {
            q.push(format!("s={s}"));
        }
        return Ok(see_other(&format!("/move?{}", q.join("&"))));
    };
    if let Some(Err(e)) = &d.plan {
        return Ok((
            StatusCode::BAD_REQUEST,
            Html(move_html(&me, &ask, &d, Some(e))),
        )
            .into_response());
    }
    let what = match (&d.series, d.books.len()) {
        (Some(s), _) => s.name.clone(),
        (None, 1) => d.books[0].1.clone(),
        (None, n) => format!(
            "{n} books of {}",
            d.books[0].4.rsplit('/').next().unwrap_or_default()
        ),
    };
    let target = d.target_name.clone().unwrap_or_default();
    let title = match kind {
        "merge" => format!("Merge {what} into {target}"),
        "series" => {
            let from = d
                .series
                .as_ref()
                .map(|s| s.path.clone())
                .unwrap_or_default();
            format!(
                "Move {from} → {}",
                [
                    ask.library.as_deref().unwrap_or(""),
                    ask.collection.as_deref().unwrap_or(""),
                    &ask.name
                ]
                .iter()
                .filter(|p| !p.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("/")
            )
        }
        _ => match ask.to.filter(|_| !ask.new) {
            Some(_) => format!("Move {what} to {target}"),
            None => format!("Move {what} to a new series, {}", ask.name),
        },
    };
    let (op, done) = queue(&state, &me, kind, payload, title).await?;
    // Where the books went: their series' page.
    let back = match (&done, kind) {
        (Some(s), _) if s.state != "done" => "/jobs".to_owned(),
        (None, _) => "/jobs".to_owned(),
        (_, "series") => format!("/s/{}", ask.series.unwrap_or(0)),
        (_, "merge") => format!("/s/{}", ask.into.unwrap_or(0)),
        _ => {
            let first = ask.books.first().copied().unwrap_or(0);
            let s = state
                .query(move |c| Ok(c.book(first)?.map(|b| b.series_id)))
                .await?
                .unwrap_or(0);
            format!("/s/{s}")
        }
    };
    Ok(back_to(&back, op))
}

// Organising many at once (a library page's organise mode).

/// What was picked on a library page: its collections (`c`) and series
/// (`s`), in library `l`.
#[derive(Clone, Debug, Default)]
struct Picked {
    library: String,
    collections: Vec<String>,
    series: Vec<i64>,
}

impl Picked {
    fn from(get: &dyn Fn(&str) -> Vec<String>) -> Self {
        let mut collections: Vec<String> = get("c").into_iter().filter(|c| !c.is_empty()).collect();
        collections.dedup();
        let mut series: Vec<i64> = get("s").iter().filter_map(|v| v.parse().ok()).collect();
        series.dedup();
        Self {
            library: get("l").into_iter().next().unwrap_or_default(),
            collections,
            series,
        }
    }

    fn is_empty(&self) -> bool {
        self.collections.is_empty() && self.series.is_empty()
    }

    /// As a query: `l=…&c=…&s=…`.
    fn query(&self) -> String {
        let enc = crate::libraries::encode_path_part;
        let mut q = vec![format!("l={}", enc(&self.library))];
        q.extend(self.collections.iter().map(|c| format!("c={}", enc(c))));
        q.extend(self.series.iter().map(|s| format!("s={s}")));
        q.join("&")
    }
}

/// The series picked, each collection's included, as `(series, books'
/// bytes)`; and the library they are in. Every one must be in the
/// library, and seen.
fn picked_series(
    c: &Catalog,
    me: &Viewer,
    p: &Picked,
) -> Result<(Library, Vec<(crate::catalog::Series, u64)>), Failure> {
    let lib = libraries(c, me)?
        .into_iter()
        .find(|l| l.folder == p.library)
        .ok_or(Failure::NotFound)?;
    let mut out: Vec<(crate::catalog::Series, u64)> = Vec::new();
    let mut add = |c: &Catalog, s: crate::catalog::Series| -> Result<(), Failure> {
        if out.iter().any(|(o, _)| o.id == s.id) {
            return Ok(());
        }
        let size = c.books(s.id)?.iter().map(|b| b.size).sum();
        out.push((s, size));
        Ok(())
    };
    for name in &p.collections {
        let rows = c.series_rows(&lib.folder, Some(name))?;
        if rows.is_empty() {
            return Err(Failure::NotFound);
        }
        for r in rows {
            add(c, r.series)?;
        }
    }
    for id in &p.series {
        let s = c
            .series_by_id(*id)?
            .filter(|s| me.sees(&s.path) && library_of(&s.path) == lib.folder)
            .ok_or(Failure::NotFound)?;
        add(c, s)?;
    }
    Ok((lib, out))
}

/// A series picked: its id, name, and books as `(id, pages, EPUB)`.
type PickedSeries = (i64, String, Vec<(i64, i64, bool)>);

/// `POST /many`: the organise bar of a library page: `do` (read, unread,
/// naming, rename, move, trash) for the collections and series picked.
pub async fn many(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let get = |k: &str| all(&f, k);
    let picked = Picked::from(&get);
    let action = field(&f, "do").to_owned();
    let viewer = me.clone();
    let p2 = picked.clone();
    let (lib, series) = state
        .query(move |c| {
            let (lib, series) = picked_series(c, &viewer, &p2)?;
            let ids: Vec<PickedSeries> = series
                .into_iter()
                .map(|(s, _)| -> Result<_, Failure> {
                    let books = c
                        .books(s.id)?
                        .into_iter()
                        .map(|b| (b.id, b.page_count, b.text))
                        .collect();
                    Ok((s.id, s.name, books))
                })
                .collect::<Result<_, _>>()?;
            Ok((lib, ids))
        })
        .await?;
    let back = format!("{}?select", lib.url());
    if series.is_empty() {
        return Ok(see_other(&back));
    }
    let organise = may_organise(&me, &lib.folder);
    match action.as_str() {
        "read" | "unread" => {
            let (id, read) = (me.id, action == "read");
            let books: Vec<(i64, i64, bool)> =
                series.iter().flat_map(|s| s.2.iter().copied()).collect();
            state
                .accounts(move |a| {
                    for (book, total, epub) in books {
                        let key = format!("{}:{book}", if epub { "epos" } else { "pos" });
                        if read {
                            let v = if epub {
                                format!("{total}:0")
                            } else {
                                total.to_string()
                            };
                            a.keep(id, &[(key, v)], false)?;
                        } else {
                            a.unkeep(id, &[key])?;
                        }
                    }
                    Ok(())
                })
                .await?;
            Ok(see_other(&lib.url()))
        }
        _ if !organise => Err(refuse(&me)),
        "naming" => {
            let q: Vec<String> = series.iter().map(|s| format!("s={}", s.0)).collect();
            Ok(see_other(&format!("/naming?{}", q.join("&"))))
        }
        "rename" if picked.collections.is_empty() && picked.series.len() == 1 => {
            Ok(see_other(&format!("/move?s={}", picked.series[0])))
        }
        "rename" if picked.series.is_empty() && picked.collections.len() == 1 => Ok(see_other(
            &format!("/many/move?{}&rename=1", picked.query()),
        )),
        "rename" | "move" => Ok(see_other(&format!("/many/move?{}", picked.query()))),
        "trash" => {
            let names: Vec<&str> = picked
                .collections
                .iter()
                .map(String::as_str)
                .chain(
                    series
                        .iter()
                        .filter(|s| picked.series.contains(&s.0))
                        .map(|s| s.1.as_str()),
                )
                .collect();
            let title = format!("Trash {}", list_names(&names));
            let ids: Vec<i64> = series.iter().map(|s| s.0).collect();
            let (op, _) = queue(&state, &me, "trash", json!({ "series": ids }), title).await?;
            Ok(back_to("/trash", op))
        }
        _ => Err(Failure::NotFound),
    }
}

/// What `/many/move` asks: what was picked, then the library `to`, and
/// whether all go into one collection (`how=into`, `into`) or each keeps
/// its own; `rename=1`: one collection renamed.
struct ManyAsk {
    picked: Picked,
    to: Option<String>,
    together: bool,
    into: String,
    rename: bool,
}

impl ManyAsk {
    fn from(get: &dyn Fn(&str) -> Vec<String>) -> Self {
        let one = |k: &str| get(k).into_iter().next().unwrap_or_default();
        let rename = one("rename") == "1";
        Self {
            picked: Picked::from(get),
            to: get("to").into_iter().next(),
            together: rename || one("how") == "into",
            into: one("into").trim().to_owned(),
            rename,
        }
    }
}

/// What the page needs.
struct ManyData {
    lib: Library,
    places: Vec<crate::ui::organise::Place>,
    library: String,
    collections: Vec<String>,
    series: Vec<(crate::catalog::Series, u64)>,
    notes: Vec<String>,
    plan: Option<Result<organise::Plan, String>>,
    /// The kind and payload of the change.
    kind: &'static str,
    payload: Value,
    /// A cosplayer renamed: the cosplayer it merges into, if any.
    merge_into: Option<String>,
}

async fn many_data(state: &AppState, me: &Viewer, ask: &ManyAsk) -> Result<ManyData, Failure> {
    use crate::ui::organise::Place;
    let viewer = me.clone();
    let (picked, to, together, into, rename) = (
        ask.picked.clone(),
        ask.to.clone(),
        ask.together,
        ask.into.clone(),
        ask.rename,
    );
    state
        .query(move |c| {
            if picked.is_empty() {
                return Err(Failure::NotFound);
            }
            let (lib, series) = picked_series(c, &viewer, &picked)?;
            if !may_organise(&viewer, &lib.folder) {
                return Err(refuse(&viewer));
            }
            let all = libraries(c, &viewer)?;
            let places: Vec<Place> = all
                .iter()
                // A cosplay library's sets go to cosplay libraries only:
                // their folders are cosplayers, not collections.
                .filter(|l| {
                    may_organise(&viewer, &l.folder)
                        && (l.kind == crate::libraries::Kind::Cosplay)
                            == (lib.kind == crate::libraries::Kind::Cosplay)
                })
                .map(|l| Place {
                    folder: l.folder.clone(),
                    name: l.name.clone(),
                    colour: l.colour.1,
                })
                .collect();
            let library = to
                .filter(|t| places.iter().any(|p| &p.folder == t))
                .unwrap_or_else(|| lib.folder.clone());
            let target = all.iter().find(|l| l.folder == library).unwrap_or(&lib);
            let collections: Vec<String> =
                c.collections(&library)?.into_iter().map(|x| x.0).collect();
            let w = lib.kind.words();
            // Where each goes, and the notes on collections that meet.
            let mut notes = Vec::new();
            let items: Vec<Value> = series
                .iter()
                .map(|(s, _)| {
                    let (_, coll, name) = split_series_path(&s.path);
                    json!({
                        "series": s.id,
                        "library": library,
                        "collection": if together { into.as_str() } else { coll },
                        "name": name,
                    })
                })
                .collect();
            if rename {
                if collections.iter().any(|c| c == &into) && !picked.collections.contains(&into) {
                    notes.push(format!(
                        "{} {into} is there already: its {} and these go together.",
                        crate::ui::library::capitalised(w.collection.0),
                        w.series.1
                    ));
                }
            } else if library != lib.folder {
                let mut met: Vec<&str> = Vec::new();
                for (s, _) in &series {
                    let (_, coll, _) = split_series_path(&s.path);
                    let goes = if together { into.as_str() } else { coll };
                    if !goes.is_empty()
                        && collections.iter().any(|c| c == goes)
                        && !met.contains(&goes)
                    {
                        met.push(goes);
                    }
                }
                for m in met {
                    notes.push(format!(
                        "{m} is in {} already: these go in beside its {}.",
                        target.name, w.series.1
                    ));
                }
            }
            let asked = if rename {
                !into.is_empty() && !picked.collections.contains(&into)
            } else {
                library != lib.folder || together
            };
            let mut kind = "series";
            let mut payload = json!({ "many": items });
            let mut merge_into = None;
            // A cosplayer renamed: its variants, the cosplayer in their
            // names changed too (the tidy files them by it), and the old
            // spelling remembered; a name another has merges them.
            if rename && lib.kind == crate::libraries::Kind::Cosplay {
                let from = picked.collections.first().cloned().unwrap_or_default();
                kind = "cosplayer";
                payload = json!({ "library": lib.folder, "from": from, "to": into });
                notes.clear();
                let key = into.to_lowercase();
                let same: Vec<&String> = collections
                    .iter()
                    .filter(|c| **c != from && c.to_lowercase() == key)
                    .collect();
                let target = same.iter().find(|c| ***c == into).or(same.first()).copied();
                // Other spellings of either name go along (the spelling
                // is remembered in lower case).
                let also: Vec<String> = collections
                    .iter()
                    .filter(|c| {
                        **c != from
                            && Some(*c) != target
                            && (c.to_lowercase() == from.to_lowercase() || c.to_lowercase() == key)
                    })
                    .cloned()
                    .collect();
                if let Some(target) = target {
                    let sets_of = |who: &str| -> Result<Vec<String>, Failure> {
                        let under = format!("{}/{who}/", lib.folder);
                        Ok(c.series()?
                            .into_iter()
                            .filter(|s| s.path.starts_with(&under))
                            .map(|s| s.name)
                            .collect())
                    };
                    let theirs = sets_of(target)?;
                    let mut mine = sets_of(&from)?;
                    for a in &also {
                        mine.extend(sets_of(a)?);
                    }
                    let both: Vec<String> = mine
                        .iter()
                        .filter(|m| theirs.iter().any(|t| t.eq_ignore_ascii_case(m)))
                        .cloned()
                        .collect();
                    let mut n = format!(
                        "Merging into {target} ({}): its sets and these go together.",
                        crate::ui::library::plural(theirs.len() as i64, w.series)
                    );
                    match both.len() {
                        0 => {}
                        1 => n.push_str(&format!(
                            " {} is in both: they become one set, the variants side by side.",
                            both[0]
                        )),
                        _ => n.push_str(&format!(
                            " {} are in both: each becomes one set, the variants side by side.",
                            and_list(&both)
                        )),
                    }
                    notes.push(n);
                    merge_into = Some((*target).clone());
                }
                if !also.is_empty() {
                    notes.push(format!(
                        "{} {} only in capitals: {} to {into} too.",
                        and_list(&also),
                        if also.len() == 1 { "differs" } else { "differ" },
                        if also.len() == 1 {
                            "it goes"
                        } else {
                            "they go"
                        }
                    ));
                }
            }
            let plan = asked.then(|| organise::plan(c, kind, &payload));
            Ok(ManyData {
                lib,
                places,
                library,
                collections,
                series,
                notes,
                plan,
                kind,
                payload,
                merge_into,
            })
        })
        .await
}

fn many_html(me: &Viewer, ask: &ManyAsk, d: &ManyData, error: Option<&str>) -> String {
    use crate::ui::organise::{ManyMovePage, PlanRow, many_move_page};
    let w = d.lib.kind.words();
    let names: Vec<&str> = ask
        .picked
        .collections
        .iter()
        .map(String::as_str)
        .chain(
            d.series
                .iter()
                .filter(|(s, _)| ask.picked.series.contains(&s.id))
                .map(|(s, _)| s.name.as_str()),
        )
        .collect();
    let cosplay = d.lib.kind == crate::libraries::Kind::Cosplay;
    let heading = match (ask.rename, ask.picked.collections.first()) {
        (true, Some(c)) if cosplay => format!("Rename or merge the {} {c}", w.collection.0),
        (true, Some(c)) => format!("Rename the {} {c}", w.collection.0),
        _ => format!(
            "Move {}",
            crate::ui::library::plural(d.series.len() as i64, w.series)
        ),
    };
    let sub = format!("{} · {}", d.lib.name, list_names(&names));
    let rows: Vec<PlanRow> = match &d.plan {
        Some(Ok(p)) => p
            .steps
            .iter()
            .map(|s| PlanRow {
                book: None,
                from: s.from.clone(),
                to: s.to.clone(),
                clash: s.clash,
                skip: false,
            })
            .collect(),
        _ => Vec::new(),
    };
    let plan = match &d.plan {
        Some(Ok(_)) => Some(Ok(&rows[..])),
        Some(Err(e)) => Some(Err(e.as_str())),
        None => None,
    };
    let back = format!("{}?select", d.lib.url());
    let picked = ask.picked.query();
    many_move_page(&ManyMovePage {
        theme: me.theme,
        follow: me.follow,
        back: (&back, &d.lib.name),
        heading: &heading,
        sub: &sub,
        picked: &picked,
        words: (w.collection, w.series),
        rename: ask
            .rename
            .then(|| ask.picked.collections.first().map(String::as_str))
            .flatten(),
        places: &d.places,
        library: &d.library,
        together: ask.together,
        into: &ask.into,
        collections: &d.collections,
        notes: &d.notes,
        plan,
        files: d.kind == "cosplayer",
        merge_into: d.merge_into.as_deref(),
        series: d.series.len(),
        size: d.series.iter().map(|(_, b)| b).sum(),
        error,
    })
    .into_string()
}

/// `GET /many/move`: where the series picked go, then the plan.
pub async fn many_move_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let get = |k: &str| query_all(q.as_deref(), k);
    let ask = ManyAsk::from(&get);
    let d = many_data(&state, &me, &ask).await?;
    Ok(Html(many_html(&me, &ask, &d, None)).into_response())
}

/// `POST /many/move`: carries the plan out, as one change.
pub async fn many_move_apply(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let get = |k: &str| all(&f, k);
    let ask = ManyAsk::from(&get);
    let d = many_data(&state, &me, &ask).await?;
    match &d.plan {
        None => return Ok(see_other(&format!("/many/move?{}", ask.picked.query()))),
        Some(Err(e)) => {
            return Ok((
                StatusCode::BAD_REQUEST,
                Html(many_html(&me, &ask, &d, Some(e))),
            )
                .into_response());
        }
        Some(Ok(_)) => {}
    }
    let w = d.lib.kind.words();
    let target = d
        .places
        .iter()
        .find(|p| p.folder == d.library)
        .map_or(d.library.clone(), |p| p.name.clone());
    let title = match (ask.rename, ask.picked.collections.first()) {
        (true, Some(c)) if d.merge_into.is_some() => {
            format!("Merge the {} {c} into {}", w.collection.0, ask.into)
        }
        (true, Some(c)) => format!("Rename the {} {c} to {}", w.collection.0, ask.into),
        _ => {
            let to = if ask.together && !ask.into.is_empty() {
                format!("{target} / {}", ask.into)
            } else {
                target.clone()
            };
            format!(
                "Move {} to {to}",
                crate::ui::library::plural(d.series.len() as i64, w.series)
            )
        }
    };
    let (op, done) = queue(&state, &me, d.kind, d.payload.clone(), title).await?;
    let lib_url = d
        .places
        .iter()
        .find(|p| p.folder == d.library)
        .map_or(d.lib.url(), |p| Library::from_folder(&p.folder, 0, 0).url());
    let back = match done {
        Some(s) if s.state == "done" => {
            if ask.together && !ask.into.is_empty() {
                format!(
                    "{lib_url}?c={}",
                    crate::libraries::encode_path_part(&ask.into)
                )
            } else {
                lib_url
            }
        }
        _ => "/jobs".to_owned(),
    };
    Ok(back_to(&back, op))
}

// Details.

/// The edited fields, as the form names them.
const TEXT_FIELDS: [(&str, &str); 5] = [
    ("title", "title"),
    ("summary", "summary"),
    ("number", "number"),
    ("year", "year"),
    ("language", "language"),
];
const LIST_FIELDS: [(&str, &str); 6] = [
    ("authors", "authors"),
    ("publishers", "publishers"),
    ("genres", "genres"),
    ("tags", "tags"),
    ("characters", "characters"),
    ("works", "works"),
];

/// A book's details as the form shows them: field → text.
fn form_values(d: &crate::catalog::StoredDetails) -> HashMap<&'static str, String> {
    let mut v = HashMap::new();
    v.insert("title", d.title.clone());
    v.insert("summary", d.summary.clone());
    v.insert(
        "number",
        d.number.map(|n| n.to_string()).unwrap_or_default(),
    );
    v.insert("year", d.year.map(|n| n.to_string()).unwrap_or_default());
    v.insert("language", d.language.clone());
    v.insert("kind", d.kind.clone().unwrap_or_default());
    v.insert("direction", d.direction.clone().unwrap_or_default());
    v.insert(
        "cover",
        d.cover_page
            .map(|n| (n + 1).to_string())
            .unwrap_or_default(),
    );
    v.insert("authors", d.authors.join(", "));
    v.insert("publishers", d.publishers.join(", "));
    v.insert("genres", d.genres.join(", "));
    v.insert("tags", d.tags.join(", "));
    v.insert("characters", d.characters.join(", "));
    v.insert("works", d.works.join(", "));
    v
}

/// A cosplay variant's details as the form shows them: what was not edited
/// in the UI comes from its name, `[Photographer] Cosplayer - Set -
/// Variant` (the scan reads names the manga way, which puts the
/// photographer among the authors), else the cosplayer's folder. Saved,
/// the cosplayers are the book's authors, the photographer its publisher
/// and the variant its title.
fn cosplay_values(
    v: &mut HashMap<&'static str, String>,
    name: &str,
    series_path: &str,
    edits: &[(String, String)],
) {
    let n = crate::names::cosplay_name(name);
    let edited = |f: &str| edits.iter().any(|(k, _)| k == f);
    if !edited("authors") {
        let who = if n.cosplayer.is_empty() {
            crate::libraries::collection_of(series_path)
                .map(|c| c.rsplit('/').next().unwrap_or(c).to_owned())
                .unwrap_or_default()
        } else {
            n.cosplayer
        };
        v.insert("authors", who);
    }
    if !edited("publishers") {
        v.insert("publishers", n.circle);
    }
    if !edited("title") {
        v.insert("title", n.variant);
    }
}

struct DetailsData {
    books: Vec<crate::ui::organise::DetailBook>,
    /// The first book's series: (id, name).
    series: (i64, String),
    /// Per field: the value all books share, or `None` (mixed), and the
    /// values each has.
    values: HashMap<&'static str, (Option<String>, Vec<String>)>,
    /// The first book's first pages, for the cover picker: (number, url).
    pages: Vec<(i64, crate::copies::Src)>,
    /// The books are variants of a set in a cosplay library.
    cosplay: bool,
    /// The books' names, as the cosplay fields were read from them.
    names: Vec<String>,
    /// The cosplay library's cosplayers (its collections).
    cosplayers: Vec<String>,
}

async fn details_data(
    state: &AppState,
    me: &Viewer,
    books: Vec<i64>,
) -> Result<DetailsData, Failure> {
    let viewer = me.clone();
    state
        .query(move |c| {
            let mut found = Vec::new();
            let mut values: HashMap<&'static str, (Option<String>, Vec<String>)> = HashMap::new();
            let mut series = None;
            let mut cosplay = false;
            let mut names = Vec::new();
            let mut found_path = String::new();
            let libs = libraries(c, &viewer)?;
            for (i, id) in books.iter().enumerate() {
                let book = c.book(*id)?.ok_or(Failure::NotFound)?;
                let s = c.series_by_id(book.series_id)?.ok_or(Failure::NotFound)?;
                if !viewer.sees(&s.path) {
                    return Err(Failure::NotFound);
                }
                if !may_organise(&viewer, library_of(&s.path)) {
                    return Err(refuse(&viewer));
                }
                let d = c.details(&book.path)?.unwrap_or_default();
                let mut shown = form_values(&d);
                if i == 0 {
                    cosplay = libs.iter().any(|l| {
                        l.folder == library_of(&s.path) && l.kind == crate::libraries::Kind::Cosplay
                    });
                }
                if cosplay {
                    cosplay_values(&mut shown, &book.name, &s.path, &c.edits(book.id)?);
                    // The set is its series, named after its folder.
                    shown.insert("set", s.name.clone());
                }
                names.push(book.name.clone());
                for (k, v) in shown {
                    let e = values.entry(k).or_insert((None, Vec::new()));
                    if i == 0 {
                        e.0 = Some(v.clone());
                    } else if e.0.as_ref() != Some(&v) {
                        e.0 = None;
                    }
                    e.1.push(v);
                }
                let label = crate::ui::library::book_label(&book.name, d.number, d.kind.as_deref());
                let cover = c.book_cover(book.id)?;
                let url = cover.as_ref().map(crate::copies::cover_src);
                let format = if book.photos {
                    "photo folder".to_owned()
                } else {
                    book.path
                        .rsplit_once('.')
                        .map_or(String::new(), |(_, e)| format!(".{}", e.to_lowercase()))
                };
                series.get_or_insert((s.id, s.name.clone()));
                if found_path.is_empty() {
                    found_path = s.path.clone();
                }
                found.push(crate::ui::organise::DetailBook {
                    id: book.id,
                    label,
                    cover: url,
                    colour: cover.and_then(|cv| cv.colour),
                    pages: book.page_count,
                    size: book.size,
                    format,
                });
            }
            let Some(series) = series else {
                return Err(Failure::NotFound);
            };
            let mut pages = Vec::new();
            if found.len() == 1 {
                // Every page, for the cover window (its pictures load as
                // they scroll into view), up to a bound.
                for p in c.pages(found[0].id)?.into_iter().take(COVER_PAGES) {
                    let url = crate::copies::thumb_src(c, &p)?;
                    pages.push((p.number + 1, url));
                }
            }
            let cosplayers = if cosplay {
                c.collections(library_of(&found_path))?
                    .into_iter()
                    .map(|x| x.0)
                    .collect()
            } else {
                Vec::new()
            };
            Ok(DetailsData {
                books: found,
                series,
                values,
                pages,
                cosplay,
                names,
                cosplayers,
            })
        })
        .await
}

/// The most pages the cover window offers.
const COVER_PAGES: usize = 2000;

/// `GET /details?b=…`: one book's details, or several at once.
pub async fn details_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let d = details_data(&state, &me, query_ids(q.as_deref(), "b")).await?;
    Ok(Html(details_html(&me, &d)).into_response())
}

fn details_html(me: &Viewer, d: &DetailsData) -> String {
    use crate::ui::organise::{DetailField, DetailsPage, details_page};
    let many = d.books.len() > 1;
    // What each book has, when they differ: "EN, empty, EN".
    let mixed: HashMap<&str, String> = d
        .values
        .iter()
        .map(|(k, (_, all))| {
            let shown: Vec<&str> = all
                .iter()
                .take(6)
                .map(|v| if v.is_empty() { "empty" } else { v.as_str() })
                .collect();
            let sep = if *k == "number" { " · " } else { "; " };
            (*k, shown.join(sep))
        })
        .collect();
    let field = |name: &'static str, label: &'static str| DetailField {
        name,
        label,
        value: d.values.get(name).and_then(|v| v.0.clone()),
        mixed: mixed.get(name).map_or("", String::as_str),
    };
    let cosplay_fields = [
        field("authors", "Cosplayer"),
        field("publishers", "Photographer / Publisher"),
        field("set", "Set"),
        field("title", "Variant"),
        field("characters", "Characters"),
        field("works", "Original work"),
        field("tags", "Tags"),
        field("summary", "Summary"),
        field("year", "Released"),
    ];
    let fields = [
        field("title", "Title"),
        field("number", "Number"),
        field("kind", "Kind"),
        field("authors", "Authors"),
        field("publishers", "Circle or publisher"),
        field("language", "Language"),
        field("genres", "Genres"),
        field("tags", "Tags"),
        field("summary", "Summary"),
        field("year", "Released"),
        field("direction", "Reading direction"),
    ];
    let heading = if many {
        format!(
            "Details · {}",
            crate::html::plural(d.books.len() as i64, "book", "books")
        )
    } else {
        format!("Details · {}", d.books[0].label)
    };
    let labels: Vec<&str> = d.books.iter().map(|b| b.label.as_str()).collect();
    let sub = format!("{}, {}", d.series.1, list_names(&labels));
    let cover = d
        .values
        .get("cover")
        .and_then(|v| v.0.as_ref())
        .and_then(|c| c.parse::<i64>().ok())
        .unwrap_or(1);
    let back = format!("/s/{}", d.series.0);
    details_page(&DetailsPage {
        theme: me.theme,
        follow: me.follow,
        back: (&back, &d.series.1),
        heading: &heading,
        sub: &sub,
        books: &d.books,
        series: &d.series.1,
        fields: if d.cosplay { &cosplay_fields } else { &fields },
        cosplay: d.cosplay,
        names: &d.names,
        cosplayers: &d.cosplayers,
        pages: &d.pages,
        cover,
    })
    .into_string()
}

/// `POST /details`: the fields changed (compared with `was_<field>`).
pub async fn details_save(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let books = all_ids(&f, "b");
    let d = details_data(&state, &me, books.clone()).await?;
    let mut set = serde_json::Map::new();
    let changed = |k: &str| -> Option<String> {
        let now = field(&f, k);
        let was = field(&f, &format!("was_{k}"));
        (now != was && now != "\u{1}mixed" && !(now.is_empty() && was == "\u{1}mixed"))
            .then(|| now.trim().to_owned())
    };
    for (k, _) in TEXT_FIELDS {
        if let Some(v) = changed(k) {
            let value = match k {
                "number" => v
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .map_or(Value::Null, |n| json!(n)),
                "year" => v
                    .parse::<i32>()
                    .ok()
                    .filter(|y| (0..=9999).contains(y))
                    .map_or(Value::Null, |y| json!(y)),
                _ => json!(
                    v.chars()
                        .take(if k == "summary" { 20_000 } else { 500 })
                        .collect::<String>()
                ),
            };
            set.insert(k.to_owned(), value);
        }
    }
    for k in ["kind", "direction"] {
        if let Some(v) = changed(k) {
            let ok = matches!(
                (k, v.as_str()),
                ("kind", "volume" | "chapter") | ("direction", "rtl" | "ltr")
            );
            set.insert(k.to_owned(), if ok { json!(v) } else { Value::Null });
        }
    }
    if let Some(v) = changed("cover") {
        set.insert(
            "cover".into(),
            v.parse::<i64>()
                .ok()
                .filter(|&n| n >= 1)
                .map_or(Value::Null, |n| json!(n - 1)),
        );
    }
    for (k, _) in LIST_FIELDS {
        if let Some(v) = changed(k) {
            let names: Vec<String> = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(200).collect())
                .take(100)
                .collect();
            set.insert(k.to_owned(), json!(names));
        }
    }
    let back = format!("/s/{}", d.series.0);
    // A cosplay set's names: its variants renamed to the standard, which
    // the tidy then files under the cosplayer and set they name.
    let renames = if d.cosplay {
        cosplay_renames(&d, &changed)?
    } else {
        Vec::new()
    };
    if set.is_empty() && renames.is_empty() {
        return Ok(see_other(&back));
    }
    let what = if d.books.len() == 1 {
        d.books[0].label.clone()
    } else {
        format!("{} books", d.books.len())
    };
    let mut op = None;
    if !set.is_empty() {
        let title = format!("Details of {what}");
        let payload = json!({ "books": books, "set": set });
        op = Some(queue(&state, &me, "details", payload, title).await?.0);
    }
    if renames.is_empty() {
        return Ok(back_to(&back, op.unwrap_or_default()));
    }
    let files: Vec<&str> = renames.iter().map(|r| r.1.as_str()).collect();
    let title = format!("Rename {}", list_names(&files));
    let payload = json!({
        "books": renames.iter().map(|(id, to)| json!({ "id": id, "to": to })).collect::<Vec<_>>()
    });
    let (op, done) = queue(&state, &me, "rename", payload, title).await?;
    if done.as_ref().is_none_or(|s| s.state != "done") {
        return Ok(back_to("/jobs", op));
    }
    // Back to the set where the tidy put it, once it has (it runs right
    // after the rename); else to the cosplayer.
    let first = books.first().copied().unwrap_or_default();
    let (who, name) = (renames_who(&changed), changed("set"));
    for _ in 0..60 {
        let at = state
            .query(move |c| {
                let Some(b) = c.book(first)? else {
                    return Ok(None);
                };
                Ok(c.series_by_id(b.series_id)?.map(|s| (s.id, s.path)))
            })
            .await?;
        if let Some((id, path)) = at {
            let (_, coll, set_name) = split_series_path(&path);
            let placed = who
                .as_deref()
                .is_none_or(|w| coll.rsplit('/').next() == Some(w))
                && name.as_deref().is_none_or(|n| set_name == n);
            if placed {
                return Ok(back_to(&format!("/s/{id}"), op));
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(back_to("/jobs", op))
}

/// The cosplayer a cosplay set's details name, if changed: the first of
/// them.
fn renames_who(changed: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    changed("authors").and_then(|v| {
        v.split(',')
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .find(|s| !s.is_empty())
    })
}

/// A cosplay set's variants renamed after its details: `(book, new file
/// name)` for each whose standard name, `[Photographer] Cosplayer - Set -
/// Variant`, changes with the cosplayer, photographer, set or variant
/// changed. A field left mixed keeps each variant's own.
fn cosplay_renames(
    d: &DetailsData,
    changed: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<(i64, String)>, Failure> {
    let clean = |v: &str| v.split_whitespace().collect::<Vec<_>>().join(" ");
    let (who, circle, set, variant) = (
        changed("authors").map(|v| {
            v.split(',')
                .map(clean)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        }),
        changed("publishers").map(|v| clean(&v)),
        changed("set").map(|v| clean(&v)),
        changed("title").map(|v| clean(&v)),
    );
    if who.is_none() && circle.is_none() && set.is_none() && variant.is_none() {
        return Ok(Vec::new());
    }
    if who.as_deref() == Some("") || set.as_deref() == Some("") {
        return Err(Failure::Forbidden("A cosplayer and a set, please.".into()));
    }
    let each = |k: &str, i: usize| -> String {
        d.values
            .get(k)
            .and_then(|v| v.1.get(i))
            .map(|v| clean(v))
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for (i, (b, name)) in d.books.iter().zip(&d.names).enumerate() {
        let who = who.clone().unwrap_or_else(|| each("authors", i));
        let set = set.clone().unwrap_or_else(|| each("set", i));
        let circle = circle.clone().unwrap_or_else(|| each("publishers", i));
        let variant = variant.clone().unwrap_or_else(|| each("title", i));
        if who.is_empty() || set.is_empty() {
            continue;
        }
        let stem = crate::names::cosplay_stem(&circle, &who, &set, &variant);
        // The name is the file's without its extension.
        if stem == *name {
            continue;
        }
        let to = match b.format.strip_prefix('.') {
            Some(ext) => format!("{stem}.{ext}"),
            None => stem,
        };
        if !organise::safe_name(&to) {
            return Err(Failure::Forbidden(format!("“{to}” can't be a file name.")));
        }
        out.push((b.id, to));
    }
    Ok(out)
}

// The trash.

/// Trash items the viewer may see and act on.
fn trash_for(c: &Catalog, me: &Viewer) -> Result<Vec<crate::journal::TrashItem>, Failure> {
    Ok(c.trash_items()?
        .into_iter()
        .filter(|t| me.sees(&t.from) && may_organise(me, library_of(&t.from)))
        .collect())
}

/// Whether a trash item that was at `from` is of a private library whose
/// account was removed: no one is left to empty it, so the admin may
/// delete it for good, unseen (`living`: the ids of the accounts there
/// are). A guest's are not: made a user again, it has them back.
pub(crate) fn of_the_removed(me: &Viewer, living: &[i64], from: &str) -> bool {
    me.is_admin()
        && me
            .owner_of(library_of(from))
            .is_some_and(|o| o != me.id && !living.contains(&o))
}

/// The ids of the accounts there are.
async fn living(state: &AppState) -> Result<Vec<i64>, Failure> {
    state
        .accounts(|a| Ok(a.all()?.into_iter().map(|a| a.id).collect()))
        .await
}

/// How many things in the trash `me` may act on (the settings menu's count).
pub(crate) async fn trash_count(state: &AppState, me: &Viewer) -> Result<usize, Failure> {
    let viewer = me.clone();
    match state.query(move |c| Ok(trash_for(c, &viewer)?.len())).await {
        Err(Failure::NotScanned) => Ok(0),
        other => other,
    }
}

/// `GET /trash[?all][&done=<op>]`: newest first, the first
/// [`crate::ui::admin::TRASH_PAGE`] unless `all`.
pub async fn trash_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    use crate::ui::admin::{Others, TRASH_PAGE, TrashPage, TrashRow};
    let all = q
        .as_deref()
        .is_some_and(|q| q.split('&').any(|p| p == "all"));
    let viewer = me.clone();
    let living = living(&state).await?;
    let (libraries, items, about, others) = match state
        .query(move |c| {
            let items = trash_for(c, &viewer)?;
            // What is in someone else's own library: counted, never named;
            // and of that, what removed accounts left.
            let mut others = Others::default();
            for t in c.trash_items()? {
                if items.iter().any(|i| i.id == t.id) {
                    continue;
                }
                let size = t.size.max(0) as u64;
                others.items += 1;
                others.bytes += size;
                if of_the_removed(&viewer, &living, &t.from) {
                    others.removed += 1;
                    others.removed_bytes += size;
                }
            }
            let mut about = Vec::new();
            for t in items.iter().take(if all { usize::MAX } else { TRASH_PAGE }) {
                let books = c.trash_books(t.id)?;
                let cover = match books.first() {
                    Some((b, ..)) => c.book_cover(*b)?,
                    None => None,
                };
                about.push((
                    books.len(),
                    crate::ui::library::tint(cover.as_ref(), t.series),
                ));
            }
            Ok((libraries(c, &viewer)?, items, about, others))
        })
        .await
    {
        Err(Failure::NotScanned) => (Vec::new(), Vec::new(), Vec::new(), Others::default()),
        other => other?,
    };
    let days = state.accounts(|a| Ok(a.trash_days()?)).await?;
    let done = match crate::serve::query_value(q.as_deref(), "done").and_then(|d| d.parse().ok()) {
        Some(op) => outcome(&state, &me, op)
            .await
            .map(|n| crate::ui::series::note(&n)),
        None => None,
    };
    let name_of = |path: &str| {
        let folder = library_of(path);
        libraries
            .iter()
            .find(|l| l.folder == folder)
            .map_or_else(|| folder.to_owned(), |l| l.name.clone())
    };
    let rows: Vec<TrashRow> = items
        .iter()
        .zip(&about)
        .map(|(t, (books, colour))| TrashRow {
            item: t,
            library: name_of(&t.from),
            books: *books,
            colour: colour.clone(),
        })
        .collect();
    // The originals optimizations kept: deleted early here too (the
    // admin's, as on the storage page), which ends their Undo.
    let (kept, kept_days) = if me.is_admin() {
        crate::storage::kept_lines(&state).await?
    } else {
        (Vec::new(), 0)
    };
    let main = crate::ui::admin::trash(&TrashPage {
        kept: &kept,
        kept_days,
        admin: me.is_admin(),
        days,
        rows: &rows,
        total: items.len(),
        bytes: items.iter().map(|t| t.size.max(0) as u64).sum(),
        others: if me.is_admin() {
            others
        } else {
            Others::default()
        },
        all,
        done,
    });
    let html = crate::admin::settings_page(
        &state,
        &me,
        crate::ui::settings::Here::Trash,
        maud::html! {},
        main,
    )
    .await?;
    Ok(Html(html).into_response())
}

/// `POST /trash`: action restore, erase or empty (items `t`), or keep
/// (`days`, the admin's).
pub async fn trash_action(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    // One item's own button: `restore:<id>` or `erase:<id>`.
    let one = field(&f, "one")
        .split_once(':')
        .and_then(|(a, id)| Some((a.to_owned(), id.parse::<i64>().ok()?)));
    let action = match &one {
        Some((a, _)) => a.clone(),
        None => field(&f, "action").to_owned(),
    };
    if action == "keep" {
        crate::auth::admin_only(&me, "set how long the trash keeps things")?;
        let days: i64 = field(&f, "days").parse().unwrap_or(30);
        if ![0, 7, 14, 30, 90].contains(&days) {
            return Err(Failure::NotFound);
        }
        state.accounts(move |a| Ok(a.set_trash_days(days)?)).await?;
        return Ok(see_other("/trash"));
    }
    let picked = match one {
        Some((_, id)) => vec![id],
        None => all_ids(&f, "t"),
    };
    // What removed accounts left: the admin deletes it for good, unseen.
    if action == "removed" {
        if !me.is_admin() {
            return Err(refuse(&me));
        }
        let viewer = me.clone();
        let living = living(&state).await?;
        let ids: Vec<i64> = state
            .query(move |c| {
                Ok(c.trash_items()?
                    .into_iter()
                    .filter(|t| of_the_removed(&viewer, &living, &t.from))
                    .map(|t| t.id)
                    .collect())
            })
            .await?;
        if ids.is_empty() {
            return Ok(see_other("/trash"));
        }
        let title = match ids.len() {
            1 => "Delete what a removed account left for good".to_owned(),
            n => format!("Delete {n} items removed accounts left for good"),
        };
        let (op, _) = queue(&state, &me, "erase", json!({ "items": ids }), title).await?;
        return Ok(back_to("/trash", op));
    }
    let viewer = me.clone();
    let items = state.query(move |c| trash_for(c, &viewer)).await?;
    // Anything picked the viewer may not touch: refused.
    if picked.iter().any(|p| !items.iter().any(|t| t.id == *p))
        || (action == "empty" && items.is_empty() && !me.is_admin())
    {
        return Err(refuse(&me));
    }
    let chosen: Vec<&crate::journal::TrashItem> = match action.as_str() {
        "empty" => items.iter().collect(),
        _ => items.iter().filter(|t| picked.contains(&t.id)).collect(),
    };
    if chosen.is_empty() {
        return Ok(see_other("/trash"));
    }
    let ids: Vec<i64> = chosen.iter().map(|t| t.id).collect();
    let names: Vec<&str> = chosen.iter().map(|t| t.name.as_str()).collect();
    let (kind, title) = match action.as_str() {
        "restore" => ("restore", format!("Restore {}", list_names(&names))),
        "erase" | "empty" => ("erase", format!("Delete {} for good", list_names(&names))),
        _ => return Err(Failure::NotFound),
    };
    let (op, _) = queue(&state, &me, kind, json!({ "items": ids }), title).await?;
    Ok(back_to("/trash", op))
}

// Jobs.

/// The changes the viewer may see: the admin every one, others their own.
async fn visible_ops(
    state: &AppState,
    me: &Viewer,
    limit: usize,
) -> Result<Vec<(Op, Option<OpState>)>, Failure> {
    let (id, admin) = (me.id, me.is_admin());
    let ops: Vec<Op> = state
        .accounts(move |a| Ok(a.recent_ops(limit)?))
        .await?
        .into_iter()
        .filter(|o| admin || o.account == Some(id))
        .collect();
    let ids: Vec<i64> = ops.iter().map(|o| o.id).collect();
    let states = match state
        .query(move |c| {
            let mut out = HashMap::new();
            for id in ids {
                if let Some(s) = c.op_state(id)? {
                    out.insert(id, s);
                }
            }
            Ok(out)
        })
        .await
    {
        Err(Failure::NotScanned) => HashMap::new(),
        other => other?,
    };
    let mut out: Vec<(Op, Option<OpState>)> = ops
        .into_iter()
        .map(|o| {
            let s = states.get(&o.id).cloned();
            (o, s)
        })
        .collect();
    // The worker's own changes (the cosplay tidy), for the admin.
    if me.is_admin() {
        let worker = match state.query(|c| Ok(c.worker_ops(10)?)).await {
            Err(Failure::NotScanned) => Vec::new(),
            other => other?,
        };
        for (s, kind, title) in worker {
            out.push((
                Op {
                    id: s.id,
                    account: None,
                    by: "the worker".into(),
                    kind,
                    payload: String::new(),
                    title,
                    control: String::new(),
                    created: s.started,
                },
                Some(s),
            ));
        }
        out.sort_by_key(|(o, _)| std::cmp::Reverse(o.created));
    }
    Ok(out)
}

/// Changes the jobs page shows before Older changes.
const JOBS_PAGE: usize = 40;

/// Whether a change is still to finish: running, paused or waiting.
fn going_state(s: Option<&OpState>) -> bool {
    s.is_none_or(|s| matches!(s.state.as_str(), "running" | "paused" | "queued"))
}

/// How many of `me`'s changes are still to finish (the settings menu's
/// count).
pub(crate) async fn going(state: &AppState, me: &Viewer) -> Result<usize, Failure> {
    Ok(visible_ops(state, me, JOBS_PAGE)
        .await?
        .iter()
        .filter(|(_, s)| going_state(s.as_ref()))
        .count())
}

/// `GET /jobs[?who=mine|worker][&all][&done=<op>]`.
pub async fn jobs_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    use crate::ui::admin::{JobRow, JobsPage, Who};
    let all = q
        .as_deref()
        .is_some_and(|q| q.split('&').any(|p| p == "all"));
    let who = Who::parse(&crate::serve::query_value(q.as_deref(), "who").unwrap_or_default());
    let limit = if all { 1000 } else { JOBS_PAGE };
    let ops = visible_ops(&state, &me, limit).await?;
    let done = match crate::serve::query_value(q.as_deref(), "done").and_then(|d| d.parse().ok()) {
        Some(op) => outcome(&state, &me, op)
            .await
            .map(|n| crate::ui::series::note(&n)),
        None => None,
    };
    // The admin undoes anything; a user its own changes; a guest nothing.
    let may_undo = |o: &Op| me.is_admin() || (me.role >= Role::User && op_in_own_folder(o, &me));
    // Optimizations whose originals are gone (freed early, or past their
    // keep time): nothing left to undo.
    let converts: Vec<i64> = ops
        .iter()
        .filter(|(o, _)| o.kind == "convert")
        .map(|(o, _)| o.id)
        .collect();
    let freed: std::collections::HashSet<i64> = match state
        .query(move |c| {
            let mut out = std::collections::HashSet::new();
            for op in converts {
                if c.originals_freed(op)? {
                    out.insert(op);
                }
            }
            Ok(out)
        })
        .await
    {
        Err(Failure::NotScanned) => Default::default(),
        other => other?,
    };
    fn row<'a>(x: &'a (Op, Option<OpState>), may: bool, freed: bool) -> JobRow<'a> {
        JobRow {
            op: &x.0,
            state: x.1.as_ref(),
            may_undo: may,
            freed,
        }
    }
    let now_running: Vec<JobRow> = ops
        .iter()
        .filter(|(_, s)| going_state(s.as_ref()))
        .map(|x| row(x, may_undo(&x.0), freed.contains(&x.0.id)))
        .collect();
    let journal: Vec<JobRow> = ops
        .iter()
        .filter(|(_, s)| !going_state(s.as_ref()))
        .filter(|(o, _)| match who {
            Who::Everyone => true,
            Who::Mine => o.account == Some(me.id),
            Who::Worker => o.id < 0,
        })
        .map(|x| row(x, may_undo(&x.0), freed.contains(&x.0.id)))
        .collect();
    let converter = if me.is_admin() {
        Some(crate::optimise::converter(&state).await?)
    } else {
        None
    };
    let retried = q
        .as_deref()
        .is_some_and(|q| q.split('&').any(|p| p == "copies"));
    let main = crate::ui::admin::jobs(&JobsPage {
        notice: crate::serve::worker_notice(&state, &me),
        converter,
        retried,
        admin: me.is_admin(),
        now_running: &now_running,
        journal: &journal,
        who,
        more: !all && ops.len() >= JOBS_PAGE,
        done,
    });
    let html = crate::admin::settings_page(
        &state,
        &me,
        crate::ui::settings::Here::Jobs,
        maud::html! {},
        main,
    )
    .await?;
    Ok(Html(html).into_response())
}

/// `POST /jobs/<id>/<action>`: pause, resume, cancel, undo, or run a
/// waiting conversion now.
pub async fn job_action(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    UrlPath((id, action)): UrlPath<(i64, String)>,
) -> Result<Response, Failure> {
    let op = if id < 0 {
        // One of the worker's own changes: undo only, by the admin.
        if !me.is_admin() || action != "undo" {
            return Err(Failure::NotFound);
        }
        let (kind, title) = state
            .query(move |c| Ok(c.worker_op_kind(id)?))
            .await?
            .ok_or(Failure::NotFound)?;
        Op {
            id,
            account: None,
            by: "the worker".into(),
            kind,
            payload: String::new(),
            title,
            control: String::new(),
            created: 0,
        }
    } else {
        state
            .accounts(move |a| Ok(a.op(id)?))
            .await?
            .ok_or(Failure::NotFound)?
    };
    if id > 0 && op.account != Some(me.id) && !me.is_admin() {
        return Err(Failure::NotFound);
    }
    match action.as_str() {
        "pause" | "resume" | "cancel" | "now" => {
            if action == "now" && op.kind != "convert" {
                return Err(Failure::NotFound);
            }
            let control = match action.as_str() {
                "pause" => "pause",
                "cancel" => "cancel",
                // A conversion waiting for the night window runs at once.
                "now" => "now",
                _ => "",
            }
            .to_owned();
            state
                .accounts(move |a| Ok(a.set_control(id, &control)?))
                .await?;
            Ok(see_other("/jobs"))
        }
        "undo" => {
            if !organise::undoable(&op.kind) {
                return Err(Failure::NotFound);
            }
            // The admin undoes anything; a user, their own changes; a
            // guest, nothing.
            if !me.is_admin() && (me.role < Role::User || !op_in_own_folder(&op, &me)) {
                return Err(refuse(&me));
            }
            let (undo, _) = queue(
                &state,
                &me,
                "undo",
                json!({ "op": id }),
                format!("Undo: {}", op.title),
            )
            .await?;
            Ok(back_to("/jobs", undo))
        }
        _ => Err(Failure::NotFound),
    }
}

/// A reader may undo its own changes: they were in its own folder.
fn op_in_own_folder(op: &Op, me: &Viewer) -> bool {
    op.account == Some(me.id)
}

/// `GET /jobs/events`: the jobs' state as server-sent events, one JSON
/// event per change that moved, every half second while the page is open.
pub async fn job_events(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    let (tx, rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(4);
    tokio::spawn(async move {
        let mut last: HashMap<i64, String> = HashMap::new();
        // An hour at most; the browser reconnects.
        for _ in 0..7200 {
            if let Ok(ops) = visible_ops(&state, &me, JOBS_PAGE).await {
                // The first look only learns where things stand: the page
                // already shows it.
                let first = last.is_empty();
                for (o, s) in ops {
                    let Some(s) = s else { continue };
                    let event = json!({ "id": o.id, "state": s.state, "done": s.done, "total": s.total, "message": s.message }).to_string();
                    if last.get(&o.id) == Some(&event) {
                        continue;
                    }
                    if !first
                        && tx
                            .send(bytes::Bytes::from(format!("data: {event}\n\n")))
                            .await
                            .is_err()
                    {
                        return;
                    }
                    last.insert(o.id, event);
                }
            }
            if tx.send(bytes::Bytes::from_static(b": \n\n")).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
    Ok((
        [
            (CONTENT_TYPE, "text/event-stream"),
            (CACHE_CONTROL, "no-store"),
        ],
        axum::body::Body::new(Stream(rx)),
    )
        .into_response())
}

/// A response body fed from a channel.
struct Stream(tokio::sync::mpsc::Receiver<bytes::Bytes>);

impl http_body::Body for Stream {
    type Data = bytes::Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        self.0
            .poll_recv(cx)
            .map(|b| b.map(|b| Ok(http_body::Frame::data(b))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cosplay_variant_reads_its_name() {
        let d = crate::catalog::StoredDetails {
            // What the scan made of the name: the photographer as author.
            authors: vec!["Lumen Studio".into()],
            ..Default::default()
        };
        let mut v = form_values(&d);
        cosplay_values(
            &mut v,
            "[Lumen Studio] Mirelle - Starfall Bunny - Bonus",
            "cosplay/Mirelle/Starfall Bunny",
            &[],
        );
        assert_eq!(v["authors"], "Mirelle");
        assert_eq!(v["publishers"], "Lumen Studio");
        assert_eq!(v["title"], "Bonus");
        // No cosplayer in the name: the folder's.
        let mut v = form_values(&d);
        cosplay_values(
            &mut v,
            "Starfall Bunny",
            "cosplay/Mirelle/Starfall Bunny",
            &[],
        );
        assert_eq!(
            (v["authors"].as_str(), v["publishers"].as_str()),
            ("Mirelle", "")
        );
        // What was edited stays.
        let edited = crate::catalog::StoredDetails {
            authors: vec!["Solene".into(), "Mirelle".into()],
            title: String::new(),
            ..Default::default()
        };
        let mut v = form_values(&edited);
        cosplay_values(
            &mut v,
            "[Lumen Studio] Mirelle - Starfall Bunny - Bonus",
            "cosplay/Mirelle/Starfall Bunny",
            &[
                ("authors".into(), "[]".into()),
                ("title".into(), "\"\"".into()),
            ],
        );
        assert_eq!(
            (v["authors"].as_str(), v["title"].as_str()),
            ("Solene, Mirelle", "")
        );
    }

    /// The libraries' owners: tamsin (id 2) has `~tamsin/sketchbooks`,
    /// mirelle (1) `~mirelle`; `~bram/notes` is bram's (3).
    fn viewer(id: i64, name: &str, role: Role) -> Viewer {
        let owners = [
            ("manga", None),
            ("~mirelle", Some(1)),
            ("~tamsin/sketchbooks", Some(2)),
            ("~bram/notes", Some(3)),
            // Named for an account removed since: no one's.
            ("~ines/old", Some(0)),
        ]
        .into_iter()
        .map(|(f, o)| (f.to_owned(), o))
        .collect();
        Viewer {
            id,
            name: name.into(),
            role,
            session: None,
            owners: std::sync::Arc::new(owners),
            theme: Default::default(),
            follow: false,
            update: None,
        }
    }

    #[test]
    fn shared_is_the_admins_private_its_owners() {
        let admin = viewer(1, "mirelle", Role::Admin);
        let user = viewer(2, "tamsin", Role::User);
        let guest = viewer(3, "bram", Role::Guest);
        // Shared libraries: the admin alone.
        assert!(may_organise(&admin, "manga"));
        assert!(!may_organise(&user, "manga"));
        assert!(!may_organise(&guest, "manga"));
        // A private one: its owner, if a user or the admin.
        assert!(may_organise(&user, "~tamsin/sketchbooks"));
        assert!(may_organise(&admin, "~mirelle"));
        assert!(!may_organise(&admin, "~tamsin/sketchbooks"));
        assert!(!may_organise(&user, "~bram/notes"));
        assert!(!may_organise(&guest, "~bram/notes"));
        assert!(user.sees("~tamsin/sketchbooks/Starfall"));
        assert!(!admin.sees("~tamsin/sketchbooks/Starfall"));
        // By id, not by name: a new account named as an old one gets
        // nothing of its libraries, nor does one with no row yet.
        let ines = viewer(4, "ines", Role::User);
        assert!(!may_organise(&ines, "~ines/old") && !ines.sees("~ines/old/Starfall"));
        assert!(!may_organise(&ines, "~ines/new") && !ines.sees("~ines/new/Starfall"));
        assert!(ines.sees("manga/Starfall") && ines.sees("Starfall"));
    }

    #[test]
    fn the_admin_deletes_what_removed_accounts_left() {
        let admin = viewer(1, "mirelle", Role::Admin);
        let user = viewer(2, "tamsin", Role::User);
        // bram (3) removed: mirelle and tamsin are left.
        let living = [1, 2];
        assert!(of_the_removed(&admin, &living, "~bram/notes/Starfall"));
        assert!(of_the_removed(&admin, &living, "~ines/old/Starfall"));
        // Shared, the admin's own, a living account's: not.
        assert!(!of_the_removed(&admin, &living, "manga/Starfall"));
        assert!(!of_the_removed(&admin, &living, "~mirelle/Starfall"));
        assert!(!of_the_removed(
            &admin,
            &living,
            "~tamsin/sketchbooks/Starfall"
        ));
        // Only the admin.
        assert!(!of_the_removed(&user, &living, "~bram/notes/Starfall"));
    }
}
