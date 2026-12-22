//! Organising the library: the changes the admin and users make (moving, merging,
//! renaming, the trash, details), planned, carried out by the worker, and
//! undone from the journal.
//!
//! `koma serve` checks who may make a change, shows its plan (a dry run:
//! [`plan`]) and queues it in accounts.db. The worker takes each change in
//! order ([`run`]), carries it out a step at a time, appending one journal
//! line per book or folder it touched ([`crate::journal`]), and records its progress
//! in the catalogue; between steps it looks whether the change was paused
//! or cancelled. A change cut short by a stop or a crash is taken up again
//! where it was: every step checks whether it is already done.
//!
//! Since M9 wave 2d a change touches rows only: a book's bytes are in the
//! blob store, and its name and folder are the catalogue's. A delete gives
//! the book a path under `.koma-trash/<change>/…`, where it stays until
//! the trash's keep time. Undo replays a change's journal backwards, and
//! only if every book is still as the change left it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::accounts::{Accounts, Op};
use crate::catalog::Catalog;
use crate::journal::{Entry, TrashItem, rebase};
use crate::log;

/// Where the trash's books are, as paths in the catalogue.
pub const TRASH: &str = ".koma-trash";

/// Kinds of change.
pub const KINDS: [&str; 19] = [
    "move",
    "cosplayer",
    "series",
    "merge",
    "trash",
    "restore",
    "erase",
    "empty",
    "details",
    "undo",
    "rename",
    "tidy",
    "upload",
    "import",
    "takeout",
    "library",
    "drop",
    "convert",
    "free-kept",
];

/// Changes that can be undone.
pub fn undoable(kind: &str) -> bool {
    matches!(
        kind,
        "move"
            | "cosplayer"
            | "series"
            | "merge"
            | "trash"
            | "restore"
            | "details"
            | "rename"
            | "tidy"
            | "upload"
            | "import"
            | "takeout"
            | "drop"
            | "convert"
    )
}

/// One step of a plan: a file or folder moved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub book: Option<i64>,
    /// A whole series folder (`folder`), or the book's series.
    pub series: Option<i64>,
    pub from: String,
    pub to: String,
    /// A photo folder (a book that is a folder).
    pub photos: bool,
    /// The step moves a series folder.
    pub folder: bool,
    /// The name was taken: `to` has a “(2)” added.
    pub clash: bool,
    /// Left out, as asked.
    pub skip: bool,
}

/// What a change will do, before it does it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// A series folder left empty, removed at the end (a merge).
    pub remove_after: Option<String>,
}

/// A name for a folder or file Koma-1 makes: not empty, no `/`, not hidden,
/// no control characters, at most 200 bytes.
pub fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && !s.starts_with('.')
        && !s.contains('/')
        && !s.contains('\\')
        && !s.chars().any(char::is_control)
        && s.trim() == s
}

/// A path relative to the library, made of safe names (one may be the
/// owner's `~name`).
pub fn safe_path(s: &str) -> bool {
    s.split('/')
        .all(|p| safe_name(p) || (p.starts_with('~') && safe_name(&p[1..])))
        && !s.is_empty()
}

fn join(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/")
}

/// `dir/Name v09.cbz` → `dir/Name v09 (2).cbz`; a folder `dir/Name` →
/// `dir/Name (2)`.
pub fn numbered(path: &str, n: u32, folder: bool) -> String {
    let (dir, file) = path.rsplit_once('/').map_or(("", path), |(d, f)| (d, f));
    let file = match file.rsplit_once('.') {
        Some((stem, ext)) if !folder && !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{file} ({n})"),
    };
    join(&[dir, &file])
}

/// Whether `rel` is taken in the library: by a book, a series, or as the
/// folder of some (the trash's included). The catalogue alone says (M9,
/// wave 2d): no file is moved or looked at.
fn exists(c: &Catalog, rel: &str) -> bool {
    c.path_taken(rel).unwrap_or(true)
}

/// `to`, or a numbered one if it is taken in the catalogue or by an earlier step.
fn free(c: &Catalog, to: &str, folder: bool, taken: &[String]) -> (String, bool) {
    let busy = |p: &str| exists(c, p) || taken.iter().any(|t| t == p);
    if !busy(to) {
        return (to.to_owned(), false);
    }
    (2..1000)
        .map(|n| numbered(to, n, folder))
        .find(|p| !busy(p))
        .map_or((to.to_owned(), true), |p| (p, true))
}

