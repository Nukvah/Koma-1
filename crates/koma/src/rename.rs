//! The naming pages (docs/prototype/design: rename, fixup): a series' or a library's
//! rename plan as a dry run, applied as one journaled change, and the
//! fix-up queue of what cannot be named safely. See [`crate::naming`].

use std::collections::HashSet;

use axum::Extension;
use axum::extract::{RawQuery, State};
use axum::response::{Html, IntoResponse, Response};
use serde_json::json;

use crate::auth::{Viewer, field, form, see_other};
use crate::curate::{
    all_ids, back_to, libraries, list_names, may_organise, query_all, query_ids, queue, refuse,
};
use crate::libraries::{Kind as LibraryKind, Library, library_of};
use crate::naming::{self, Row, Status};
use crate::serve::{AppState, Failure};

/// What a plan is of: one series, several (picked on a library page), or
/// one library.
#[derive(Clone)]
enum Scope {
    Series(i64),
    Many(Vec<i64>),
    Library(String),
}

impl Scope {
    fn from(get: &dyn Fn(&str) -> Vec<String>) -> Option<Self> {
        let mut ids: Vec<i64> = get("s").iter().filter_map(|s| s.parse().ok()).collect();
        ids.dedup();
        match ids.len() {
            0 => get("l").into_iter().next().map(Scope::Library),
            1 => Some(Scope::Series(ids[0])),
            _ => Some(Scope::Many(ids)),
        }
    }

    fn query(&self) -> String {
        match self {
            Scope::Series(s) => format!("s={s}"),
            Scope::Many(ids) => ids
                .iter()
                .map(|s| format!("s={s}"))
                .collect::<Vec<_>>()
                .join("&"),
            Scope::Library(l) => format!("l={}", crate::libraries::encode_path_part(l)),
        }
    }

    /// Whether a row of series `id` is in it.
    fn holds(&self, id: i64) -> bool {
        match self {
            Scope::Series(s) => *s == id,
            Scope::Many(ids) => ids.contains(&id),
            Scope::Library(_) => true,
        }
    }
}

/// Names kept as they are: by the worker (a tidy undone) and by those who organise.
async fn kept(state: &AppState) -> Result<HashSet<String>, Failure> {
    let mut kept: HashSet<String> = state
        .accounts(|a| Ok(a.kept_names()?))
        .await?
        .into_iter()
        .collect();
    kept.extend(state.query(|c| Ok(c.kept_names()?)).await?);
    Ok(kept)
}

/// A plan: its title, whether it is a cosplay library's tidy, the rows,
/// and where it goes back to.
struct Plan {
    title: String,
    back: String,
    /// What `back` is called.
    back_name: String,
    /// The library's name.
    library_name: String,
    cosplay: bool,
    rows: Vec<Row>,
}

async fn plan(state: &AppState, me: &Viewer, scope: Scope) -> Result<Plan, Failure> {
    let kept = kept(state).await?;
    let viewer = me.clone();
    state
        .query(move |c| {
            let libraries = libraries(c, &viewer)?;
            let (folder, title, back, back_name) = match &scope {
                Scope::Series(id) => {
                    let s = c
                        .series_by_id(*id)?
                        .filter(|s| viewer.sees(&s.path))
                        .ok_or(Failure::NotFound)?;
                    (
                        library_of(&s.path).to_owned(),
                        s.name.clone(),
                        format!("/s/{id}"),
                        s.name.clone(),
                    )
                }
                Scope::Many(ids) => {
                    let mut folder = None;
                    for id in ids {
                        let s = c
                            .series_by_id(*id)?
                            .filter(|s| viewer.sees(&s.path))
                            .ok_or(Failure::NotFound)?;
                        let l = library_of(&s.path).to_owned();
                        if folder.as_ref().is_some_and(|f| f != &l) {
                            return Err(Failure::NotFound);
                        }
                        folder = Some(l);
                    }
                    let folder = folder.ok_or(Failure::NotFound)?;
                    let lib = libraries
                        .iter()
                        .find(|x| x.folder == folder)
                        .ok_or(Failure::NotFound)?;
                    (
                        folder,
                        crate::html::plural(
                            ids.len() as i64,
                            lib.kind.words().series.0,
                            lib.kind.words().series.1,
                        ),
                        format!("{}?select", lib.url()),
                        lib.name.clone(),
                    )
                }
                Scope::Library(l) => {
                    let lib = libraries
                        .iter()
                        .find(|x| &x.folder == l)
                        .ok_or(Failure::NotFound)?;
                    (
                        l.clone(),
                        format!("all of {}", lib.name),
                        lib.url(),
                        lib.name.clone(),
                    )
                }
            };
            if !may_organise(&viewer, &folder) {
                return Err(refuse(&viewer));
            }
            let lib = libraries.iter().find(|l| l.folder == folder);
            // A cosplay library: the tidy, by the folder its sets are in.
            let top = folder.split('/').next().unwrap_or_default().to_owned();
            let cosplay = lib.is_some_and(|l| l.kind == LibraryKind::Cosplay)
                || naming::cosplay_libraries(c)?.contains(&top);
            // Books keep their own names: no naming standard for them.
            let books = lib.is_some_and(|l| l.kind == LibraryKind::Books);
            let rows = if books {
                Vec::new()
            } else if cosplay {
                naming::tidy_rows(c, &top, &kept)?
                    .into_iter()
                    .filter(|r| scope.holds(r.series))
                    .collect()
            } else {
                match &scope {
                    Scope::Series(id) => {
                        let mut rows = naming::series_rows(c, *id, &kept)?;
                        naming::mark_clashes(&mut rows, c);
                        rows
                    }
                    Scope::Many(ids) => {
                        let mut rows = Vec::new();
                        for id in ids {
                            rows.extend(naming::series_rows(c, *id, &kept)?);
                        }
                        naming::mark_clashes(&mut rows, c);
                        rows
                    }
                    Scope::Library(l) => naming::library_rows(c, l, &kept)?,
                }
            };
            let library_name = lib.map_or(folder.clone(), |l| l.name.clone());
            Ok(Plan {
                title,
                back,
                back_name,
                library_name,
                cosplay,
                rows,
            })
        })
        .await
}

/// `GET /naming?s=<series>` or `?l=<library>`: the rename plan.
pub async fn naming_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    use crate::ui::organise::{NameRow, NamingPage, naming_page};
    let get = |k: &str| query_all(q.as_deref(), k);
    let scope = Scope::from(&get).ok_or(Failure::NotFound)?;
    let p = plan(&state, &me, scope.clone()).await?;
    fn row(r: &Row) -> NameRow<'_> {
        NameRow {
            book: r.book,
            from: &r.from,
            to: &r.to,
            fixup: match &r.status {
                Status::Fixup(why) => Some(why.as_str()),
                _ => None,
            },
        }
    }
    let renames: Vec<NameRow> = p
        .rows
        .iter()
        .filter(|r| r.status == Status::Rename)
        .map(row)
        .collect();
    let same: Vec<NameRow> = p
        .rows
        .iter()
        .filter(|r| r.status == Status::Same)
        .map(row)
        .collect();
    let fixups: Vec<NameRow> = p
        .rows
        .iter()
        .filter(|r| matches!(r.status, Status::Fixup(_)))
        .map(row)
        .collect();
    let widest = p
        .rows
        .iter()
        .filter_map(|r| r.parts.number)
        .fold(None, |m: Option<f64>, n| Some(m.map_or(n, |m| m.max(n))))
        .map(|n| {
            let n = n.trunc() as i64;
            let digits = n.to_string().len();
            format!(
                "{n}, so {}",
                match digits {
                    1 => "one digit".to_owned(),
                    2 => "two digits".to_owned(),
                    3 => "three digits".to_owned(),
                    d => format!("{d} digits"),
                }
            )
        });
    let sub = format!(
        "{} · {}",
        p.library_name,
        crate::html::plural(p.rows.len() as i64, "book", "books")
    );
    let scope_q = scope.query();
    let page = naming_page(&NamingPage {
        theme: me.theme,
        follow: me.follow,
        back: (&p.back, &p.back_name),
        name: p.title.trim_start_matches("all of "),
        sub: &sub,
        scope: &scope_q,
        cosplay: p.cosplay,
        renames: &renames,
        same: &same,
        fixups: &fixups,
        widest,
    });
    Ok(Html(page.into_string()).into_response())
}