/// Where a move goes: an existing series' folder, or a new one.
fn target(c: &Catalog, to: &Value) -> Result<String, String> {
    if let Some(id) = to.get("series").and_then(Value::as_i64) {
        let s = c
            .series_by_id(id)
            .map_err(|e| e.to_string())?
            .ok_or("that series is gone")?;
        if s.path.starts_with('\0') || s.path.is_empty() {
            return Err(format!(
                "{} is loose books in the library's root, not a folder: move them into a series first",
                s.name
            ));
        }
        return Ok(s.path);
    }
    let text = |k: &str| {
        to.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let (library, collection, name) = (text("library"), text("collection"), text("name"));
    if !safe_name(&name) {
        return Err("a series name, please: no “/”, not starting with “.”".into());
    }
    for part in [&library, &collection] {
        if !part.is_empty() && !safe_path(part) {
            return Err(format!("not a folder name: {part}"));
        }
    }
    Ok(join(&[&library, &collection, &name]))
}

fn ids(v: &Value, key: &str) -> Vec<i64> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

/// The plan of a `move`, `series` or `merge` change: every book or folder
/// it moves, with clashes numbered. Read-only: the catalogue is only looked
/// at.
pub fn plan(c: &Catalog, kind: &str, p: &Value) -> Result<Plan, String> {
    let err = |e: crate::catalog::Error| e.to_string();
    let skip = ids(p, "skip");
    let mut out = Plan::default();
    let mut taken: Vec<String> = Vec::new();
    let add_book =
        |out: &mut Plan, id: i64, folder: &str, taken: &mut Vec<String>| -> Result<(), String> {
            let book = c.book(id).map_err(err)?.ok_or("a book is gone")?;
            let file = book.path.rsplit('/').next().unwrap_or(&book.path);
            let to = join(&[folder, file]);
            if to == book.path {
                return Ok(());
            }
            let (to, clash) = free(c, &to, book.photos, taken);
            taken.push(to.clone());
            out.steps.push(Step {
                book: Some(id),
                series: Some(book.series_id),
                from: book.path,
                to,
                photos: book.photos,
                folder: false,
                clash,
                skip: skip.contains(&id),
            });
            Ok(())
        };
    match kind {
        // New names in the same folders (the naming standard).
        "rename" => {
            let list = p
                .get("books")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for item in list {
                let id = item.get("id").and_then(Value::as_i64).unwrap_or(0);
                let name = item.get("to").and_then(Value::as_str).unwrap_or_default();
                if !safe_name(name) {
                    return Err(format!("not a file name: {name}"));
                }
                let book = c.book(id).map_err(err)?.ok_or("a book is gone")?;
                let folder = crate::scan::folder_of_path(&book.path);
                let to = join(&[folder, name]);
                if to == book.path {
                    continue;
                }
                let (to, clash) = free(c, &to, book.photos, &taken);
                taken.push(to.clone());
                out.steps.push(Step {
                    book: Some(id),
                    series: Some(book.series_id),
                    from: book.path,
                    to,
                    photos: book.photos,
                    folder: false,
                    clash,
                    skip: false,
                });
            }
        }
        "move" => {
            let folder = target(c, p.get("to").unwrap_or(&Value::Null))?;
            for id in ids(p, "books") {
                add_book(&mut out, id, &folder, &mut taken)?;
            }
        }
        "merge" => {
            let from = c
                .series_by_id(p.get("from").and_then(Value::as_i64).unwrap_or(0))
                .map_err(err)?
                .ok_or("that series is gone")?;
            let into = p.get("into").and_then(Value::as_i64).unwrap_or(0);
            if into == from.id {
                return Err("a series can't be merged into itself".into());
            }
            let folder = target(c, &json!({ "series": into }))?;
            for b in c.books(from.id).map_err(err)? {
                add_book(&mut out, b.id, &folder, &mut taken)?;
            }
            if !from.path.starts_with('\0') {
                out.remove_after = Some(from.path);
            }
        }
        "cosplayer" => cosplayer_steps(c, p, &mut out, &mut taken)?,
        // One series folder, or several (`many`: each with where it goes).
        "series" => {
            let list = match p.get("many").and_then(Value::as_array) {
                Some(many) => many.clone(),
                None => vec![p.clone()],
            };
            let all = c.series().map_err(err)?;
            let cosplay = crate::naming::cosplay_libraries(c).map_err(err)?;
            for item in &list {
                if let Some(step) = series_step(c, &all, item, &mut taken)? {
                    let library = crate::libraries::library_of(&step.to);
                    if cosplay.iter().any(|l| l == library) {
                        cosplay_set_steps(c, &step, &mut out, &mut taken)?;
                    } else {
                        out.steps.push(step);
                    }
                }
            }
        }
        _ => return Err(format!("no plan for {kind}")),
    }
    Ok(out)
}

/// What a cosplayer's rename (or merge) asks: the library's folder, the
/// cosplayer's folder there, and the name it gets.
fn cosplayer_ask(p: &Value) -> Result<(String, String, String), String> {
    let text = |k: &str| {
        p.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let (library, from, to) = (text("library"), text("from"), text("to"));
    if !safe_path(&library) || !safe_name(&from) {
        return Err("not a cosplayer of a library".into());
    }
    if !safe_name(&to) {
        return Err("a name, please: no “/”, not starting with “.”".into());
    }
    if to == from {
        return Err(format!("{to} is its name already"));
    }
    Ok((library, from, to))
}

/// A cosplay library's names once `from` is renamed `to`: the spelling
/// `from` (in any case) and every spelling filed under it go to `to`.
pub fn cosplayer_names_after(
    names: &[(String, String)],
    from: &str,
    to: &str,
) -> Vec<(String, String)> {
    let key = from.to_lowercase();
    let mut out: Vec<(String, String)> = names
        .iter()
        .map(|(spelling, name)| {
            let name = if name.to_lowercase() == key {
                to.to_owned()
            } else {
                name.clone()
            };
            (spelling.clone(), name)
        })
        .filter(|(spelling, _)| *spelling != key)
        .collect();
    out.push((key, to.to_owned()));
    out.sort();
    out
}

/// The steps of a cosplayer renamed (or merged into another): every
/// variant in its folder, and every one whose file names spell it (in any
/// case), goes where the tidy will want it with the new name: in the new
/// cosplayer's folder, the cosplayer in its file name changed too, a set
/// of the same name there joined. A variant the tidy cannot name keeps its
/// place in the folder; a file name taken gets a “(2)”.
fn cosplayer_steps(
    c: &Catalog,
    p: &Value,
    out: &mut Plan,
    taken: &mut Vec<String>,
) -> Result<(), String> {
    use std::collections::{HashMap, HashSet};
    let err = |e: crate::catalog::Error| e.to_string();
    let (library, from, to) = cosplayer_ask(p)?;
    let kept: HashSet<String> = c.kept_names().map_err(err)?.into_iter().collect();
    let names = c.cosplayer_names(&library).map_err(err)?;
    let before: HashMap<String, String> = names.iter().cloned().collect();
    let after: HashMap<String, String> = cosplayer_names_after(&names, &from, &to)
        .into_iter()
        .collect();
    let was: HashMap<i64, String> = crate::naming::tidy_rows_named(c, &library, &kept, &before)
        .map_err(err)?
        .into_iter()
        .map(|r| (r.book, r.to))
        .collect();
    let rows = crate::naming::tidy_rows_named(c, &library, &kept, &after).map_err(err)?;
    let old = format!("{library}/{from}/");
    let new = format!("{library}/{to}/");
    for r in rows {
        let inside = r.from.starts_with(&old);
        let wanted = if r.to.starts_with(&new) && r.to != r.from {
            r.to.clone()
        } else if inside {
            format!("{new}{}", &r.from[old.len()..])
        } else {
            continue;
        };
        if !inside && was.get(&r.book) == Some(&r.to) {
            continue;
        }
        // A name the tidy left as it was (another file would get the same
        // one, or it is kept): the cosplayer in it changed all the same.
        let wanted = respelt(&wanted, &to, r.photos, &after);
        let (dest, clash) = free(c, &wanted, r.photos, taken);
        taken.push(dest.clone());
        out.steps.push(Step {
            book: Some(r.book),
            series: Some(r.series),
            from: r.from,
            to: dest,
            photos: r.photos,
            folder: false,
            clash,
            skip: false,
        });
    }
    if out.steps.is_empty() {
        return Err(format!("nothing of {from} to move"));
    }
    Ok(())
}

/// `path` with the cosplayer its file name spells written as `to`, if
/// that spelling is filed under `to` (`names`, by lower case).
fn respelt(
    path: &str,
    to: &str,
    photos: bool,
    names: &std::collections::HashMap<String, String>,
) -> String {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = match file.rsplit_once('.') {
        Some((s, _)) if !photos => s,
        _ => file,
    };
    let who = crate::names::cosplay_name(stem).cosplayer;
    let who = who.trim();
    let filed =
        who.eq_ignore_ascii_case(to) || names.get(&who.to_lowercase()).is_some_and(|n| n == to);
    if who.is_empty() || who == to || !filed {
        return path.to_owned();
    }
    match file.find(who) {
        Some(at) => {
            let file = format!("{}{to}{}", &file[..at], &file[at + who.len()..]);
            if safe_name(&file) {
                join(&[dir, &file])
            } else {
                path.to_owned()
            }
        }
        None => path.to_owned(),
    }
}

/// A cosplay set moved (to another cosplayer, or renamed): each variant
/// into the set's new folder, named after it, `[Photographer] Cosplayer -
/// Set - Variant`, with the cosplayer and set it is under now. The worker's
/// tidy files sets by their names: named as before, the set would be put
/// back. A set moved out of every cosplayer's folder moves as a folder.
fn cosplay_set_steps(
    c: &Catalog,
    step: &Step,
    out: &mut Plan,
    taken: &mut Vec<String>,
) -> Result<(), String> {
    let err = |e: crate::catalog::Error| e.to_string();
    let library = crate::libraries::library_of(&step.to);
    let rest = step.to[library.len()..].trim_start_matches('/');
    let Some((who, set)) = rest.rsplit_once('/') else {
        out.steps.push(step.clone());
        return Ok(());
    };
    let who = who.rsplit('/').next().unwrap_or(who);
    let series = step.series.unwrap_or_default();
    for book in c.books(series).map_err(err)? {
        let file = book.path.rsplit('/').next().unwrap_or(&book.path);
        let (stem, ext) = match file.rsplit_once('.') {
            Some((s, e)) if !book.photos => (s, Some(e)),
            _ => (file, None),
        };
        let n = crate::names::cosplay_name(stem);
        let mut name = crate::names::cosplay_stem(n.circle.trim(), who, set, n.variant.trim());
        if let Some(e) = ext {
            name = format!("{name}.{e}");
        }
        if !safe_name(&name) {
            name = file.to_owned();
        }
        let wanted = join(&[&step.to, &name]);
        if wanted == book.path {
            continue;
        }
        let (dest, clash) = free(c, &wanted, book.photos, taken);
        taken.push(dest.clone());
        out.steps.push(Step {
            book: Some(book.id),
            series: Some(series),
            from: book.path,
            to: dest,
            photos: book.photos,
            folder: false,
            clash,
            skip: false,
        });
    }
    Ok(())
}

/// The step of a series folder moved to `library/collection/name` (from
/// `item`), or none if it is there already.
fn series_step(
    c: &Catalog,
    all: &[crate::catalog::Series],
    item: &Value,
    taken: &mut Vec<String>,
) -> Result<Option<Step>, String> {
    let s = c
        .series_by_id(item.get("series").and_then(Value::as_i64).unwrap_or(0))
        .map_err(|e| e.to_string())?
        .ok_or("that series is gone")?;
    // Loose books, or books straight in a library folder (which holds
    // other series too): not a folder of its own.
    let holds_others = all
        .iter()
        .any(|o| o.id != s.id && rebase(&o.path, &s.path, "x").is_some());
    if s.path.starts_with('\0') || holds_others {
        return Err(format!(
            "{} is not a folder of its own: move its books instead",
            s.name
        ));
    }
    let to = target(
        c,
        &json!({
            "library": item.get("library").cloned().unwrap_or_default(),
            "collection": item.get("collection").cloned().unwrap_or_default(),
            "name": item.get("name").cloned().unwrap_or_default(),
        }),
    )?;
    if to == s.path {
        return Ok(None);
    }
    if rebase(&to, &s.path, "").is_some() {
        return Err("a folder can't move into itself".into());
    }
    let (to, clash) = free(c, &to, true, taken);
    taken.push(to.clone());
    Ok(Some(Step {
        book: None,
        series: Some(s.id),
        from: s.path,
        to,
        photos: false,
        folder: true,
        clash,
        skip: false,
    }))
}

/// A change the worker is carrying out.
struct Run<'a> {
    library: &'a Path,
    /// The data folder: uploads wait in it, the upload log is in it.
    data: &'a Path,
    catalog: &'a mut Catalog,
    /// To look for a pause or a cancel; none for the worker's own changes.
    accounts: Option<&'a Accounts>,
    op: &'a Op,
    done: i64,
    total: i64,
    /// What a change that went through has to say (an upload's summary).
    note: String,
}

/// Why a change stopped early.
enum Stop {
    Paused,
    Cancelled,
    Failed(String),
}

impl From<crate::catalog::Error> for Stop {
    fn from(e: crate::catalog::Error) -> Self {
        Stop::Failed(format!("catalogue: {e}"))
    }
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        Stop::Failed(e.to_string())
    }
}