/// `POST /naming`: renames the books ticked (`b`) of the plan of `s` or `l`.
pub async fn naming_apply(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let get = |k: &str| crate::curate::all(&f, k);
    let scope = Scope::from(&get).ok_or(Failure::NotFound)?;
    let ticked: HashSet<i64> = all_ids(&f, "b").into_iter().collect();
    let p = plan(&state, &me, scope).await?;
    if p.cosplay {
        return Ok(see_other(&p.back));
    }
    let chosen: Vec<&Row> = p
        .rows
        .iter()
        .filter(|r| r.status == Status::Rename && ticked.contains(&r.book))
        .collect();
    if chosen.is_empty() {
        return Ok(see_other(&p.back));
    }
    let books: Vec<serde_json::Value> = chosen
        .iter()
        .map(|r| json!({ "id": r.book, "to": r.to.rsplit('/').next().unwrap_or(&r.to) }))
        .collect();
    let title = format!(
        "Rename {} of {} to the naming standard",
        crate::html::plural(chosen.len() as i64, "book", "books"),
        p.title.trim_start_matches("all of ")
    );
    let (op, _) = queue(&state, &me, "rename", json!({ "books": books }), title).await?;
    Ok(back_to(&p.back, op))
}

/// A file of the fix-up queue as its card shows it.
fn fix_card(
    r: &Row,
    names: &std::collections::HashMap<String, String>,
) -> crate::ui::organise::FixCard {
    use crate::ui::organise::{FixCard, Why};
    let Status::Fixup(reason) = &r.status else {
        unreachable!("only fix-ups are carded")
    };
    let why = Why::of(reason);
    let file = r.from.rsplit('/').next().unwrap_or(&r.from);
    let folder = r.from.rsplit_once('/').map_or("", |(d, _)| d);
    let place = {
        let lib = library_of(&r.from);
        let lib_name = names.get(lib).cloned().unwrap_or_else(|| lib.to_owned());
        let rest = folder
            .strip_prefix(lib)
            .unwrap_or(folder)
            .trim_start_matches('/');
        if rest.is_empty() {
            lib_name
        } else {
            format!("{lib_name} / {}", rest.replace('/', " / "))
        }
    };
    let (fields, will_be) = if r.cosplay {
        let stem = if r.photos {
            file
        } else {
            file.rsplit_once('.').map_or(file, |(s, _)| s)
        };
        let n = crate::names::cosplay_name(stem);
        let who = if n.cosplayer.is_empty() {
            "__".to_owned()
        } else {
            n.cosplayer.clone()
        };
        let set = if n.set.is_empty() {
            "__".to_owned()
        } else {
            n.set.clone()
        };
        (
            vec![
                ("cosplayer", "Cosplayer", n.cosplayer),
                ("set", "Set", n.set),
                ("variant", "Variant", n.variant),
                ("circle", "Circle", n.circle),
            ],
            format!("{who} / {set} / {file}"),
        )
    } else {
        let p = &r.parts;
        let kind = match p.kind {
            Some(crate::names::Kind::Chapter) => "chapter",
            Some(crate::names::Kind::Volume) => "volume",
            None => "",
        };
        // The name it would get, the number shown missing as `__`.
        const MISSING: f64 = 987_654_321.0;
        let ext = if r.photos {
            String::new()
        } else {
            file.rsplit_once('.')
                .map_or(String::new(), |(_, e)| format!(".{}", e.to_lowercase()))
        };
        let will_be = match why {
            Why::SameName => format!(
                "{}  (2){ext}",
                r.to.rsplit('/')
                    .next()
                    .unwrap_or(&r.to)
                    .trim_end_matches(&ext)
            ),
            _ => {
                let mut parts = p.clone();
                if parts.number.is_none() {
                    parts.number = Some(MISSING);
                }
                if parts.series.is_empty() {
                    parts.series = "__".into();
                }
                let name = naming::build(&parts, naming::Widths::default());
                format!("{}{ext}", name.replace("987654321", "__"))
            }
        };
        (
            vec![
                ("series", "Series", p.series.clone()),
                (
                    "number",
                    "Number",
                    p.number.map(|n| n.to_string()).unwrap_or_default(),
                ),
                ("kind", "Kind", kind.to_owned()),
                ("author", "Author", p.author.clone().unwrap_or_default()),
                ("circle", "Circle", p.circle.clone().unwrap_or_default()),
            ],
            will_be.replace("  (2)", " (2)"),
        )
    };
    FixCard {
        book: r.book,
        path: r.from.clone(),
        place,
        reason: reason.clone(),
        why,
        cosplay: r.cosplay,
        fields,
        will_be,
    }
}

/// `GET /fixup` (`?b=`, `?s=` or `?l=` to narrow it, `why=` to filter):
/// what cannot be named safely, in every library the viewer organises.
pub async fn fixup_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    use crate::ui::organise::{FixupPage, Why, fixup_page};
    let only: HashSet<i64> = query_ids(q.as_deref(), "b").into_iter().collect();
    let get = |k: &str| query_all(q.as_deref(), k);
    let scope = Scope::from(&get);
    let want = get("why")
        .into_iter()
        .next()
        .and_then(|w| Why::ALL.into_iter().find(|x| x.key() == w));
    let done = get("done")
        .into_iter()
        .next()
        .and_then(|d| d.parse::<i64>().ok());
    let kept = kept(&state).await?;
    let viewer = me.clone();
    let scope2 = scope.clone();
    let (libraries, rows, series_name) = state
        .query(move |c| {
            let scope = scope2;
            let libraries = libraries(c, &viewer)?;
            let cosplay = naming::cosplay_libraries(c)?;
            let mut rows = Vec::new();
            let mut seen_cosplay = HashSet::new();
            for l in libraries
                .iter()
                .filter(|l| may_organise(&viewer, &l.folder))
            {
                if let Some(Scope::Library(want)) = &scope
                    && want != &l.folder
                {
                    continue;
                }
                let top = l.folder.split('/').next().unwrap_or_default().to_owned();
                if l.kind == LibraryKind::Books {
                    continue;
                }
                if l.kind == LibraryKind::Cosplay || cosplay.contains(&top) {
                    if seen_cosplay.insert(top.clone()) {
                        rows.extend(naming::tidy_rows(c, &top, &kept)?);
                    }
                } else {
                    rows.extend(naming::library_rows(c, &l.folder, &kept)?);
                }
            }
            // A cosplay library folder whose sets are not in a library of
            // their own yet (straight in the folder).
            for top in cosplay {
                if may_organise(&viewer, &top)
                    && viewer.sees(&format!("{top}/x"))
                    && seen_cosplay.insert(top.clone())
                {
                    rows.extend(naming::tidy_rows(c, &top, &kept)?);
                }
            }
            rows.retain(|r| matches!(r.status, Status::Fixup(_)));
            let mut series_name = None;
            match &scope {
                Some(Scope::Series(s)) => {
                    rows.retain(|r| r.series == *s);
                    series_name = c.series_by_id(*s)?.map(|s| s.name);
                }
                Some(Scope::Many(ids)) => {
                    rows.retain(|r| ids.contains(&r.series));
                    series_name = Some(format!("{} picked", ids.len()));
                }
                _ => {}
            }
            if !only.is_empty() {
                rows.retain(|r| only.contains(&r.book));
            }
            Ok((libraries, rows, series_name))
        })
        .await?;
    let names: std::collections::HashMap<String, String> = libraries
        .iter()
        .map(|l| (l.folder.clone(), l.name.clone()))
        .collect();
    let cards: Vec<_> = rows.iter().map(|r| fix_card(r, &names)).collect();
    let counts: Vec<(Why, usize)> = Why::ALL
        .into_iter()
        .map(|w| (w, cards.iter().filter(|c| c.why == w).count()))
        .collect();
    let shown: Vec<_> = cards
        .into_iter()
        .filter(|c| want.is_none_or(|w| c.why == w))
        .collect();
    let (back, back_name, naming) = match &scope {
        Some(Scope::Series(s)) => (
            format!("/s/{s}"),
            series_name.unwrap_or_else(|| "Series".into()),
            Some(format!("/naming?s={s}")),
        ),
        Some(Scope::Many(ids)) => (
            "/".into(),
            series_name.unwrap_or_else(|| "Library".into()),
            Some(format!("/naming?{}", Scope::Many(ids.clone()).query())),
        ),
        Some(Scope::Library(l)) => {
            let lib = libraries.iter().find(|x| &x.folder == l);
            (
                lib.map_or("/".into(), Library::url),
                lib.map_or("Library".into(), |x| x.name.clone()),
                Some(format!("/naming?{}", Scope::Library(l.clone()).query())),
            )
        }
        None => ("/".into(), "Library".into(), None),
    };
    let note = match done {
        Some(op) => crate::curate::outcome(&state, &me, op).await,
        None => None,
    };
    let scope_q = scope.as_ref().map(Scope::query).unwrap_or_default();
    let page = fixup_page(&FixupPage {
        theme: me.theme,
        follow: me.follow,
        back: (&back, &back_name),
        cards: &shown,
        counts: &counts,
        why: want,
        scope: &scope_q,
        naming: naming.as_deref(),
        note,
    });
    Ok(Html(page.into_string()).into_response())
}