impl Run<'_> {
    fn abs(&self, rel: &str) -> std::path::PathBuf {
        self.library.join(rel)
    }

    /// Between steps: progress, and whether to go on.
    fn step(&mut self, message: &str) -> Result<(), Stop> {
        let control = self
            .accounts
            .and_then(|a| a.op(self.op.id).ok().flatten())
            .map(|o| o.control)
            .unwrap_or_default();
        match control.as_str() {
            "cancel" => return Err(Stop::Cancelled),
            "pause" => return Err(Stop::Paused),
            _ => {}
        }
        self.catalog
            .set_op(self.op.id, "running", self.done, self.total, message)?;
        Ok(())
    }

    fn journal(
        &self,
        action: &str,
        book: Option<i64>,
        series: Option<i64>,
        from: &str,
        to: &str,
        data: Option<String>,
    ) -> Result<(), Stop> {
        // No file to measure: the catalogue is what a change changes.
        let (size, mtime) = (None, None);
        self.catalog.journal_add(&Entry {
            seq: 0,
            op: self.op.id,
            action: action.into(),
            book,
            series,
            from: from.into(),
            to: to.into(),
            size,
            mtime,
            data,
            at: 0,
        })?;
        Ok(())
    }

    /// Checks `to` is free for what is at `from` to go there. Folders are
    /// the catalogue's (M9, wave 2d): the change itself is the catalogue's
    /// update that follows.
    fn rename(&self, _from: &str, to: &str) -> Result<(), Stop> {
        if exists(self.catalog, to) {
            return Err(Stop::Failed(format!("{to} is taken")));
        }
        Ok(())
    }

    fn moves(&mut self, plan: &Plan) -> Result<(), Stop> {
        self.total = plan.steps.len() as i64;
        for s in &plan.steps {
            self.step(&format!("{} → {}", s.from, s.to))?;
            if !s.skip {
                let there = exists(self.catalog, &s.to);
                if exists(self.catalog, &s.from) {
                    self.rename(&s.from, &s.to)?;
                } else if !there {
                    return Err(Stop::Failed(format!("{} is gone", s.from)));
                }
                // (Already there: a change taken up again after a stop.)
                if s.folder {
                    self.catalog.move_folder(&s.from, &s.to)?;
                    self.journal("folder", None, s.series, &s.from, &s.to, None)?;
                } else if let Some(b) = s.book {
                    self.catalog.move_book(b, &s.to, s.photos)?;
                    self.journal("move", Some(b), s.series, &s.from, &s.to, None)?;
                }
            }
            self.done += 1;
        }
        Ok(())
    }

    /// A cosplayer renamed or merged: its variants moved and renamed,
    /// then the new name remembered for the tidy (and its undo journaled).
    fn cosplayer(&mut self, p: &Value) -> Result<(), Stop> {
        let (library, from, to) = cosplayer_ask(p).map_err(Stop::Failed)?;
        let before = self.catalog.cosplayer_names(&library)?;
        let plan = plan(self.catalog, "cosplayer", p).map_err(Stop::Failed)?;
        self.moves(&plan)?;
        let after = cosplayer_names_after(&before, &from, &to);
        self.catalog.set_cosplayer_names(&library, &after)?;
        let data = json!({ "names": before }).to_string();
        self.journal("names", None, None, &library, &library, Some(data))?;
        self.catalog.rebuild_search()?;
        Ok(())
    }

    fn trash(&mut self, p: &Value) -> Result<(), Stop> {
        let series = ids(p, "series");
        let books = ids(p, "books");
        self.total = (series.len() + books.len()) as i64;
        let now = crate::accounts::now();
        for id in series {
            self.step("to the trash")?;
            let Some(s) = self.catalog.series_by_id(id)? else {
                self.done += 1;
                continue;
            };
            if s.path.starts_with('\0') {
                // Loose books: each one on its own.
                let paths = self.catalog.book_paths(id)?;
                for (b, ..) in paths {
                    self.trash_book(b, now)?;
                }
                self.done += 1;
                continue;
            }
            let present = self.catalog.book_paths(id)?;
            let size: i64 = present
                .iter()
                .filter_map(|(b, ..)| self.catalog.book(*b).ok().flatten())
                .map(|b| b.size as i64)
                .sum();
            let to = format!("{TRASH}/{}/{}", self.op.id, s.path);
            let item = TrashItem {
                id: 0,
                op: self.op.id,
                kind: "series".into(),
                name: s.name.clone(),
                series: s.id,
                from: s.path.clone(),
                to: to.clone(),
                size,
                by: self.op.by.clone(),
                at: now,
            };
            let ids: Vec<i64> = present.iter().map(|(b, ..)| *b).collect();
            let item_id = self.catalog.trash_add(&item, &ids)?;
            self.journal(
                "trash",
                None,
                Some(s.id),
                &s.path,
                &to,
                Some(json!({ "item": item_id }).to_string()),
            )?;
            self.done += 1;
        }
        for id in books {
            self.step("to the trash")?;
            self.trash_book(id, now)?;
            self.done += 1;
        }
        Ok(())
    }

    fn trash_book(&mut self, id: i64, now: i64) -> Result<(), Stop> {
        let Some(book) = self.catalog.book(id)? else {
            return Ok(());
        };
        let to = format!("{TRASH}/{}/{}", self.op.id, book.path);
        let item = TrashItem {
            id: 0,
            op: self.op.id,
            kind: "book".into(),
            name: book.name.clone(),
            series: book.series_id,
            from: book.path.clone(),
            to: to.clone(),
            size: book.size as i64,
            by: self.op.by.clone(),
            at: now,
        };
        let item_id = self.catalog.trash_add(&item, &[id])?;
        self.journal(
            "trash",
            Some(id),
            Some(book.series_id),
            &book.path,
            &to,
            Some(json!({ "item": item_id }).to_string()),
        )
    }

    fn restore(&mut self, items: &[i64]) -> Result<(), Stop> {
        self.total = items.len() as i64;
        for &id in items {
            self.step("restoring")?;
            if let Some(item) = self.catalog.trash_item(id)? {
                self.restore_item(&item, None)?;
            }
            self.done += 1;
        }
        Ok(())
    }

    /// Puts a trash item back where it was (or at `exact`), numbered if the
    /// name is taken now.
    fn restore_item(&mut self, item: &TrashItem, exact: Option<&str>) -> Result<String, Stop> {
        let books = self.catalog.trash_books(item.id)?;
        let target = match exact {
            Some(t) => t.to_owned(),
            None => {
                free(
                    self.catalog,
                    &item.from,
                    item.kind == "series" || books.first().is_some_and(|b| b.2),
                    &[],
                )
                .0
            }
        };
        if exact.is_some() && exists(self.catalog, &target) {
            return Err(Stop::Failed(format!("{target} is taken")));
        }
        self.catalog.trash_restored(item, &target)?;
        let data = json!({
            "item": { "kind": item.kind, "name": item.name, "series": item.series,
                      "from": item.from, "to": item.to, "size": item.size, "by": item.by, "at": item.at },
            "books": books.iter().map(|b| b.0).collect::<Vec<_>>(),
        });
        self.journal(
            "restore",
            None,
            Some(item.series),
            &item.to,
            &target,
            Some(data.to_string()),
        )?;
        Ok(target)
    }

    fn erase(&mut self, items: &[i64]) -> Result<(), Stop> {
        self.total = items.len() as i64;
        for &id in items {
            self.step("erasing")?;
            if let Some(item) = self.catalog.trash_item(id)? {
                erase_item(self.catalog, &item)?;
                self.journal("erase", None, Some(item.series), &item.to, "", None)?;
            }
            self.done += 1;
        }
        Ok(())
    }

    fn details(&mut self, p: &Value) -> Result<(), Stop> {
        let books = ids(p, "books");
        let set = p
            .get("set")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        self.total = books.len() as i64;
        for &b in &books {
            self.step("details")?;
            let mut edits: Vec<(String, String)> = self.catalog.edits(b)?;
            for (field, value) in &set {
                edits.retain(|(f, _)| f != field);
                if !value.is_null() {
                    edits.push((field.clone(), value.to_string()));
                }
            }
            let before = self.catalog.set_edits(b, &edits)?;
            let data = Value::Object(
                before
                    .into_iter()
                    .map(|(f, v)| (f, serde_json::from_str(&v).unwrap_or(Value::Null)))
                    .collect(),
            );
            self.journal("edit", Some(b), None, "", "", Some(data.to_string()))?;
            self.done += 1;
        }
        // Search shows the new names and tags.
        self.catalog.rebuild_search()?;
        Ok(())
    }

    /// Undoes change `of`: its journal backwards, once every entry is checked.
    fn undo(&mut self, of: i64) -> Result<(), Stop> {
        let entries = self.catalog.journal_of(of)?;
        if entries.is_empty() {
            return Err(Stop::Failed("that change did nothing to undo".into()));
        }
        for e in &entries {
            if let Err(why) = can_undo(self.catalog, e) {
                return Err(Stop::Failed(format!("undo not possible: {why}")));
            }
        }
        self.total = entries.len() as i64;
        // A tidy undone is not done again: its books keep the names they
        // get back.
        let tidy = of < 0
            && self
                .catalog
                .worker_op_kind(of)?
                .is_some_and(|(kind, _)| kind == "tidy");
        for e in entries.iter().rev() {
            self.step("undoing")?;
            self.undo_entry(e)?;
            if tidy && e.action == "move" {
                self.catalog.keep_name(&e.from)?;
            }
            self.done += 1;
        }
        self.catalog.rebuild_search()?;
        Ok(())
    }

    fn undo_entry(&mut self, e: &Entry) -> Result<(), Stop> {
        let data: Value = e
            .data
            .as_deref()
            .and_then(|d| serde_json::from_str(d).ok())
            .unwrap_or_default();
        match e.action.as_str() {
            "move" => {
                self.rename(&e.to, &e.from)?;
                if let Some(b) = e.book {
                    let photos = self.catalog.book(b)?.is_some_and(|x| x.photos);
                    self.catalog.move_book(b, &e.from, photos)?;
                }
                self.journal("move", e.book, e.series, &e.to, &e.from, None)?;
            }
            "folder" => {
                self.rename(&e.to, &e.from)?;
                self.catalog.move_folder(&e.to, &e.from)?;
                self.journal("folder", None, e.series, &e.to, &e.from, None)?;
            }
            "trash" => {
                if let Some(item) = data
                    .get("item")
                    .and_then(Value::as_i64)
                    .map(|id| self.catalog.trash_item(id))
                    .transpose()?
                    .flatten()
                {
                    self.restore_item(&item, Some(&e.from))?;
                }
            }
            "restore" => {
                // Back into the trash where it was.
                let item = data.get("item").cloned().unwrap_or_default();
                let s = |k: &str| {
                    item.get(k)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let i = |k: &str| item.get(k).and_then(Value::as_i64).unwrap_or_default();
                let books = ids(&data, "books");
                self.rename(&e.to, &e.from)?;
                let restored = TrashItem {
                    id: 0,
                    op: self.op.id,
                    kind: s("kind"),
                    name: s("name"),
                    series: i("series"),
                    from: e.to.clone(),
                    to: e.from.clone(),
                    size: i("size"),
                    by: s("by"),
                    at: i("at"),
                };
                // The catalogue still has the books at the restored place.
                self.catalog.trash_add(&restored, &books)?;
                self.journal("trash", None, e.series, &e.to, &e.from, None)?;
            }
            "library" => {
                // A deleted library's row, back with its settings.
                let s = |k: &str| data.get(k).and_then(Value::as_str).unwrap_or_default();
                let kind = crate::libraries::Kind::parse(s("kind"))
                    .unwrap_or(crate::libraries::Kind::Manga);
                let settings = crate::libraries::Settings {
                    folder: e.from.clone(),
                    name: s("name").to_owned(),
                    kind,
                    direction: crate::libraries::Direction::from_code(s("dir"))
                        .unwrap_or(kind.direction()),
                    colour: crate::libraries::colour(s("colour"))
                        .unwrap_or(crate::libraries::COLOURS[0]),
                    // Journals from before have `widths` instead: the default.
                    screen: data
                        .get("screen")
                        .and_then(Value::as_u64)
                        .and_then(|e| crate::copies::Screen::from_edge(e as u32))
                        .unwrap_or_default(),
                    owner: data.get("owner").and_then(Value::as_i64),
                };
                self.catalog.restore_library_row(&settings)?;
            }
            // A cosplayer's rename: the names as they were.
            "names" => {
                let names: Vec<(String, String)> = data
                    .get("names")
                    .cloned()
                    .and_then(|n| serde_json::from_value(n).ok())
                    .unwrap_or_default();
                self.catalog.set_cosplayer_names(&e.from, &names)?;
            }
            "edit" => {
                if let (Some(b), Value::Object(before)) = (e.book, data) {
                    let edits: Vec<(String, String)> = before
                        .into_iter()
                        .map(|(f, v)| (f, v.to_string()))
                        .collect();
                    self.catalog.set_edits(b, &edits)?;
                }
            }
            "convert" => {
                // Back to its kept original, bit for bit (checked first).
                if let Some(b) = e.book
                    && self.catalog.unconvert(b)?
                {
                    self.journal("unconvert", Some(b), e.series, &e.to, &e.from, None)?;
                    crate::scan::relocate_videos(
                        &crate::blobs::BlobStore::new(self.data),
                        self.catalog,
                        b,
                    )
                    .map_err(|e| Stop::Failed(e.to_string()))?;
                    if let Some(path) = self.catalog.book(b)?.map(|x| x.path) {
                        self.catalog
                            .enqueue(crate::catalog::JobKind::Variants, &path)?;
                    }
                }
            }
            "add" => match e.book {
                // An uploaded book goes to the trash, where it can be had back.
                Some(b) => self.trash_book(b, crate::accounts::now())?,
                // A video of a cosplay set is not a book: it goes for good
                // (the original is still where it was uploaded from).
                None => crate::system::remove_file(self.abs(&e.to))?,
            },
            _ => {}
        }
        Ok(())
    }

    /// Makes a library (`make`: its folder, name, kind and owner, an
    /// account id or none for shared) or removes an empty one (`remove`:
    /// its folder). Who may was checked when it was queued.
    fn library(&mut self, p: &Value) -> Result<(), Stop> {
        let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
        let folder = s("folder");
        match s("action") {
            "make" => {
                let kind = crate::libraries::Kind::parse(s("kind"))
                    .unwrap_or(crate::libraries::Kind::Manga);
                let owner = p.get("owner").and_then(Value::as_i64);
                if !self
                    .catalog
                    .create_library(folder, s("name"), kind, owner)?
                {
                    return Err(Stop::Failed(format!("{} is taken now", s("name"))));
                }
                self.note = format!("{} made", s("name"));
            }
            "remove" => {
                if !self.catalog.remove_library(folder)? {
                    return Err(Stop::Failed(
                        "it holds books, or the trash does: move or delete them first".into(),
                    ));
                }
                self.note = "removed".into();
            }
            other => return Err(Stop::Failed(format!("unknown library change: {other}"))),
        }
        Ok(())
    }

    /// Deletes a library (`folder`): every series in it to the trash, as
    /// [`Run::trash`] does, then its row, journaled with its settings so
    /// that undo brings the library back as it was, series and all. Who may
    /// was checked when it was queued. Taken up again after a stop, the
    /// series trashed already are not looked for again.
    fn drop_library(&mut self, p: &Value) -> Result<(), Stop> {
        let folder = p.get("folder").and_then(Value::as_str).unwrap_or_default();
        let Some(settings) = self.catalog.library_setting(folder)? else {
            return Err(Stop::Failed(format!("there is no library {folder}")));
        };
        if folder.is_empty() {
            return Err(Stop::Failed("the default library cannot be deleted".into()));
        }
        let series: Vec<i64> = self
            .catalog
            .series_in_library(folder)?
            .into_iter()
            .map(|(s, _)| s.id)
            .collect();
        let n = series.len();
        self.trash(&json!({ "series": series }))?;
        self.step("removing the library")?;
        self.catalog.remove_library_row(folder)?;
        let data = json!({
            "name": settings.name,
            "kind": settings.kind.as_str(),
            "dir": settings.direction.code(),
            "colour": settings.colour.0,
            "screen": settings.screen.edge(),
            "owner": settings.owner,
        });
        self.journal("library", None, None, folder, "", Some(data.to_string()))?;
        self.note = match n {
            0 => format!("{} deleted", settings.name),
            1 => format!("{} deleted; its series is in the trash", settings.name),
            n => format!("{} deleted; its {n} series are in the trash", settings.name),
        };
        Ok(())
    }

    /// Imports a folder ([`crate::import`]): planned again, as it is now,
    /// then each book read from the folder, its bytes kept in the blob store
    /// (hard-linked, or copied), its place in the library a catalogue row,
    /// journaled, so undo sends it to the trash. The folder is only read. A
    /// book already in the library by its bytes is left out; one whose
    /// place is taken gets a “(2)”. Taken up again after a stop, the books
    /// added already are not added twice.
    fn import(&mut self, p: &Value) -> Result<(), Stop> {
        let source = PathBuf::from(p.get("source").and_then(Value::as_str).unwrap_or_default());
        let into = p.get("into").and_then(Value::as_str).unwrap_or_default();
        // Into a library that is still there, and shared or the own of
        // whoever queued it.
        let owner = self.catalog.library_owner(into)?;
        if into.is_empty()
            || !self.catalog.library_taken(into)?
            || owner.is_some_and(|o| Some(o) != self.op.account)
        {
            return Err(Stop::Failed(format!(
                "there is no library {into} to import into"
            )));
        }
        let plan =
            crate::import::plan(&source, self.library, self.catalog, into).map_err(Stop::Failed)?;
        let source = source.canonicalize()?;
        // A restore imports several libraries as one change: each book
        // known by its library too.
        let prefix = p.get("prefix").and_then(Value::as_str).unwrap_or_default();
        let placed: Vec<String> = self
            .catalog
            .journal_of(self.op.id)?
            .iter()
            .filter(|e| e.action == "add")
            .filter_map(|e| {
                let d: Value = serde_json::from_str(e.data.as_deref()?).ok()?;
                d.get("import")?.as_str().map(str::to_owned)
            })
            .collect();
        self.done = 0;
        self.total = plan.books.len() as i64;
        let (mut added, mut already) = (0, 0);
        let mut failed: Vec<(String, String)> = Vec::new();
        for b in &plan.books {
            self.step(&format!("adding {}", b.rel))?;
            self.done += 1;
            let key = format!("{prefix}{}", b.rel);
            if placed.contains(&key) {
                added += 1;
                continue;
            }
            if matches!(b.state, crate::import::State::Already(_)) {
                already += 1;
                continue;
            }
            let series = crate::scan::place_of(&b.at, b.photos).2.0;
            if !safe_path(&b.rel) || crate::libraries::library_of(&series) != into {
                failed.push((b.rel.clone(), "not a place in the library".into()));
                continue;
            }
            let (to, _) = free(self.catalog, &b.at, b.photos, &[]);
            match crate::scan::index_now(&source, &b.rel, self.data, self.catalog, &to) {
                Ok(book) => {
                    let series = self.catalog.book(book)?.map(|x| x.series_id);
                    let data = Some(json!({ "import": key }).to_string());
                    self.journal("add", Some(book), series, "", &to, data)?;
                    added += 1;
                }
                Err(why) => failed.push((b.rel.clone(), why)),
            }
        }
        self.catalog.rebuild_search()?;
        let mut note = format!("{added} added");
        if already > 0 {
            note.push_str(&format!(", {already} already in the library"));
        }
        if let Err(why) = &plan.links {
            note.push_str(&format!(" (copied, not hard-linked: {why})"));
        }
        if !failed.is_empty() {
            note.push_str(&format!(", {} not:", failed.len()));
            for (rel, why) in &failed {
                note.push_str(&format!(" {rel}: {why};"));
            }
            note.pop();
        }
        log::info(
            "worker: import done",
            &[("source", &source.to_string_lossy()), ("note", &note)],
        );
        self.note = note;
        Ok(())
    }

    /// Restores a takeout sent from the browser ([`crate::restore`]): its
    /// parts unpacked one at a time, each deleted once unpacked; every
    /// book checked against the manifest, nothing imported if one is not
    /// as the takeout made them; then each library imported as `koma
    /// import` does, made first if there is none, all journaled under this
    /// change; and the reading progress handed to `koma serve`. Taken up
    /// again after a stop, the parts unpacked already are not looked for.
    fn restore_takeout(&mut self, p: &Value) -> Result<(), Stop> {
        let staging = crate::staging::Staging::new(self.data);
        let dir = crate::restore::unpack_dir(self.data, self.op.id);
        fs::create_dir_all(&dir)?;
        let parts: Vec<String> = p
            .get("uploads")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|u| u.as_str().map(str::to_owned))
            .collect();
        let Some(account) = self.op.account else {
            return Err(Stop::Failed("no account restores it".into()));
        };
        self.total = parts.len() as i64;
        for (i, id) in parts.iter().enumerate() {
            self.step(&format!("unpacking part {} of {}", i + 1, parts.len()))?;
            self.done = i as i64;
            // Gone: unpacked before a stop.
            let Ok(u) = staging.get(id, account) else {
                continue;
            };
            if u.library != crate::restore::LIBRARY || !u.done {
                return Err(Stop::Failed(format!("{}: not a finished part", u.name)));
            }
            crate::restore::unpack(&staging.bytes_of(&u), &dir)
                .map_err(|why| Stop::Failed(format!("{}: {why}", u.name)))?;
            staging.remove(&u);
        }
        self.done = self.total;
        let failed = |dir: &Path, why: String| {
            let _ = fs::remove_dir_all(dir);
            Stop::Failed(why)
        };
        let m = match crate::import::manifest(&dir) {
            Some(Ok(m)) => m,
            Some(Err(why)) => return Err(failed(&dir, why)),
            None => {
                return Err(failed(
                    &dir,
                    "no koma-takeout.json in them: these are not a takeout's parts".into(),
                ));
            }
        };
        self.step("checking every book against the takeout")?;
        let unlike = crate::import::unlike(&dir, &m);
        if !unlike.is_empty() {
            let mut why = format!(
                "{} {} not as the takeout made them (every part of it is needed), nothing restored:",
                unlike.len(),
                if unlike.len() == 1 {
                    "book is"
                } else {
                    "books are"
                }
            );
            for (path, what) in unlike.iter().take(5) {
                why.push_str(&format!(" {path}: {what};"));
            }
            why.pop();
            if unlike.len() > 5 {
                why.push('…');
            }
            return Err(failed(&dir, why));
        }
        let steps = crate::import::takeout_steps(
            self.catalog,
            self.library,
            &dir,
            &m,
            (account, &self.op.by),
        )
        .map_err(|why| failed(&dir, why))?;
        let mut notes = Vec::new();
        for s in &steps {
            if s.new {
                self.library(&json!({
                    "action": "make", "folder": s.into, "name": s.shelf.name,
                    "kind": s.shelf.kind.as_str(),
                    "owner": (!s.shelf.shared).then_some(account),
                }))?;
            }
            if s.plan.books.is_empty() {
                continue;
            }
            self.import(&json!({
                "source": s.source.to_string_lossy(),
                "into": s.into,
                "prefix": format!("{}/", s.shelf.name),
            }))?;
            notes.push(format!("{}: {}", s.shelf.name, self.note));
        }
        // Reading progress: each book found by its bytes in its library.
        let hashes: std::collections::HashMap<&str, blake3::Hash> = m
            .books
            .iter()
            .map(|(path, _, h)| (path.as_str(), *h))
            .collect();
        let mut positions = Vec::new();
        for (path, kind, value) in &m.progress {
            let shelf = path.split('/').next().unwrap_or_default();
            let (Some(s), Some(hash)) = (
                steps.iter().find(|s| s.shelf.name == shelf),
                hashes.get(path.as_str()),
            ) else {
                continue;
            };
            if let Some(book) = self.catalog.present_book_by_hash(hash, &s.into)? {
                positions.push((book, kind.clone(), value.clone()));
            }
        }
        if !positions.is_empty() {
            crate::restore::write_progress(self.data, self.op.id, account, &positions)?;
            notes.push(format!(
                "reading progress of {} {} kept",
                positions.len(),
                if positions.len() == 1 {
                    "book"
                } else {
                    "books"
                }
            ));
        }
        let _ = fs::remove_dir_all(&dir);
        self.note = notes.join("; ");
        Ok(())
    }

    /// Files a drop: each finished upload checked, converted, skipped if
    /// already there, then moved into place, indexed and journaled.
    fn upload(&mut self, p: &Value) -> Result<(), Stop> {
        let staging = crate::staging::Staging::new(self.data);
        let library = p
            .get("library")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let cosplay = p.get("cosplay").and_then(Value::as_bool) == Some(true);
        let jobs = p
            .get("jobs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut outcome = crate::uplog::Outcome {
            by: self.op.by.clone(),
            library: library.clone(),
            cancelled: p.get("cancelled").and_then(Value::as_u64).unwrap_or(0) as usize,
            ignored: p.get("ignored").and_then(Value::as_u64).unwrap_or(0) as usize,
            ..Default::default()
        };
        for f in p
            .get("failed")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let s = |k: &str| {
                f.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            outcome.failed.push((
                s("name"),
                // Refused by the plan: the reason says it all. Otherwise
                // the browser could not send it.
                if f.get("refused").and_then(Value::as_bool) == Some(true) {
                    s("why")
                } else {
                    format!("{} (in the browser)", s("why"))
                },
            ));
        }
        // Taken up again after a stop: what was filed already stays filed.
        let filed: Vec<String> = self
            .catalog
            .journal_of(self.op.id)?
            .iter()
            .filter(|e| e.action == "add")
            .filter_map(|e| {
                let d: Value = serde_json::from_str(e.data.as_deref()?).ok()?;
                d.get("upload")?.as_str().map(str::to_owned)
            })
            .collect();
        self.total = jobs.len() as i64;
        for j in &jobs {
            let s = |k: &str| {
                j.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            let (id, folder, name, dropped) = (s("upload"), s("folder"), s("name"), s("dropped"));
            self.step(&format!("adding {name}"))?;
            self.done += 1;
            if filed.contains(&id) {
                outcome.added += 1;
                continue;
            }
            let shown = if dropped.is_empty() {
                name.clone()
            } else {
                dropped.clone()
            };
            if !safe_path(&folder)
                || !safe_name(&name)
                || crate::libraries::library_of(&format!("{folder}/x")) != library
            {
                outcome
                    .failed
                    .push((shown, "not a place in this library".into()));
                continue;
            }
            let Some(owner) = self.op.account else {
                outcome.failed.push((shown, "no one sent it".into()));
                continue;
            };
            let u = match staging.get(&id, owner) {
                Ok(u) if u.done => u,
                Ok(u) => {
                    staging.remove(&u);
                    outcome
                        .failed
                        .push((shown, "it never arrived whole".into()));
                    continue;
                }
                Err(_) => {
                    outcome
                        .failed
                        .push((shown, "it is no longer waiting to be filed".into()));
                    continue;
                }
            };
            let staged = staging.bytes_of(&u);
            let checked = crate::filing::check(&staged, &u.name, cosplay);
            let video = matches!(checked, Ok(crate::filing::Checked::Video));
            let ready = match checked {
                Ok(crate::filing::Checked::Ready(path)) => path,
                Ok(crate::filing::Checked::Video) => staged.clone(),
                Err(why) => {
                    let _ = crate::system::remove_file(staged.with_extension("cbz"));
                    staging.remove(&u);
                    outcome.failed.push((shown, why));
                    continue;
                }
            };
            // Not ready (unreadable), never mind: then it is not the same.
            let same = crate::filing::hash(&ready)
                .ok()
                .and_then(|h| self.catalog.same_original_in(&folder, &h).ok().flatten());
            if !video && same.is_some() {
                if ready != staged {
                    let _ = crate::system::remove_file(&ready);
                }
                staging.remove(&u);
                outcome.already += 1;
                continue;
            }
            let (to, _) = free(self.catalog, &join(&[&folder, &name]), false, &[]);
            let data = Some(json!({ "upload": id, "name": u.name }).to_string());
            if video {
                // A cosplay set's video is not a book: a file next to its
                // set, in the library folder (M9, wave 3 takes it in too).
                fs::create_dir_all(self.abs(&folder))?;
                crate::filing::put(&ready, &self.abs(&to))?;
                staging.remove(&u);
                self.journal("add", None, None, "", &to, data)?;
                outcome.added += 1;
                continue;
            }
            // Read where it was staged, under its name in the library (its
            // kind is told by it); its bytes go to the blob store.
            let file = to.rsplit('/').next().unwrap_or(&to).to_owned();
            let dir = staged.with_extension("koma-in");
            let _ = fs::remove_dir_all(&dir);
            let indexed = fs::create_dir(&dir)
                .and_then(|()| crate::import::place(&ready, &dir.join(&file)))
                .map_err(|e| e.to_string())
                .and_then(|_| crate::scan::index_now(&dir, &file, self.data, self.catalog, &to));
            let _ = fs::remove_dir_all(&dir);
            if ready != staged {
                let _ = crate::system::remove_file(&ready);
            }
            staging.remove(&u);
            match indexed {
                Ok(book) => {
                    let series = self.catalog.book(book)?.map(|b| b.series_id);
                    self.journal("add", Some(book), series, "", &to, data)?;
                    outcome.added += 1;
                }
                // It passed the checks but cannot be read: not kept.
                Err(why) => outcome.failed.push((shown, why)),
            }
        }
        self.catalog.rebuild_search()?;
        if let Err(e) = crate::uplog::write(self.data, crate::accounts::now(), &outcome) {
            log::error(
                "worker: cannot write the upload log",
                &[("error", &e.to_string())],
            );
        }
        self.note = outcome.summary();
        Ok(())
    }
}

/// Whether a journal line can be undone: what it left is still where it put
/// it, and its old place is free. The catalogue alone says (M9, wave 2d).
fn can_undo(c: &Catalog, e: &Entry) -> Result<(), String> {
    let still = |rel: &str| -> Result<(), String> {
        if exists(c, rel) {
            Ok(())
        } else {
            Err(format!("{rel} is gone"))
        }
    };
    match e.action.as_str() {
        "move" | "folder" => {
            still(&e.to)?;
            if exists(c, &e.from) {
                return Err(format!("{} is taken now", e.from));
            }
        }
        // An added book by its id: still in the library, wherever it is
        // now (packed from a photo folder, say).
        "add" if e.book.is_some() => {
            let present = e
                .book
                .and_then(|b| c.book(b).ok().flatten())
                .is_some_and(|b| !b.path.starts_with(TRASH));
            if !present {
                return Err(format!("{} is gone", e.to));
            }
        }
        "add" | "restore" => still(&e.to)?,
        "trash" => {
            let item = e
                .data
                .as_deref()
                .and_then(|d| serde_json::from_str::<Value>(d).ok())
                .and_then(|d| d.get("item").and_then(Value::as_i64));
            match item.map(|i| c.trash_item(i)) {
                Some(Ok(Some(_))) => {}
                _ => return Err("it was restored or erased since".into()),
            }
            if exists(c, &e.from) {
                return Err(format!("{} is taken now", e.from));
            }
        }
        // A deleted library: its place not taken by another one since.
        "library" => {
            let owner = e
                .data
                .as_deref()
                .and_then(|d| serde_json::from_str::<Value>(d).ok())
                .and_then(|d| d.get("owner").and_then(Value::as_i64));
            if let Some(now) = c
                .library_settings()
                .map_err(|x| x.to_string())?
                .into_iter()
                .find(|l| l.folder == e.from)
                && now.owner != owner
            {
                return Err(format!("{} is taken now", e.from));
            }
        }
        "erase" => return Err("it was erased for good".into()),
        // A converted book: its original still kept, and the book still
        // the file the conversion made.
        "convert" => {
            let Some(b) = e.book else { return Ok(()) };
            let kept = c.kept_original(b).map_err(|e| e.to_string())?;
            let now = c.original(b).map_err(|e| e.to_string())?.map(|o| o.0);
            match kept {
                None => return Err(format!("the original of {} is no longer kept", e.to)),
                Some(k) if Some(k.converted) != now => {
                    return Err(format!("{} changed since it was optimized", e.to));
                }
                Some(_) => {}
            }
        }
        _ => {}
    }
    Ok(())
}