/// `POST /fixup`: one file: `keep` its name, or `rename` it from the
/// fields (manga: kind, number, author, circle, kept as its details too;
/// cosplay: cosplayer, set, variant, circle, which the tidy then places).
pub async fn fixup_apply(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let book = field(&f, "b")
        .parse::<i64>()
        .map_err(|_| Failure::NotFound)?;
    let viewer = me.clone();
    let (path, series, photos, name) = state
        .query(move |c| {
            let b = c.book(book)?.ok_or(Failure::NotFound)?;
            let s = c.series_by_id(b.series_id)?.ok_or(Failure::NotFound)?;
            if !viewer.sees(&s.path) {
                return Err(Failure::NotFound);
            }
            if !may_organise(&viewer, library_of(&s.path))
                && !may_organise(&viewer, b.path.split('/').next().unwrap_or_default())
            {
                return Err(refuse(&viewer));
            }
            Ok((b.path, s, b.photos, b.name))
        })
        .await?;
    if field(&f, "action") == "keep" {
        let (id, p) = (me.id, path.clone());
        state.accounts(move |a| Ok(a.keep_name(id, &p)?)).await?;
        return Ok(see_other("/fixup"));
    }
    let file = path.rsplit('/').next().unwrap_or(&path).to_owned();
    let ext = if photos {
        None
    } else {
        file.rsplit_once('.').map(|(_, e)| e.to_lowercase())
    };
    let text = |k: &str| {
        field(&f, k)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let stem = if field(&f, "kind_of") == "cosplay" {
        let (who, set, variant, circle) = (
            text("cosplayer"),
            text("set"),
            text("variant"),
            text("circle"),
        );
        if who.is_empty() || set.is_empty() {
            return Err(Failure::Forbidden("A cosplayer and a set, please.".into()));
        }
        let mut s = String::new();
        if !circle.is_empty() {
            s.push_str(&format!("[{circle}] "));
        }
        s.push_str(&format!("{who} - {set}"));
        if !variant.is_empty() {
            s.push_str(&format!(" - {variant}"));
        }
        s
    } else {
        let kind = match field(&f, "kind") {
            "chapter" => Some(crate::names::Kind::Chapter),
            "volume" => Some(crate::names::Kind::Volume),
            _ => None,
        };
        let number = field(&f, "number")
            .replace(',', ".")
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0);
        let (author, circle) = (text("author"), text("circle"));
        // The details first, so the name and the catalogue agree.
        let mut set = serde_json::Map::new();
        set.insert(
            "number".into(),
            number.map_or(serde_json::Value::Null, |n| json!(n)),
        );
        set.insert(
            "kind".into(),
            kind.map_or(serde_json::Value::Null, |k| json!(k.as_str())),
        );
        if !author.is_empty() {
            set.insert("authors".into(), json!([author]));
        }
        if !circle.is_empty() {
            set.insert("publishers".into(), json!([circle]));
        }
        queue(
            &state,
            &me,
            "details",
            json!({ "books": [book], "set": set }),
            format!("Details of {name}"),
        )
        .await?;
        let sid = series.id;
        let kept = kept(&state).await?;
        let widths = state
            .query(move |c| {
                let rows = naming::series_rows(c, sid, &kept)?;
                Ok(naming::Widths::of(
                    rows.iter()
                        .filter_map(|r| Some((r.parts.kind, r.parts.number?))),
                ))
            })
            .await?;
        let parts = naming::Parts {
            event: naming::event_of(&name),
            circle: (!circle.is_empty()).then_some(circle),
            author: (!author.is_empty()).then_some(author),
            series: series.name.clone(),
            kind,
            number,
            language: naming::language_of(&name),
        };
        naming::build(&parts, widths)
    };
    let to = match ext {
        Some(e) => format!("{stem}.{e}"),
        None => stem,
    };
    if !crate::organise::safe_name(&to) {
        return Err(Failure::Forbidden(format!("“{to}” can't be a file name.")));
    }
    let title = format!("Rename {}", list_names(&[file.as_str()]));
    let (op, _) = queue(
        &state,
        &me,
        "rename",
        json!({ "books": [{ "id": book, "to": to }] }),
        title,
    )
    .await?;
    Ok(back_to("/fixup", op))
}