/// Forgets a trash item's books for good. Their bytes go from the blob
/// store with [`crate::blobs::free_unused`], once the change is done, unless
/// another book has them.
fn erase_item(c: &mut Catalog, item: &TrashItem) -> Result<(), Stop> {
    c.trash_erased(item.id)?;
    Ok(())
}

/// Carries out one change, recording how it went.
fn run_op(library: &Path, data: &Path, catalog: &mut Catalog, accounts: &Accounts, op: &Op) {
    if op.control == "pause" {
        if catalog.op_state(op.id).ok().flatten().is_none() {
            let _ = catalog.set_op(op.id, "paused", 0, 0, "paused before it started");
        }
        return;
    }
    let p: Value = serde_json::from_str(&op.payload).unwrap_or_default();
    let mut run = Run {
        library,
        data,
        catalog,
        accounts: Some(accounts),
        op,
        done: 0,
        total: 0,
        note: String::new(),
    };
    let result = (|| -> Result<(), Stop> {
        run.step("starting")?;
        match op.kind.as_str() {
            "move" | "series" | "merge" | "rename" => {
                let plan = plan(run.catalog, &op.kind, &p).map_err(Stop::Failed)?;
                run.moves(&plan)
            }
            "cosplayer" => run.cosplayer(&p),
            "trash" => run.trash(&p),
            "restore" => run.restore(&ids(&p, "items")),
            "erase" => run.erase(&ids(&p, "items")),
            "empty" => {
                let all: Vec<i64> = run.catalog.trash_items()?.iter().map(|t| t.id).collect();
                run.erase(&all)
            }
            "details" => run.details(&p),
            "undo" => run.undo(p.get("op").and_then(Value::as_i64).unwrap_or(0)),
            "upload" => run.upload(&p),
            "import" => run.import(&p),
            "takeout" => run.restore_takeout(&p),
            "library" => run.library(&p),
            "drop" => run.drop_library(&p),
            // Kept originals freed early (the storage page): one
            // conversion's, or all.
            "free-kept" => {
                let n = run.catalog.free_kept(p.get("op").and_then(Value::as_i64))?;
                run.note = format!(
                    "{n} kept {} freed",
                    if n == 1 { "original" } else { "originals" }
                );
                Ok(())
            }
            other => Err(Stop::Failed(format!("unknown change: {other}"))),
        }
    })();
    let (done, total, note) = (run.done, run.total, std::mem::take(&mut run.note));
    let (state, message) = match result {
        Ok(()) => ("done", note),
        Err(Stop::Paused) => ("paused", "paused".to_owned()),
        Err(Stop::Cancelled) => (
            "cancelled",
            "cancelled: what was done stays, and can be undone".to_owned(),
        ),
        Err(Stop::Failed(why)) => ("failed", why),
    };
    if state == "failed" {
        log::error(
            "worker: a change failed",
            &[("change", &op.title), ("error", &message)],
        );
    } else if state == "done" {
        log::info(
            "worker: change done",
            &[("change", &op.title), ("by", &op.by)],
        );
    }
    if let Err(e) = catalog.set_op(op.id, state, done, total, &message) {
        log::error(
            "worker: cannot record a change",
            &[("error", &e.to_string())],
        );
    }
}

/// The last change the worker took up, kept in a file beside the catalogue
/// so that it outlives it.
const TAKEN_UP: &str = "changes.last";

/// The newest change any catalogue of `data` took up; 0: none.
pub(crate) fn taken_up(data: &Path) -> i64 {
    fs::read_to_string(data.join(TAKEN_UP))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

fn set_taken_up(data: &Path, id: i64) {
    let tmp = data.join(format!("{TAKEN_UP}.tmp"));
    let written = fs::write(&tmp, format!("{id}\n"))
        .and_then(|()| crate::system::rename(&tmp, data.join(TAKEN_UP)));
    if let Err(e) = written {
        log::error(
            "worker: cannot note the last change taken up",
            &[("error", &e.to_string())],
        );
    }
}

/// Both databases were put back from one backup: the changes after `catalog`'s
/// last are made again.
pub(crate) fn restart_changes(data: &Path, catalog: &Catalog) -> Result<(), crate::catalog::Error> {
    set_taken_up(data, catalog.last_op()?);
    Ok(())
}

/// The queued changes `new` still to carry out. Those another catalogue
/// carried out already (koma.db was lost, or an older one put back) are not
/// done again: they name books by ids that may be other books' here, and
/// one may be an erase. They are recorded as failed, with the reason.
fn not_done_before(
    data: &Path,
    catalog: &Catalog,
    accounts: &Accounts,
    last: i64,
    new: Vec<Op>,
) -> Vec<Op> {
    let mark = taken_up(data);
    if mark <= last || new.is_empty() {
        return new;
    }
    // A mark past the newest change is another accounts.db's: both were
    // replaced, and these changes are this one's own.
    let newest = accounts
        .recent_ops(1)
        .ok()
        .and_then(|o| o.first().map(|o| o.id));
    if newest.is_none_or(|n| n < mark) {
        set_taken_up(data, last);
        return new;
    }
    let (before, new): (Vec<Op>, Vec<Op>) = new.into_iter().partition(|o| o.id <= mark);
    for op in &before {
        let recorded = catalog.set_op(
            op.id,
            "failed",
            0,
            0,
            "not carried out again: koma.db is older than this change",
        );
        if let Err(e) = recorded {
            log::error(
                "worker: cannot record a change",
                &[("error", &e.to_string())],
            );
        }
    }
    log::error(
        "worker: koma.db is older than changes already made, which are not made again: \
         was it lost, or an older one put back?",
        &[("changes", &before.len().to_string())],
    );
    new
}

/// Takes up the changes queued in accounts.db that the catalogue has not
/// finished: paused ones that may go on, those cut short by a stop, then
/// new ones, oldest first. Returns whether there were any.
pub fn run(library: &Path, data: &Path, catalog: &mut Catalog) -> bool {
    let Ok(Some(accounts)) = Accounts::open_read_only(&data.join("accounts.db")) else {
        return false;
    };
    let mut todo: Vec<i64> = catalog.unfinished_ops().unwrap_or_default();
    if let Ok(last) = catalog.last_op()
        && let Ok(new) = accounts.ops_after(last)
    {
        let new = not_done_before(data, catalog, &accounts, last, new);
        todo.extend(new.iter().map(|o| o.id));
    }
    let ran = !todo.is_empty();
    let (mut erased, mut imported) = (false, false);
    for id in todo {
        let Ok(Some(op)) = accounts.op(id) else {
            continue;
        };
        // A conversion is queued here and converted between jobs
        // (crate::convert::step), its pause and cancel looked at there.
        if op.kind == "convert" {
            crate::convert::take_up(catalog, &op);
            continue;
        }
        // Undoing a conversion frees the converted file.
        if op.kind == "undo"
            && let Some(of) = serde_json::from_str::<Value>(&op.payload)
                .ok()
                .and_then(|p| p.get("op").and_then(Value::as_i64))
            && catalog
                .journal_of(of)
                .is_ok_and(|j| j.iter().any(|e| e.action == "convert"))
        {
            erased = true;
        }
        erased |= matches!(op.kind.as_str(), "erase" | "empty" | "free-kept");
        imported |= matches!(op.kind.as_str(), "import" | "takeout");
        if op.control == "cancel"
            && catalog
                .op_state(id)
                .ok()
                .flatten()
                .is_some_and(|s| s.state == "paused")
        {
            let _ = catalog.set_op(id, "cancelled", 0, 0, "cancelled");
            continue;
        }
        run_op(library, data, catalog, &accounts, &op);
    }
    // Only once they are recorded in the catalogue: a change cut short
    // before that is taken up again.
    if let Ok(last) = catalog.last_op()
        && last > taken_up(data)
    {
        set_taken_up(data, last);
    }
    // A library a change made (books moved into a new one) gets its row.
    if ran {
        crate::libraries::ensure(data, catalog);
    }
    // One file per book: photo folders an import brought, packed; their
    // loose images are then freed.
    if imported && crate::pack::pack_photo_books(data, catalog) > 0 {
        erased = true;
    }
    // What was erased for good takes its bytes along.
    if erased {
        crate::blobs::free_unused(data, catalog);
    }
    // A set renamed in the fix-up queue (or moved) is placed at once.
    if ran {
        tidy(library, data, catalog);
    }
    ran
}

/// Keeps every cosplay library in `Cosplayer / Set / variant` folders: the
/// worker's own change (a negative id), journaled and undoable like any
/// other, run after each scan. Sets it cannot place are left for the
/// fix-up queue; a tidy undone is not done again.
pub fn tidy(library: &Path, data: &Path, catalog: &mut Catalog) {
    let Ok(folders) = crate::naming::cosplay_libraries(catalog) else {
        return;
    };
    let mut kept: std::collections::HashSet<String> = catalog
        .kept_names()
        .unwrap_or_default()
        .into_iter()
        .collect();
    if let Ok(Some(a)) = Accounts::open_read_only(&data.join("accounts.db")) {
        kept.extend(a.kept_names().unwrap_or_default());
    }
    for folder in folders {
        // Variants are not chapters or volumes, whatever `#1` their names
        // have: shown by their names.
        let _ = catalog.clear_numbers_under(&folder);
        let Ok(rows) = crate::naming::tidy_rows(catalog, &folder, &kept) else {
            continue;
        };
        let steps: Vec<Step> = rows
            .iter()
            .filter(|r| r.status == crate::naming::Status::Rename)
            .map(|r| Step {
                book: Some(r.book),
                series: Some(r.series),
                from: r.from.clone(),
                to: r.to.clone(),
                photos: r.photos,
                folder: false,
                clash: false,
                skip: false,
            })
            .collect();
        if steps.is_empty() {
            continue;
        }
        let title = format!(
            "Tidy {folder}: {} into Cosplayer / Set folders",
            crate::html::plural(steps.len() as i64, "set", "sets")
        );
        let Ok(id) = catalog.new_worker_op("tidy", &title) else {
            continue;
        };
        let op = Op {
            id,
            account: None,
            by: "worker".into(),
            kind: "tidy".into(),
            payload: String::new(),
            title: title.clone(),
            control: String::new(),
            created: crate::accounts::now(),
        };
        let mut run = Run {
            library,
            data,
            catalog: &mut *catalog,
            accounts: None,
            op: &op,
            done: 0,
            total: 0,
            note: String::new(),
        };
        let result = run.moves(&Plan {
            steps,
            remove_after: None,
        });
        let (done, total) = (run.done, run.total);
        let (state, message) = match result {
            Ok(()) => ("done", String::new()),
            Err(Stop::Failed(why)) => ("failed", why),
            Err(_) => ("cancelled", String::new()),
        };
        if state == "failed" {
            log::error(
                "worker: the cosplay tidy failed",
                &[("library", &folder), ("error", &message)],
            );
        } else {
            log::info(
                "worker: cosplay tidy",
                &[("library", &folder), ("sets", &done.to_string())],
            );
        }
        let _ = catalog.set_op(id, state, done, total, &message);
        let _ = catalog.rebuild_search();
    }
}

/// Erases what the trash has kept past its keep time.
pub fn expire_trash(data: &Path, catalog: &mut Catalog) {
    let days = Accounts::open_read_only(&data.join("accounts.db"))
        .ok()
        .flatten()
        .and_then(|a| a.trash_days().ok())
        .unwrap_or(30);
    if days <= 0 {
        return;
    }
    let before = crate::accounts::now() - days * 86_400;
    let Ok(items) = catalog.trash_items() else {
        return;
    };
    let mut erased = false;
    for item in items.into_iter().filter(|i| i.at < before) {
        match erase_item(catalog, &item) {
            Ok(()) => {
                erased = true;
                log::info("worker: erased from the trash", &[("name", &item.name)]);
            }
            Err(Stop::Failed(e)) => log::error(
                "worker: cannot erase from the trash",
                &[("name", &item.name), ("error", &e)],
            ),
            Err(_) => {}
        }
    }
    if erased {
        crate::blobs::free_unused(data, catalog);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_numbers() {
        assert!(safe_name("Starfall Zero"));
        for bad in ["", ".koma-trash", "a/b", "..", " x", "x\u{7}"] {
            assert!(!safe_name(bad), "{bad:?}");
        }
        assert!(safe_path("~mirelle/sketchbooks"));
        assert!(safe_path("manga/Starfall Saga"));
        assert!(!safe_path("manga/../etc"));
        assert_eq!(
            numbered("m/Starfall v09.cbz", 2, false),
            "m/Starfall v09 (2).cbz"
        );
        assert_eq!(numbered("m/Starfall", 3, true), "m/Starfall (3)");
        assert_eq!(numbered("Set 01", 2, false), "Set 01 (2)");
    }

    #[test]
    fn cosplayer_names_follow_a_rename() {
        let s = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        // A first rename: the spelling, in lower case.
        assert_eq!(
            cosplayer_names_after(&[], "MIRELLE", "Mirelle"),
            vec![s("mirelle", "Mirelle")]
        );
        // Renamed again: what was filed under the old name follows.
        assert_eq!(
            cosplayer_names_after(&[s("mirele", "Mirelle")], "Mirelle", "Mirelle Rose"),
            vec![s("mirele", "Mirelle Rose"), s("mirelle", "Mirelle Rose")]
        );
        // Back to a spelling renamed before: it is replaced, not doubled.
        assert_eq!(
            cosplayer_names_after(&[s("mirelle", "Mirelle Rose")], "Mirelle Rose", "MIRELLE"),
            vec![s("mirelle", "MIRELLE"), s("mirelle rose", "MIRELLE")]
        );
    }
}
