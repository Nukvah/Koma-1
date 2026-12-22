//! The organise flows and adding files (docs/UI/organise, docs/UI/add):
//! Move, the naming standard, the fix-up queue, details, and the drop.
//!
//! Each is a focused page with no sidebar: back to where it was opened, a
//! title and what it acts on, a step marker, and a floating action bar at
//! the bottom with the one main action. Every flow ends in one journaled
//! change with Undo. Every form works without a script; the organise
//! script (assets/ui/organise.js) updates a plan as the choice changes,
//! counts what is ticked, and marks the fields changed. Adding files needs
//! its own script (assets/ui/add.js): it reads the drop in the browser.

use maud::{Markup, html};

use super::icons::{Icon, icon};
use super::library::plural;
use super::page::{Doc, document};
use super::{Theme, assets};
use crate::html::human_size;

// The frame every flow shares.

/// Where a flow is, in its step marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step<'a> {
    Done(&'a str),
    Now(&'a str),
    Todo(&'a str),
}

/// A flow's page.
pub struct Flow<'a> {
    pub title: &'a str,
    pub theme: Theme,
    pub follow: bool,
    /// Back to where it was opened: (href, what it is called).
    pub back: (&'a str, &'a str),
    pub heading: &'a str,
    /// What it acts on, under the heading.
    pub sub: Markup,
    pub steps: &'a [Step<'a>],
    /// Instead of steps, a line (the fix-up queue, details).
    pub aside: Option<&'a str>,
    /// The page's own scripts.
    pub head: Markup,
    pub main: Markup,
    /// The floating action bar's content.
    pub bar: Option<Markup>,
}

pub fn flow(f: Flow<'_>) -> Markup {
    let title = format!("{} · Koma-1", f.title);
    document(Doc {
        title: &title,
        theme: f.theme,
        follow: f.follow,
        head: html! {
            script type="module" src=(assets::organise_js_url()) {}
            (f.head)
        },
        body: html! {
            div class="flow" {
                header class="fl-head" {
                    a class="fl-back" href=(f.back.0) { (icon(Icon::ChevronLeft)) span { (f.back.1) } }
                    span class="fl-title" {
                        h1 { (f.heading) }
                        span class="dim" { (f.sub) }
                    }
                    @if let Some(a) = f.aside {
                        p class="fl-steps dim" { (a) }
                    } @else if !f.steps.is_empty() {
                        (steps(f.steps))
                    }
                }
                main id="main" class="fl-main" { (f.main) }
                @if let Some(bar) = f.bar {
                    div class="actions fl-bar" role="toolbar" aria-label="Actions" { (bar) }
                }
            }
        },
    })
}

fn steps(steps: &[Step<'_>]) -> Markup {
    html! {
        nav class="fl-steps" aria-label="Steps" {
            @for (i, s) in steps.iter().enumerate() {
                @if i > 0 { span class="fl-dash" aria-hidden="true" { "—" } }
                @match s {
                    Step::Done(t) => span class="fl-step done" { span class="n" { (icon(Icon::Check)) } (t) },
                    Step::Now(t) => span class="fl-step now" aria-current="step" { span class="n" { (i + 1) } (t) },
                    Step::Todo(t) => span class="fl-step" { span class="n" { (i + 1) } (t) },
                }
            }
        }
    }
}

/// A path split where it starts to differ from `was`: the part kept is
/// dimmed, the new part marked.
pub fn path_change(was: &str, now: &str) -> Markup {
    // Up to the last `/` both share.
    let mut at = 0;
    for ((i, a), b) in now.char_indices().zip(was.chars()) {
        if a != b {
            break;
        }
        if a == '/' {
            at = i + 1;
        }
    }
    let (kept, new) = now.split_at(at);
    html! {
        code class="fl-path" {
            @if !kept.is_empty() { span class="dim" { (kept) } }
            mark { (new) }
        }
    }
}

/// A new name with the parts that were not in the old one marked: words
/// and numbers it did not have (a number counts as new when written
/// otherwise, `01` for `001`), and what joins two marked words. The
/// extension is never marked.
pub fn name_change(was: &str, now: &str) -> Markup {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let old = words(was);
    let (stem, ext) = match now.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 4 && !e.contains(' ') => (s, Some(e)),
        _ => (now, None),
    };
    // Words (split at spaces), each new when a run of letters or digits
    // in it was not in the old name; what has no letters or digits (a
    // dash) is new between two new words.
    let mut words: Vec<(String, Option<bool>)> = Vec::new();
    for (i, w) in stem.split(' ').enumerate() {
        if i > 0 {
            words.push((" ".to_owned(), None));
        }
        let runs: Vec<String> = w
            .split(|c: char| !c.is_alphanumeric())
            .filter(|r| !r.is_empty())
            .map(str::to_lowercase)
            .collect();
        let new = if runs.is_empty() {
            None
        } else {
            Some(runs.iter().any(|r| !old.contains(r)))
        };
        words.push((w.to_owned(), new));
    }
    let marked: Vec<bool> = (0..words.len())
        .map(|i| match words[i].1 {
            Some(m) => m,
            None => {
                let before = words[..i].iter().rev().find_map(|w| w.1);
                let after = words[i + 1..].iter().find_map(|w| w.1);
                before == Some(true) && after == Some(true)
            }
        })
        .collect();
    let mut parts: Vec<(String, bool)> = Vec::new();
    for (i, (t, _)) in words.iter().enumerate() {
        let m = marked[i];
        match parts.last_mut() {
            Some((s, pm)) if *pm == m => s.push_str(t),
            _ => parts.push((t.clone(), m)),
        }
    }
    html! {
        code class="fl-path" {
            @for (t, m) in &parts {
                @if *m { mark { (t) } } @else { (t) }
            }
            @if let Some(e) = ext { "." (e) }
        }
    }
}

// Move.

/// A series one can move to.
pub struct Target {
    pub id: i64,
    pub name: String,
    /// Its collection, if it is in one.
    pub collection: String,
    pub books: i64,
    /// Where the books are now.
    pub here: bool,
    pub colour: &'static str,
}

/// A library to move to.
pub struct Place {
    pub folder: String,
    pub name: String,
    pub colour: &'static str,
}

/// A step of a move's plan, as shown.
pub struct PlanRow {
    pub book: Option<i64>,
    pub from: String,
    pub to: String,
    pub clash: bool,
    pub skip: bool,
}

/// What `/move` shows.
pub struct MovePage<'a> {
    pub theme: Theme,
    pub follow: bool,
    pub back: (&'a str, &'a str),
    /// "Move 3 volumes", "Move or rename Starfall".
    pub heading: &'a str,
    pub sub: &'a str,
    /// A whole series (moved, renamed or merged), else books.
    pub series: Option<i64>,
    pub books: &'a [i64],
    /// The word for a book here ("volume", "volumes").
    pub word: (&'a str, &'a str),
    pub places: &'a [Place],
    /// The library chosen.
    pub library: &'a str,
    pub collections: &'a [String],
    /// The collection chosen (`""`: none).
    pub collection: &'a str,
    /// The series' or new series' name typed.
    pub name: &'a str,
    pub query: &'a str,
    pub targets: &'a [Target],
    /// Series matching that were not listed.
    pub more: usize,
    /// The series chosen (books), or merged into (a series).
    pub to: Option<i64>,
    /// A new series was chosen (books).
    pub new: bool,
    pub plan: Option<Result<&'a [PlanRow], &'a str>>,
    pub size: u64,
    pub error: Option<&'a str>,
}

pub fn move_page(p: &MovePage<'_>) -> Markup {
    let rows = match p.plan {
        Some(Ok(rows)) => Some(rows),
        _ => None,
    };
    let moving = rows.map_or(0, |r| r.iter().filter(|r| !r.skip).count());
    let clashes = rows.map_or(0, |r| r.iter().filter(|r| r.clash).count());
    let steps = [
        Step::Done("Choose"),
        if rows.is_some() {
            Step::Done("Where to")
        } else {
            Step::Now("Where to")
        },
        if rows.is_some() {
            Step::Now("Check the plan")
        } else {
            Step::Todo("Check the plan")
        },
    ];
    let count = if p.series.is_some() {
        "the series".to_owned()
    } else {
        plural(p.books.len() as i64, p.word)
    };
    let bar = html! {
        span class="grow" {
            b { (count) }
            span class="dim" {
                " · " (p.sub)
                @if clashes > 0 { " · " (plural(clashes as i64, ("clash", "clashes"))) " decided" }
            }
        }
        a class="btn" href=(p.back.0) { "Cancel" }
        button class="btn primary" type="submit" form="apply" disabled[rows.is_none() || moving == 0] {
            @if p.series.is_some() { "Move the series" } @else { "Move " (plural(moving as i64, p.word)) }
        }
    };
    flow(Flow {
        title: p.heading,
        theme: p.theme,
        follow: p.follow,
        back: p.back,
        heading: p.heading,
        sub: html! { (p.sub) },
        steps: &steps,
        aside: None,
        head: html! {},
        main: html! {
            @if let Some(e) = p.error { div class="note danger" role="alert" { (icon(Icon::CircleAlert)) span class="grow" { (e) } } }
            div class="fl-two" {
                (where_to(p))
                (move_plan(p))
            }
        },
        bar: Some(bar),
    })
}

fn hidden_what(p: &MovePage<'_>) -> Markup {
    html! {
        @for b in p.books { input type="hidden" name="b" value=(b); }
        @if let Some(s) = p.series { input type="hidden" name="s" value=(s); }
    }
}

fn where_to(p: &MovePage<'_>) -> Markup {
    let series_mode = p.series.is_some();
    html! {
        form class="fl-card fl-where" id="where" method="get" action="/move" data-live aria-label="Where to" {
            h2 { "Where to" }
            (hidden_what(p))
            div class="pills" role="group" aria-label="Library" {
                @for l in p.places {
                    label class="pill" {
                        input type="radio" name="l" value=(l.folder) checked[l.folder == p.library] data-go;
                        span class="dot" style={ "--c:" (l.colour) } {}
                        (l.name)
                    }
                }
            }
            @if series_mode {
                label class="field" {
                    "Collection"
                    input name="c" value=(p.collection) list="collections" placeholder="None: straight in the library" autocomplete="off";
                    datalist id="collections" { @for c in p.collections { option value=(c) {} } }
                }
                label class="field" {
                    "Name"
                    input name="name" value=(p.name) required autocomplete="off";
                }
                p class="small dim" { "Or merge it into another series: its books join that series' folder." }
            } @else {
                label class="field" {
                    "Collection"
                    select name="c" data-go {
                        option value="" selected[p.collection.is_empty()] { "None (straight in the library)" }
                        @for c in p.collections {
                            option value=(c) selected[c == p.collection] { (c) }
                        }
                    }
                }
            }
            label class="field" {
                "Series"
                input type="search" name="q" value=(p.query) placeholder="Find a series" autocomplete="off" data-find;
            }
            div class="fl-targets" id="targets" data-live-part {
                @if series_mode {
                    label class="fl-target" {
                        input type="radio" name="into" value="" checked[p.to.is_none()] data-go;
                        span class="grow" { b { "Keep it a series of its own" } span class="dim" { "Moved or renamed as above" } }
                    }
                }
                @for t in p.targets {
                    label class="fl-target" {
                        @if series_mode {
                            input type="radio" name="into" value=(t.id) checked[p.to == Some(t.id)] disabled[t.here] data-go;
                        } @else {
                            input type="radio" name="to" value=(t.id) checked[p.to == Some(t.id)] data-go;
                        }
                        span class="fl-thumb" style={ "--c:" (t.colour) } {}
                        span class="grow" {
                            b { (t.name) }
                            span class="dim" {
                                @if !t.collection.is_empty() { (t.collection) " · " }
                                (plural(t.books, p.word))
                                @if t.here { " · where " @if series_mode { "it is" } @else { "they are" } " now" }
                            }
                        }
                    }
                }
                @if p.targets.is_empty() {
                    p class="small dim" { "No series here" @if !p.query.is_empty() { " matches “" (p.query) "”" } "." }
                }
                @if p.more > 0 {
                    p class="small dim" { (p.more) " more: type a few letters of the name." }
                }
                @if !series_mode {
                    label class="fl-target new" {
                        input type="radio" name="to" value="new" checked[p.new] data-go;
                        span class="grow" {
                            "New series named"
                            input name="name" value=(p.name) aria-label="New series name" autocomplete="off" data-pick="new";
                        }
                    }
                }
            }
            noscript { button class="btn" type="submit" { "Show the plan" } }
        }
    }
}

fn move_plan(p: &MovePage<'_>) -> Markup {
    html! {
        section class="fl-card fl-plan" id="plan" data-live-part aria-label="The plan" {
            div class="fl-plan-head" {
                h2 { "The plan " span class="dim" { "· a dry run, nothing has moved yet" } }
                @if let Some(Ok(rows)) = p.plan {
                    span class="dim small" {
                        (plural(rows.len() as i64, ("file", "files")))
                        @if p.size > 0 { " · " (human_size(p.size)) }
                        " · same drive, moved not copied"
                    }
                }
            }
            @match p.plan {
                None => {
                    p class="dim" { "Pick where they go: the plan shows every file's place now and after, before anything changes." }
                }
                Some(Err(e)) => {
                    div class="note warn" { (icon(Icon::TriangleAlert)) span class="grow" { (e) } }
                }
                Some(Ok(rows)) => {
                    form id="apply" method="post" action="/move" {
                        (hidden_what(p))
                        input type="hidden" name="l" value=(p.library);
                        input type="hidden" name="c" value=(p.collection);
                        input type="hidden" name="name" value=(p.name);
                        @if let Some(to) = p.to {
                            input type="hidden" name=(if p.series.is_some() { "into" } else { "to" }) value=(to);
                        }
                        @if rows.is_empty() {
                            p class="dim" { "Nothing to move: " @if p.series.is_some() { "it is" } @else { "they are" } " there already." }
                        } @else {
                            div class="fl-cols" aria-hidden="true" { span { "Now" } span {} span { "After" } }
                        }
                        @for (i, r) in rows.iter().enumerate() {
                            div class={ "fl-row" @if r.clash { " clash" } } data-from=(r.from) data-to=(r.to) {
                                div class="fl-move" {
                                    code class="fl-path" { (r.from) }
                                    span class="fl-arrow" { "→" }
                                    (path_change(&r.from, &r.to))
                                }
                                @if r.clash {
                                    div class="fl-clash" {
                                        span { b { "A file of that name is already there." } " Choose for this one:" }
                                        @if let Some(b) = r.book {
                                            label { input type="radio" name={ "clash" (i) } value="keep" checked[!r.skip]; "Keep both, as " code { (r.to.rsplit('/').next().unwrap_or(&r.to)) } }
                                            label { input type="radio" name={ "clash" (i) } value="skip" checked[r.skip] data-skip=(b); "Skip this file" }
                                            @if r.skip { input type="hidden" name="skip" value=(b); }
                                        } @else {
                                            span { "It is named with “(2)”." }
                                        }
                                    }
                                }
                            }
                        }
                        p class="small dim fl-foot" { "Progress, details and edits go with the books. One journaled change: Undo stays on the series page and in Jobs while the files are as it leaves them." }
                    }
                }
            }
        }
    }
}

// Moving many at once (picked on a library page).

/// What `/many/move` shows.
pub struct ManyMovePage<'a> {
    pub theme: Theme,
    pub follow: bool,
    pub back: (&'a str, &'a str),
    pub heading: &'a str,
    pub sub: &'a str,
    /// What was picked, as a query (`l=…&c=…&s=…`), kept by both forms.
    pub picked: &'a str,
    /// The library's words: (collection, series).
    pub words: ((&'a str, &'a str), (&'a str, &'a str)),
    /// Renaming one collection: its name now.
    pub rename: Option<&'a str>,
    pub places: &'a [Place],
    /// The library chosen.
    pub library: &'a str,
    /// Into one collection (`into`), else each keeps its own.
    pub together: bool,
    pub into: &'a str,
    pub collections: &'a [String],
    /// What the plan says beside its rows: collections that meet.
    pub notes: &'a [String],
    pub plan: Option<Result<&'a [PlanRow], &'a str>>,
    /// The plan moves files, not folders (a cosplayer renamed: the
    /// cosplayer in each file's name changes too).
    pub files: bool,
    /// A cosplayer renamed into another's name: that cosplayer.
    pub merge_into: Option<&'a str>,
    /// Series moved, and their bytes.
    pub series: usize,
    pub size: u64,
    pub error: Option<&'a str>,
}

pub fn many_move_page(p: &ManyMovePage<'_>) -> Markup {
    let rows = match p.plan {
        Some(Ok(rows)) => Some(rows),
        _ => None,
    };
    let moving = rows.map_or(0, <[PlanRow]>::len);
    let steps = [
        Step::Done("Pick"),
        if rows.is_some() {
            Step::Done("Where to")
        } else {
            Step::Now("Where to")
        },
        if rows.is_some() {
            Step::Now("Check the plan")
        } else {
            Step::Todo("Check the plan")
        },
    ];
    let (cw, sw) = p.words;
    let bar = html! {
        span class="grow" {
            b { (plural(p.series as i64, sw)) }
            span class="dim" { " · " (p.sub) @if p.size > 0 { " · " (human_size(p.size)) } }
        }
        a class="btn" href=(p.back.0) { "Cancel" }
        button class="btn primary" type="submit" form="apply" disabled[rows.is_none() || moving == 0] {
            @if let Some(m) = p.merge_into { "Merge into " (m) }
            @else if p.rename.is_some() { "Rename the " (cw.0) } @else { "Move " (plural(moving as i64, sw)) }
        }
    };
    let where_to = html! {
        form class="fl-card fl-where" id="where" method="get" action="/many/move" data-live aria-label="Where to" {
            (hidden_query(p.picked))
            @if let Some(old) = p.rename {
                h2 { "New name" }
                input type="hidden" name="rename" value="1";
                input type="hidden" name="to" value=(p.library);
                input type="hidden" name="how" value="into";
                label class="field" {
                    "The " (cw.0) " " b { (old) } " becomes"
                    input name="into" value=(p.into) required autocomplete="off" data-live-text;
                }
                @if p.files {
                    p class="small dim" { "A name another " (cw.0) " has (capitals aside) merges the two. The " (cw.0) " in each file name changes too, and the old spelling is remembered: files added later as " (old) " go to the new name." }
                } @else {
                    p class="small dim" { "Its folder gets the new name; every " (sw.0) " in it goes along. A name another " (cw.0) " has puts them together." }
                }
            } @else {
                h2 { "Where to" }
                div class="pills" role="group" aria-label="Library" {
                    @for l in p.places {
                        label class="pill" {
                            input type="radio" name="to" value=(l.folder) checked[l.folder == p.library] data-go;
                            span class="dot" style={ "--c:" (l.colour) } {}
                            (l.name)
                        }
                    }
                }
                fieldset class="fl-how" {
                    legend { (capital(cw.1)) }
                    label class="fl-target" {
                        input type="radio" name="how" value="keep" checked[!p.together] data-go;
                        span class="grow" { b { "Stay " (cw.1) } span class="dim" { "Each " (sw.0) " keeps the " (cw.0) " it is in, or none" } }
                    }
                    label class="fl-target" {
                        input type="radio" name="how" value="into" checked[p.together] data-go;
                        span class="grow" {
                            b { "All into one " (cw.0) }
                            input name="into" value=(p.into) list="collections" placeholder={ "Empty: no " (cw.0) } aria-label={ "Which " (cw.0) } autocomplete="off" data-pick="into";
                        }
                    }
                    datalist id="collections" { @for c in p.collections { option value=(c) {} } }
                }
            }
            noscript { button class="btn" type="submit" { "Show the plan" } }
        }
    };
    let plan = html! {
        section class="fl-card fl-plan" id="plan" data-live-part aria-label="The plan" {
            div class="fl-plan-head" {
                h2 { "The plan " span class="dim" { "· a dry run, nothing has moved yet" } }
                @if let Some(rows) = rows {
                    @if p.files {
                        span class="dim small" { (plural(rows.len() as i64, ("file", "files"))) " · each moved and renamed" }
                    } @else {
                        span class="dim small" { (plural(rows.len() as i64, ("folder", "folders"))) " · moved whole, with every file in them" }
                    }
                }
            }
            @match p.plan {
                None => {
                    p class="dim" { "Pick where they go: the plan shows each folder's place now and after, before anything changes." }
                }
                Some(Err(e)) => {
                    div class="note warn" { (icon(Icon::TriangleAlert)) span class="grow" { (e) } }
                }
                Some(Ok(rows)) => {
                    form id="apply" method="post" action="/many/move" {
                        (hidden_query(p.picked))
                        input type="hidden" name="to" value=(p.library);
                        input type="hidden" name="how" value=(if p.together { "into" } else { "keep" });
                        input type="hidden" name="into" value=(p.into);
                        @if p.rename.is_some() { input type="hidden" name="rename" value="1"; }
                        @for n in p.notes {
                            div class="note info" { (icon(Icon::Info)) span class="grow" { (n) } }
                        }
                        @if rows.is_empty() {
                            p class="dim" { "Nothing to move: they are there already." }
                        } @else {
                            div class="fl-cols" aria-hidden="true" { span { "Now" } span {} span { "After" } }
                        }
                        @for r in rows {
                            div class={ "fl-row" @if r.clash { " clash" } } data-from=(r.from) data-to=(r.to) {
                                div class="fl-move" {
                                    code class="fl-path" { (r.from) @if !p.files { "/" } }
                                    span class="fl-arrow" { "→" }
                                    (path_change(&r.from, &r.to))
                                }
                                @if r.clash {
                                    div class="fl-clash" {
                                        @if p.files {
                                            span { b { "A file of that name is already there." } " This one is named with “(2)”." }
                                        } @else {
                                            span { b { "A folder of that name is already there." } " This one is named with “(2)”: merge them after, from its page, if they are the same." }
                                        }
                                    }
                                }
                            }
                        }
                        p class="small dim fl-foot" { "Reading progress, details and edits go with the books. One journaled change: Undo stays in Jobs while the " (if p.files { "files" } else { "folders" }) " are as it leaves them." }
                    }
                }
            }
        }
    };
    flow(Flow {
        title: p.heading,
        theme: p.theme,
        follow: p.follow,
        back: p.back,
        heading: p.heading,
        sub: html! { (p.sub) },
        steps: &steps,
        aside: None,
        head: html! {},
        main: html! {
            @if let Some(e) = p.error { div class="note danger" role="alert" { (icon(Icon::CircleAlert)) span class="grow" { (e) } } }
            div class="fl-two" { (where_to) (plan) }
        },
        bar: Some(bar),
    })
}

// The naming standard.

/// A row of a naming plan, as shown.
pub struct NameRow<'a> {
    pub book: i64,
    pub from: &'a str,
    pub to: &'a str,
    /// Why it goes to the fix-up queue.
    pub fixup: Option<&'a str>,
}

pub struct NamingPage<'a> {
    pub theme: Theme,
    pub follow: bool,
    pub back: (&'a str, &'a str),
    pub name: &'a str,
    /// "Webtoon · 61 books".
    pub sub: &'a str,
    /// `s=4`, `s=4&s=9` or `l=manga` (a query), for the form and the
    /// fix-up link.
    pub scope: &'a str,
    pub cosplay: bool,
    pub renames: &'a [NameRow<'a>],
    pub same: &'a [NameRow<'a>],
    pub fixups: &'a [NameRow<'a>],
    /// The widest number, for the note on padding.
    pub widest: Option<String>,
}

pub fn naming_page(p: &NamingPage<'_>) -> Markup {
    let n = p.renames.len();
    let heading = format!("Naming · {}", p.name);
    let fixup_url = format!("/fixup?{}", p.scope);
    let steps = [Step::Now("Check the plan"), Step::Todo("Rename")];
    let bar = html! {
        span class="grow" {
            @if p.cosplay {
                b { "Kept tidy by the worker" } span class="dim" { " · no plan to apply" }
            } @else {
                b data-ticked=(n) { (n) " of " (n) " renames ticked" }
                span class="dim" { " · one journaled change with Undo" }
            }
        }
        @if !p.fixups.is_empty() {
            a class="btn" href=(fixup_url) { "Fix-up queue · " (p.fixups.len()) }
        }
        @if !p.cosplay {
            button class="btn primary" type="submit" form="rename" disabled[n == 0] {
                "Rename " (plural(n as i64, ("file", "files")))
            }
        }
    };
    flow(Flow {
        title: &heading,
        theme: p.theme,
        follow: p.follow,
        back: p.back,
        heading: &heading,
        sub: html! { (p.sub) },
        steps: &steps,
        aside: None,
        head: html! {},
        main: html! {
            section class="fl-card fl-standard" {
                span class="grow" {
                    h2 { "The standard" }
                    @if p.cosplay {
                        code class="fl-std" { "Cosplayer / Set / variant" }
                        span class="dim" { "In a cosplay library the worker keeps sets tidy by itself, after each scan: every set in a folder of its cosplayer, keeping its own name. Each tidy is in Jobs with Undo. Sets with no cosplayer in their name wait in the fix-up queue." }
                    } @else {
                        code class="fl-std" { "(Event) [Circle (Author)] Series - Ch. 003 [EN].cbz" }
                        span class="dim" {
                            "Each part only when known, from the book's details or else the series' other books. Numbers padded to the series' largest"
                            @if let Some(w) = &p.widest { " (" (w) " here)" }
                            ". Only the file name changes: the folder is the series."
                        }
                    }
                }
                div class="fl-counts" {
                    span class="pill" { b { (n) } " to rename" }
                    span class="pill" { b { (p.same.len()) } " already named" }
                    span class="pill" { b { (p.fixups.len()) } " for the fix-up queue" }
                }
            }
            form class="fl-card fl-names" id="rename" method="post" action="/naming" aria-label="Rename plan" data-ticks {
                (hidden_query(p.scope))
                div class="fl-plan-head" {
                    h2 { "The plan " span class="dim" { "· a dry run" @if !p.cosplay && n > 0 { ", every row ticked" } } }
                    @if !p.cosplay && n > 1 {
                        label class="check" { input type="checkbox" checked data-all; "All " (n) }
                    }
                }
                @if n + p.fixups.len() == 0 {
                    p class="dim" { "Every name is right already." }
                }
                @if n > 0 {
                    div class="fl-cols names" aria-hidden="true" { span {} span { "Now" } span {} span { "New name" } }
                }
                @for r in p.renames {
                    @let old = r.from.rsplit('/').next().unwrap_or(r.from);
                    @let new = r.to.rsplit('/').next().unwrap_or(r.to);
                    label class="fl-name" data-from=(r.from) data-to=(r.to) {
                        @if p.cosplay {
                            span class="fl-tick" { (icon(Icon::FolderInput)) }
                        } @else {
                            input type="checkbox" name="b" value=(r.book) checked aria-label={ "Rename " (old) };
                        }
                        code class="fl-path" { (old) }
                        span class="fl-arrow" { "→" }
                        @if p.cosplay { (path_change(r.from, r.to)) } @else { (name_change(old, new)) }
                    }
                }
                @if !p.same.is_empty() {
                    details class="fl-same" {
                        summary { (icon(Icon::Check)) (plural(p.same.len() as i64, ("file", "files"))) " already named" }
                        @for r in p.same {
                            div class="fl-name same" { span class="fl-tick" { (icon(Icon::Check)) } code class="fl-path" { (r.from.rsplit('/').next().unwrap_or(r.from)) } }
                        }
                    }
                }
                @if !p.fixups.is_empty() {
                    p class="eyebrow" { "Not renamed: to the fix-up queue" }
                    @for r in p.fixups {
                        div class="fl-fix" data-from=(r.from) {
                            span class="fl-warn" { "!" }
                            span class="grow" {
                                code class="fl-path" { (r.from.rsplit('/').next().unwrap_or(r.from)) }
                                span class="dim" { (capital(r.fixup.unwrap_or_default())) }
                            }
                            a class="btn" href={ "/fixup?b=" (r.book) } { "Fix up" }
                        }
                    }
                }
            }
            p class="small dim" { "What a rename writes is also kept as each book's details, so a later scan reads the same." }
        },
        bar: Some(bar),
    })
}

/// A query's pairs as hidden fields.
fn hidden_query(q: &str) -> Markup {
    html! {
        @for pair in q.split('&').filter(|p| !p.is_empty()) {
            @let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            input type="hidden" name=(k) value=(crate::serve::percent_decode(v).unwrap_or_default());
        }
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

// The fix-up queue.

/// Why a file waits in the fix-up queue, as its filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NoNumber,
    SameName,
    NoCosplayer,
    Other,
}

impl Why {
    pub const ALL: [Why; 4] = [Why::NoNumber, Why::SameName, Why::NoCosplayer, Why::Other];

    /// From the plan's reason ([`crate::naming::Status::Fixup`]).
    pub fn of(reason: &str) -> Why {
        if reason.starts_with("no number") {
            Why::NoNumber
        } else if reason.starts_with("another file") {
            Why::SameName
        } else if reason.starts_with("no cosplayer") {
            Why::NoCosplayer
        } else {
            Why::Other
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Why::NoNumber => "number",
            Why::SameName => "same",
            Why::NoCosplayer => "cosplayer",
            Why::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Why::NoNumber => "No number",
            Why::SameName => "Same name",
            Why::NoCosplayer => "No cosplayer",
            Why::Other => "Other",
        }
    }
}

/// A file in the fix-up queue.
pub struct FixCard {
    pub book: i64,
    /// Its path in the library.
    pub path: String,
    /// Where it is: "Manga / Starfall".
    pub place: String,
    pub reason: String,
    pub why: Why,
    pub cosplay: bool,
    /// Manga and comics: series, kind (`chapter`, `volume` or ``), number,
    /// author, circle. Cosplay: cosplayer, set, variant, circle.
    pub fields: Vec<(&'static str, &'static str, String)>,
    /// The name it will get, with the missing part as `__`.
    pub will_be: String,
}

pub struct FixupPage<'a> {
    pub theme: Theme,
    pub follow: bool,
    pub back: (&'a str, &'a str),
    pub cards: &'a [FixCard],
    /// How many wait for each reason, before the filter.
    pub counts: &'a [(Why, usize)],
    pub why: Option<Why>,
    /// The query that narrows it (`s=4`), kept by the filter.
    pub scope: &'a str,
    pub naming: Option<&'a str>,
    pub note: Option<crate::ui::series::Note>,
}

pub fn fixup_page(p: &FixupPage<'_>) -> Markup {
    let all: usize = p.counts.iter().map(|c| c.1).sum();
    let url = |why: Option<Why>| {
        let mut q: Vec<String> = Vec::new();
        if !p.scope.is_empty() {
            q.push(p.scope.to_owned());
        }
        if let Some(w) = why {
            q.push(format!("why={}", w.key()));
        }
        if q.is_empty() {
            "/fixup".to_owned()
        } else {
            format!("/fixup?{}", q.join("&"))
        }
    };
    let bar = html! {
        span class="grow" { b { (all) " to fix up" } span class="dim" { " · in libraries you organise" } }
        @if let Some(n) = p.naming { a class="btn" href=(n) { "Back to naming" } }
    };
    flow(Flow {
        title: "Fix-up queue",
        theme: p.theme,
        follow: p.follow,
        back: p.back,
        heading: "Fix-up queue",
        sub: html! { "What can't be named safely" },
        steps: &[],
        aside: Some("Each answer is its own change, with Undo"),
        head: html! {},
        main: html! {
            @if let Some(n) = &p.note { (crate::ui::series::note(n)) }
            p class="fl-lead dim" { "Files Koma-1 can't name safely by itself. Each shows what was read from it as fields to fill in, and the name it would get. Your answers are kept as the book's details. “Keep the name it has” takes it out of the queue until the file changes." }
            @if all > 0 {
                div class="pills" role="group" aria-label="Filter" {
                    a class="pill" href=(url(None)) aria-current=[p.why.is_none().then_some("true")] { "All " span class="n" { (all) } }
                    @for (w, n) in p.counts {
                        @if *n > 0 {
                            a class="pill" href=(url(Some(*w))) aria-current=[(p.why == Some(*w)).then_some("true")] { (w.label()) " " span class="n" { (n) } }
                        }
                    }
                }
            }
            @if p.cards.is_empty() {
                (crate::ui::parts::state(crate::ui::parts::State {
                    tone: crate::ui::parts::Tone::Done,
                    place: "Fix-up queue · clear",
                    icon: Icon::CircleCheck,
                    title: "Nothing to fix up",
                    text: html! { "Every file can be named by itself." },
                    next: html! { a class="btn" href=(p.back.0) { "Back" } },
                }))
            }
            @for c in p.cards { (fix_card(c)) }
        },
        bar: Some(bar),
    })
}

fn fix_card(c: &FixCard) -> Markup {
    let file = c.path.rsplit('/').next().unwrap_or(&c.path);
    html! {
        form class="fl-card fl-fixcard" method="post" action="/fixup" data-path=(c.path) {
            input type="hidden" name="b" value=(c.book);
            input type="hidden" name="kind_of" value=(if c.cosplay { "cosplay" } else { "manga" });
            div class="fl-fixhead" {
                span class="fl-warn" { "!" }
                span class="grow" { code class="fl-path" { (file) } span class="dim" { (c.place) } }
                span class="pill warn" { (capital(&c.reason)) }
            }
            div class="fl-fields" {
                @for (name, label, value) in &c.fields {
                    @let needed = matches!((c.why, *name), (Why::NoNumber, "number") | (Why::NoCosplayer, "cosplayer"));
                    label class={ "field" @if needed { " needed" } } {
                        (label)
                        @if *name == "series" {
                            input value=(value) disabled;
                        } @else if *name == "kind" {
                            select name="kind" {
                                option value="" selected[value.is_empty()] { "—" }
                                option value="chapter" selected[value == "chapter"] { "Chapter" }
                                option value="volume" selected[value == "volume"] { "Volume" }
                            }
                        } @else {
                            input name=(name) value=(value) autocomplete="off"
                                placeholder=(match *name { "number" => "e.g. 61.5", "cosplayer" => "Who is in it", "variant" => "optional", _ => "" })
                                required[*name == "cosplayer" || *name == "set"];
                        }
                    }
                }
            }
            div class="fl-fixfoot" {
                span class="dim small" { "Will be named" }
                code class="fl-path grow" { (blanks(&c.will_be)) }
                button class="btn" type="submit" name="action" value="keep" formnovalidate { "Keep the name it has" }
                button class="btn primary" type="submit" name="action" value="rename" { "Save and rename" }
            }
        }
    }
}

/// A name with its missing parts (`__`) marked.
fn blanks(name: &str) -> Markup {
    let parts: Vec<&str> = name.split("__").collect();
    html! {
        @for (i, p) in parts.iter().enumerate() {
            @if i > 0 { mark class="warn" { "__" } }
            (p)
        }
    }
}

// Details.

/// A book in the details flow.
pub struct DetailBook {
    pub id: i64,
    pub label: String,
    /// Its cover's URL and colour.
    pub cover: Option<crate::copies::Src>,
    pub colour: Option<String>,
    pub pages: i64,
    pub size: u64,
    pub format: String,
}

/// A field of the details form: its name, label, the value every book
/// shares (`None`: mixed), and the values when mixed.
pub struct DetailField<'a> {
    pub name: &'static str,
    pub label: &'static str,
    pub value: Option<String>,
    pub mixed: &'a str,
}

pub struct DetailsPage<'a> {
    pub theme: Theme,
    pub follow: bool,
    pub back: (&'a str, &'a str),
    pub heading: &'a str,
    pub sub: &'a str,
    pub books: &'a [DetailBook],
    pub series: &'a str,
    pub fields: &'a [DetailField<'a>],
    /// Variants of a cosplay set: the cosplay fields (Cosplayer,
    /// Photographer / Publisher, Set, Variant, …) instead of a book's.
    pub cosplay: bool,
    /// The books' names, which a cosplay variant's fields are read from.
    pub names: &'a [String],
    /// A cosplay library's cosplayers, offered as the Cosplayer is typed.
    pub cosplayers: &'a [String],
    /// One book: its first pages, for its cover: (number from 1, URL).
    pub pages: &'a [(i64, crate::copies::Src)],
    pub cover: i64,
}

/// One book's cover: large, what it was, and the button that opens the
/// pages in their own window to choose another. The choice is a field of
/// the details form, saved with them.
fn cover_picker(p: &DetailsPage<'_>, b: &DetailBook) -> Markup {
    let what = if p.cosplay {
        ("photo", "photos")
    } else {
        ("page", "pages")
    };
    let total = b.pages.max(p.pages.len() as i64);
    let first = if p.cosplay {
        "Back to the first photo"
    } else {
        "Back to the first page"
    };
    html! {
        div class="fl-cvhero" data-field="cover" data-of=(total) data-what=(what.0) {
            h2 class="fl-label fl-cvtitle" { "Cover" }
            button class="fl-cvbig" type="button" data-cover-open aria-label="Replace cover"
                style=[b.colour.as_ref().map(|c| format!("--c:{c}"))] {
                @if let Some(u) = &b.cover {
                    picture class="av" data-cover-was { (super::library::avif_source(u)) img src=(u.url) alt=""; }
                }
                img class="fl-cvnew" alt="" data-cover-img hidden;
            }
            div class="fl-cvfacts" {
                span class="tag fl-cvtag" data-cover-tag hidden { "New cover · not saved" }
                h2 data-cover-text { (capital(what.0)) " " (p.cover) " of " (total) }
                span class="dim small" data-cover-was-text {
                    @if p.cover == 1 { "The first " (what.0) "." } @else { "Chosen in Koma-1, not the first " (what.0) "." }
                }
                dl class="fl-facts" {
                    dt { "Shown on" } dd { "the library, the series, search and the reader's end page" }
                    dt { "The files" } dd { "not changed: the choice is kept in Koma-1" }
                }
                div class="fl-cvbtns" {
                    button class="btn" type="button" data-cover-open { (icon(Icon::Images)) "Replace cover" }
                    button class="btn quiet" type="button" data-cover-first hidden[p.cover == 1] { (icon(Icon::Undo)) (first) }
                }
            }
            input type="hidden" name="was_cover" value=(p.cover);
            dialog class="fl-cvwin" aria-labelledby="cvwin-title" {
                div class="fl-cvwin-head" {
                    span class="grow" {
                        h2 id="cvwin-title" { "Choose a cover" }
                        span class="dim small" {
                            (plural(total, what)) " · click one, or use the arrow keys and Enter"
                            @if (p.pages.len() as i64) < total { " · the first " (p.pages.len()) " shown" }
                        }
                    }
                    button class="btn quiet" type="button" data-cover-cancel aria-label="Close" { (icon(Icon::X)) }
                }
                div class="fl-pagegrid" {
                    @for (n, url) in p.pages {
                        label class=[(*n == p.cover).then_some("was")] {
                            input type="radio" name="cover" value=(n) checked[*n == p.cover];
                            picture class="av" {
                                (super::library::avif_source(url))
                                img src=(url.url) alt={ (capital(what.0)) " " (n) } loading="lazy" decoding="async";
                            }
                            span class="small" { (n) }
                        }
                    }
                }
                div class="fl-cvwin-foot" {
                    button class="btn quiet" type="button" data-cover-first-pick { (icon(Icon::Undo)) "First " (what.0) }
                    span class="grow" {}
                    button class="btn" type="button" data-cover-cancel { "Cancel" }
                    button class="btn primary" type="button" data-cover-use { "Use " (what.0) " " span data-cover-n { (p.cover) } }
                }
            }
        }
    }
}

pub fn details_page(p: &DetailsPage<'_>) -> Markup {
    let many = p.books.len() > 1;
    let field = |name: &str| p.fields.iter().find(|f| f.name == name);
    let bar = html! {
        span class="grow" {
            b data-changed { "Nothing changed yet" }
            span class="dim" { " · on " (plural(p.books.len() as i64, ("book", "books"))) }
        }
        a class="btn" href=(p.back.0) { "Discard" }
        button class="btn primary" type="submit" form="details" { "Save details" }
    };
    let total: u64 = p.books.iter().map(|b| b.size).sum();
    let pages: Vec<String> = p.books.iter().map(|b| b.pages.to_string()).collect();
    let mut formats: Vec<&str> = p.books.iter().map(|b| b.format.as_str()).collect();
    formats.dedup();
    flow(Flow {
        title: p.heading,
        theme: p.theme,
        follow: p.follow,
        back: p.back,
        heading: p.heading,
        sub: html! { (p.sub) },
        steps: &[],
        aside: Some(match (many, p.cosplay) {
            (true, _) => "Opened from select mode",
            (false, true) => "One variant",
            (false, false) => "One book",
        }),
        head: html! {},
        main: html! {
            form id="details" class="fl-two" method="post" action="/details" data-changes {
                @for b in p.books { input type="hidden" name="b" value=(b.id); }
                section class="fl-card fl-covers" aria-label="Covers" {
                    @if let (false, Some(b)) = (many || p.pages.is_empty(), p.books.first()) {
                        (cover_picker(p, b))
                    } @else {
                        h2 { @if many { "Covers" } @else { "Cover" } }
                        div class="fl-coverrow" {
                            @for b in p.books.iter().take(6) {
                                div class="fl-cover" {
                                    span class="fl-coverimg" style=[b.colour.as_ref().map(|c| format!("--c:{c}"))] {
                                        @if let Some(u) = &b.cover {
                                            picture class="av" { (super::library::avif_source(u)) img src=(u.url) alt="" loading="lazy"; }
                                        }
                                    }
                                    span class="dim small" { (b.label) }
                                }
                            }
                            @if p.books.len() > 6 { span class="dim small" { "and " (p.books.len() - 6) " more" } }
                        }
                        @if many { p class="small dim" { "A cover is chosen one book at a time." } }
                    }
                    h2 { "Read from the files" }
                    dl class="fl-facts" {
                        @if p.cosplay && !many {
                            @if let Some(n) = p.names.first() { dt { "File name" } dd class="mono" { (n) } }
                        }
                        dt { @if p.cosplay { "Photos" } @else { "Pages" } } dd { (pages.join(" · ")) }
                        dt { "Files" } dd { (formats.join(", ")) " · " (human_size(total)) @if many { " together" } }
                    }
                }
                section class="fl-card fl-fields-card" aria-label="Details" {
                    div class="fl-plan-head" {
                        h2 { "Details" }
                        @if many { span class="dim small" { "A field shown as mixed keeps each book's own value unless you type in it." } }
                    }
                    @if p.cosplay { (cosplay_grid(p)) } @else {
                    div class="fl-grid" {
                        @if let Some(f) = field("title") { (text_field(f, "")) }
                        label class="field" { "Series" input value=(p.series) disabled; small { "Moving a book to another series is Move." } }
                        div class="field" {
                            "Number and kind"
                            div class="fl-numkind" {
                                @if many {
                                    input value="" placeholder=(field("number").map_or("", |f| f.mixed)) disabled aria-label="Number";
                                    input type="hidden" name="number" value="\u{1}mixed";
                                    input type="hidden" name="was_number" value="\u{1}mixed";
                                } @else if let Some(f) = field("number") {
                                    @let v = f.value.clone().unwrap_or_default();
                                    input name="number" value=(v) inputmode="decimal" aria-label="Number" data-was=(v);
                                    input type="hidden" name="was_number" value=(v);
                                }
                                @if let Some(f) = field("kind") { (kind_switch(f)) }
                            }
                            @if many { small { "Numbers are set one book at a time." } }
                        }
                        @if let Some(f) = field("authors") { (list_field(f)) }
                        @if let Some(f) = field("publishers") { (text_field(f, "")) }
                        @if let Some(f) = field("language") { (text_field(f, "EN")) }
                        @if let Some(f) = field("genres") { (list_field(f)) }
                        @if let Some(f) = field("tags") { (list_field(f)) }
                        @if let Some(f) = field("summary") {
                            label class="field wide" data-field="summary" {
                                span class="fl-label" { "Summary" span class="tag changed" { "changed" } }
                                textarea name="summary" rows="4" placeholder=[f.value.is_none().then_some("Mixed — each keeps its own")] data-was=(f.value.clone().unwrap_or_default()) { (f.value.clone().unwrap_or_default()) }
                                (was(f))
                            }
                        }
                        @if let Some(f) = field("year") { (text_field(f, "Year")) }
                        @if let Some(f) = field("direction") { (direction_field(f)) }
                    }
                    }
                    p class="small dim" { "Saved in the catalogue: every page shows it at once, and a scan keeps it over what the files say. The archives themselves are never rewritten; a takeout writes the details into its " code { "metadata.json" } "." }
                }
            }
        },
        bar: Some(bar),
    })
}

/// The fields of a cosplay set's variants. The cosplayer, the set, the
/// photographer and the variant are its files' names: changed, the
/// variants are renamed, and the tidy files them under the cosplayer and
/// set they name (a cosplayer left with no set is gone from the library).
fn cosplay_grid(p: &DetailsPage<'_>) -> Markup {
    let field = |name: &str| p.fields.iter().find(|f| f.name == name);
    html! {
        div class="fl-grid" {
            @if let Some(f) = field("authors") { (list_field_listed(f, "", "Pick one of the library's cosplayers, or type a new name. Several for a group set. The set moves to the first.", "cosplayers")) }
            @if let Some(f) = field("publishers") { (text_field_with(f, "", "From the [brackets] in the file name.")) }
            @if let Some(f) = field("set") { (text_field_with(f, "", "Renamed, the set's variants are renamed with it.")) }
            @if let Some(f) = field("title") { (text_field_with(f, "None", "Optional: what sets this variant apart from the rest of the set.")) }
            @if let Some(f) = field("characters") { (list_field_with(f, "", "Who is cosplayed. Search finds sets by them.")) }
            @if let Some(f) = field("works") { (list_field_with(f, "", "The game, anime or show the costume comes from.")) }
            @if let Some(f) = field("tags") { div class="wide" { (list_field(f)) } }
            @if let Some(f) = field("summary") {
                label class="field wide" data-field="summary" {
                    span class="fl-label" { "Summary" span class="tag changed" { "changed" } }
                    textarea name="summary" rows="4" placeholder=[f.value.is_none().then_some("Mixed — each keeps its own")] data-was=(f.value.clone().unwrap_or_default()) { (f.value.clone().unwrap_or_default()) }
                    (was(f))
                }
            }
            @if let Some(f) = field("year") { div class="wide" { (text_field(f, "Year")) } }
        }
        datalist id="cosplayers" {
            @for c in p.cosplayers { option value=(c) {} }
        }
    }
}

/// What a field was, sent back to tell a change from no change.
fn was(f: &DetailField<'_>) -> Markup {
    html! { input type="hidden" name={ "was_" (f.name) } value=(f.value.as_deref().unwrap_or("\u{1}mixed")); }
}

fn text_field(f: &DetailField<'_>, placeholder: &str) -> Markup {
    text_field_with(f, placeholder, "")
}

/// A text field with a hint under it.
fn text_field_with(f: &DetailField<'_>, placeholder: &str, hint: &str) -> Markup {
    let ph = if f.value.is_none() {
        "Mixed — each keeps its own"
    } else {
        placeholder
    };
    html! {
        label class="field" data-field=(f.name) {
            span class="fl-label" { (f.label) span class="tag changed" { "changed" } }
            input name=(f.name) value=(f.value.clone().unwrap_or_default()) placeholder=(ph) autocomplete="off" data-was=(f.value.clone().unwrap_or_default());
            @if f.value.is_none() && !f.mixed.is_empty() { small { "Mixed: " (f.mixed) } }
            @else if !hint.is_empty() { small { (hint) } }
            (was(f))
        }
    }
}

/// A list (authors, genres, tags): names separated by commas, which the
/// script shows as chips.
fn list_field(f: &DetailField<'_>) -> Markup {
    list_field_with(f, "", "Separate names with commas.")
}

/// A list field with its own placeholder and hint.
fn list_field_with(f: &DetailField<'_>, placeholder: &str, hint: &str) -> Markup {
    list_field_listed(f, placeholder, hint, "")
}

/// A list field whose names are offered from the `<datalist>` `list`
/// (none: empty).
fn list_field_listed(f: &DetailField<'_>, placeholder: &str, hint: &str, list: &str) -> Markup {
    let ph = if f.value.is_none() {
        "Mixed — each keeps its own"
    } else if placeholder.is_empty() {
        "Add…"
    } else {
        placeholder
    };
    html! {
        label class="field" data-field=(f.name) {
            span class="fl-label" { (f.label) span class="tag changed" { "changed" } }
            input name=(f.name) value=(f.value.clone().unwrap_or_default()) autocomplete="off" data-chips
                data-list=[(!list.is_empty()).then_some(list)]
                placeholder=(ph)
                data-was=(f.value.clone().unwrap_or_default());
            small { @if f.value.is_none() && !f.mixed.is_empty() { "Mixed: " (f.mixed) ". " } (hint) }
            (was(f))
        }
    }
}

fn kind_switch(f: &DetailField<'_>) -> Markup {
    let v = f.value.as_deref();
    html! {
        div class="seg" role="radiogroup" aria-label="Kind" data-field="kind" {
            @if v.is_none() {
                label { input type="radio" name="kind" value="\u{1}mixed" checked; "Mixed" }
            }
            label { input type="radio" name="kind" value="volume" checked[v == Some("volume")]; "Volume" }
            label { input type="radio" name="kind" value="chapter" checked[v == Some("chapter")]; "Chapter" }
            label { input type="radio" name="kind" value="" checked[v == Some("")]; "Neither" }
        }
        (was(f))
    }
}

fn direction_field(f: &DetailField<'_>) -> Markup {
    let v = f.value.as_deref();
    html! {
        label class="field" data-field="direction" {
            span class="fl-label" { "Reading direction" span class="tag changed" { "changed" } }
            select name="direction" data-was=(v.unwrap_or("\u{1}mixed")) {
                @if v.is_none() { option value="\u{1}mixed" selected { "Mixed — each keeps its own" } }
                option value="" selected[v == Some("")] { "The library's" }
                option value="rtl" selected[v == Some("rtl")] { "Right to left" }
                option value="ltr" selected[v == Some("ltr")] { "Left to right" }
            }
            (was(f))
        }
    }
}

// Adding files.

pub struct AddPage<'a> {
    /// No worker runs: what that means.
    pub notice: Option<String>,
    pub theme: Theme,
    pub follow: bool,
    pub back: (&'a str, &'a str),
    /// Where the files go: "Manga", "Starfall".
    pub to: &'a str,
    /// "Dropped on the Manga library".
    pub sub: &'a str,
    pub library: &'a str,
    /// The library's name, for where each item goes.
    pub library_name: &'a str,
    pub series: Option<i64>,
    pub collection: Option<&'a str>,
    pub cosplay: bool,
    /// The libraries one may add to, when none was chosen.
    pub choices: &'a [Place],
}

pub fn add_page(p: &AddPage<'_>) -> Markup {
    let heading = format!("Add to {}", p.to);
    let steps = [Step::Now("Drop"), Step::Todo("Review"), Step::Todo("Send")];
    let what = if p.cosplay {
        "ZIP files and folders of photos, with their videos."
    } else {
        "CBZ, ZIP, CB7 and EPUB files, folders of images, or folders of all of these."
    };
    if p.library.is_empty() && p.series.is_none() && !p.choices.is_empty() {
        return flow(Flow {
            title: "Add files",
            theme: p.theme,
            follow: p.follow,
            back: p.back,
            heading: "Add files",
            sub: html! { "Pick where they go: a library here, or a series from its page" },
            steps: &[],
            aside: None,
            head: html! {},
            main: html! {
                (super::parts::warning(p.notice.as_deref()))
                div class="fl-choices" {
                    @for l in p.choices {
                        a class="fl-card fl-choice" href={ "/add?l=" (crate::libraries::encode_path_part(&l.folder)) } {
                            span class="dot" style={ "--c:" (l.colour) } {}
                            b class="grow" { (l.name) }
                            (icon(Icon::ChevronRight))
                        }
                    }
                }
            },
            bar: None,
        });
    }
    flow(Flow {
        title: &heading,
        theme: p.theme,
        follow: p.follow,
        back: p.back,
        heading: &heading,
        sub: html! { (p.sub) },
        steps: &steps,
        aside: None,
        head: html! { script type="module" src=(assets::add_js_url()) {} },
        main: html! {
            (super::parts::warning(p.notice.as_deref()))
            section class="fl-drop" aria-label="Drop zone" data-add data-library=(p.library) data-library-name=(p.library_name)
                data-series=[p.series] data-collection=[p.collection] data-to=(p.to) data-back=(p.back.0) {
                span class="fl-dropicon" { (icon(Icon::Upload)) }
                span class="grow" {
                    b data-drop-title { "Drop files or folders here" }
                    span class="dim" { (what) " Nothing is sent until you've seen where each one goes." }
                }
                label class="btn" for="files" { "Choose files…" }
                input id="files" type="file" multiple hidden;
                label class="btn" for="folder" { "Choose a folder…" }
                input id="folder" type="file" webkitdirectory hidden;
                noscript { p class="note warn" { "Adding files needs JavaScript: it reads the drop and sends it in pieces." } }
            }
            div data-review {}
            p class="small dim" { "What happened to each drop is kept in the " a href="/uploads" { "upload log" } "." }
        },
        bar: None,
    })
}

// Converting pages (M9, waves 3 and 4a).

/// A book in Convert pages' list, weighed.
pub struct ConvertWeight {
    pub id: i64,
    pub label: String,
    pub size: u64,
    /// Bits per pixel of its pages.
    pub bpp: f64,
    pub pages: i64,
}

/// A page the preview can show: the heaviest for their pixels.
pub struct PreviewPage {
    /// `Volume 4, page 37`.
    pub label: String,
    /// Its hash (hex), the URL of the page as it is, and of a small picture.
    pub hash: String,
    pub url: String,
    pub thumb: String,
    pub format: String,
    pub length: u64,
    pub width: u32,
    pub height: u32,
    pub bpp: f64,
}

/// What Convert pages shows.
pub struct ConvertPage<'a> {
    pub theme: Theme,
    pub follow: bool,
    pub back: (&'a str, &'a str),
    /// `Harbor of Lanterns`, `the Moonforge collection`.
    pub name: &'a str,
    /// The query asking for these books.
    pub query: &'a str,
    /// The scopes to switch to: label, query, whether it is this one.
    pub scopes: &'a [(String, String, bool)],
    /// Books picked in select mode.
    pub picked: bool,
    pub books: &'a [crate::optimise::ConvertBook],
    /// The books that would be converted, the heaviest for their pixels
    /// first.
    pub ranked: &'a [ConvertWeight],
    /// Days originals are kept; 0: until removed.
    pub days: i64,
    /// The night window, if one is set: `01:00–06:00`.
    pub window: Option<String>,
    /// Each preset, and the pages it converts: how many, bytes, pixels.
    pub presets: &'a [(crate::convert::Preset, (i64, u64, u64))],
    /// The preset the preview shows, its pages (the heaviest first), and
    /// the one shown.
    pub cmp: crate::convert::Preset,
    pub pages: &'a [PreviewPage],
    pub picked_page: usize,
    /// Pages Default needs more memory for than the process may use.
    pub heavy: Option<&'a crate::optimise::Heavy>,
    /// Optimize was sent without accepting that: the warning is marked.
    pub unaccepted: bool,
    /// Animated pages of these books (crate::motion): how many, their
    /// bytes. Left as they are, and out of the bits per pixel.
    pub moving: (i64, u64),
    /// Books left out: optimized by Koma-1 already.
    pub optimized: usize,
}

/// `2.4 bpp`.
fn bpp_text(bpp: f64) -> String {
    if bpp >= 10.0 {
        format!("{bpp:.0} bpp")
    } else {
        format!("{bpp:.1} bpp")
    }
}

/// The bits per pixel the list's quick picks pick above.
const PICK_ABOVE: [f64; 3] = [4.0, 2.0, 1.0];

pub fn convert_page(p: &ConvertPage<'_>) -> Markup {
    use crate::convert::Preset;
    let left: Vec<&crate::optimise::ConvertBook> =
        p.books.iter().filter(|b| b.left.is_some()).collect();
    let size: u64 = p.ranked.iter().map(|b| b.size).sum();
    let n = p.ranked.len() as i64;
    let heaviest = p.ranked.first().map_or(1.0, |b| b.bpp.max(0.1));
    let bar = html! {
        span class="grow" data-picked-count {
            b { (plural(n, ("book", "books"))) " · " (human_size(size)) }
            span class="dim" {
                " · originals kept " @if p.days > 0 { (p.days) " days" } @else { "until removed" }
            }
        }
        a class="btn" href=(p.back.0) { "Cancel" }
        button class="btn primary" type="submit" form="convert" disabled[n == 0] data-convert-button {
            "Optimize " (plural(n, ("book", "books")))
        }
    };
    let shown = p.pages.get(p.picked_page);
    let link = |cmp: Preset, i: usize| format!("/convert?{}&cmp={}&p={i}", p.query, cmp.as_str());
    flow(Flow {
        title: "Optimize Pages",
        theme: p.theme,
        follow: p.follow,
        back: p.back,
        heading: "✨Optimize Pages",
        sub: html! {
            (p.name) " · "
            @if p.picked { (plural(p.books.len() as i64, ("book", "books"))) " picked" }
            @else if p.optimized > 0 { "every book not optimized yet · " (plural(p.books.len() as i64, ("book", "books"))) }
            @else { "every book · " (plural(p.books.len() as i64, ("book", "books"))) }
            ", " (human_size(p.books.iter().map(|b| b.size).sum()))
            @if p.optimized > 0 {
                span class="dim" { " · " (plural(p.optimized as i64, ("book", "books"))) " optimized already, left out" }
            }
        },
        steps: &[],
        aside: None,
        head: html! {},
        main: html! {
            div class="cv-top" {
                p class="fl-lead dim" {
                    "Bits per pixel (bpp) is a page's size over its pixels: the higher, the more a preset can take off. "
                    "The books and pages are ranked by it; the preview shows a part of the heaviest pages at 1:1, as the preset makes it. "
                    "Each page is checked before it counts; a page that wouldn't get smaller stays as it is. "
                    "Books keep their place, details and everyone's reading progress."
                }
                @if p.scopes.len() > 1 {
                    nav class="seg cv-scopes" aria-label="What to optimize" {
                        @for (label, q, on) in p.scopes {
                            a href={ "/convert?" (q) } aria-current=[on.then_some("true")] { (label) }
                        }
                    }
                }
            }
            form id="convert" class="fl-two cv-two" method="post" action="/convert" {
                input type="hidden" name="scope" value=(p.query);
                div class="cv-side" {
                    section class="fl-card fl-where" aria-label="Preset" {
                        div class="fl-plan-head" { h2 { "Preset" } }
                        div class="fl-targets" {
                            @for (preset, (pages, bytes, pixels)) in p.presets {
                                label class="fl-target cv-preset" {
                                    input type="radio" name="preset" value=(preset.as_str()) checked[*preset == Preset::Default];
                                    span class="grow" {
                                        b { (preset.label()) " " span class="cv-tag" { @if *preset == Preset::Default { "AVIF" } @else { "WebP" } } }
                                        span class="dim" { (preset.about()) }
                                        span class="cv-est" {
                                            @if *pages == 0 {
                                                b { "No change" }
                                                span class="dim small" {
                                                    @if *preset == Preset::Lossless { "None of these books has PNG or BMP pages." }
                                                    @else { "These books' pages are AVIF already, or can't be read yet." }
                                                }
                                            } @else {
                                                b { (bpp_text(crate::preview::bpp(*bytes, *pixels))) }
                                                span class="dim small" { "now, over the " (plural(*pages, ("page", "pages"))) " it converts · " (human_size(*bytes)) }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        @if let Some(h) = p.heavy {
                            div class={ "note warn cv-heavy" @if p.unaccepted { " cv-ask" } } {
                                (icon(Icon::TriangleAlert))
                                span class="grow" {
                                    b { (plural(h.pages, ("page needs", "pages need"))) " more memory than Koma-1 may use" }
                                    " With Default, the largest (" (h.largest.0) "×" (h.largest.1) ") needs about " (human_size(h.need))
                                    "; Koma-1 may use " (human_size(h.memory)) ". They are optimized all the same, one at a time, "
                                    "but the system may stop the worker if memory runs out. More memory is the fix."
                                    label class="cv-accept" {
                                        input type="checkbox" name="heavy" value="1" required data-heavy;
                                        " Optimize them anyway"
                                    }
                                    @if p.unaccepted { span class="small" { "Accept this to optimize with Default, or cancel." } }
                                }
                            }
                        }
                        dl class="fl-facts" {
                            dt { "When" }
                            dd {
                                @match &p.window {
                                    Some(w) => { "In the night window, " (w) ". Run now on Jobs starts it at once." },
                                    None => { "As soon as the worker is free: one book at a time." },
                                }
                            }
                            dt { "Originals" }
                            dd {
                                "Kept "
                                @if p.days > 0 { "for " (p.days) " days" } @else { "until removed" }
                                ". Undo on Jobs puts the books back exactly as they were."
                            }
                            @if p.moving.0 > 0 {
                                dt { "Animated" }
                                dd {
                                    (plural(p.moving.0, ("page", "pages"))) " (" (human_size(p.moving.1)) ") that move, GIF, WebP or APNG: "
                                    "left as they are, and not counted in bits per pixel. A still page would keep only their first frame."
                                }
                            }
                            @if !left.is_empty() {
                                dt { "Left as they are" }
                                dd {
                                    @for b in left.iter().take(6) {
                                        span class="fl-row" { b { (b.label) } span class="dim" { " · " (b.left.unwrap_or_default()) } }
                                        br;
                                    }
                                    @if left.len() > 6 { span class="dim" { "and " (left.len() - 6) " more" } }
                                }
                            }
                        }
                    }
                    @if !p.ranked.is_empty() {
                        section class="fl-card cv-books" aria-label="Books" {
                            input type="hidden" name="pick" value="1";
                            div class="fl-plan-head" {
                                h2 { "Books" span class="dim small" { " · the heaviest first" } }
                                div class="cv-picks" role="group" aria-label="Pick" {
                                    @for above in PICK_ABOVE {
                                        button class="btn small" type="button" data-above=(above) { "Above " (above) " bpp" }
                                    }
                                    button class="btn small" type="button" data-above="0" { "All" }
                                }
                            }
                            div class="cv-list" {
                                @for b in p.ranked {
                                    label class="cv-book" style={ "--w:" (format!("{:.1}", (b.bpp / heaviest * 100.0).min(100.0))) "%" } {
                                        input type="checkbox" name="only" value=(b.id) checked data-bpp=(format!("{:.3}", b.bpp)) data-size=(b.size);
                                        span class="cv-book-name" { (b.label) }
                                        span class="cv-bpp" { (bpp_text(b.bpp)) }
                                        span class="dim small cv-book-size" { (human_size(b.size)) }
                                    }
                                }
                            }
                        }
                    }
                }
                section class="fl-card cv-compare" aria-label="Preview" {
                    div class="fl-plan-head" {
                        h2 { "Preview" @if let Some(s) = shown { span class="dim small" { " · " (s.label) } } }
                        nav class="seg" aria-label="Preset to preview" {
                            @for preset in Preset::ALL {
                                a href=(link(preset, 0)) aria-current=[(preset == p.cmp).then_some("true")] { (preset.label()) }
                            }
                        }
                    }
                    @match shown {
                        None => {
                            p class="dim" { "No page of these books would change with " (p.cmp.label()) "." }
                        },
                        Some(s) => {
                            div class="cv-view" tabindex="0" role="img"
                                aria-label={ (s.label) ": as it is on the left of the line, with " (p.cmp.label()) " on the right; drag to move around the page" }
                                data-pg=(s.hash) data-preset=(p.cmp.as_str()) data-w=(s.width) data-h=(s.height) style="--x:50%" {
                                div class="cv-layer" {
                                    div class="cv-page" {
                                        // Not decoded apart (`decoding="async"`): a large page then
                                        // stayed unpainted in mobile Chromium.
                                        img class="cv-now" src=(s.url) alt="" draggable="false";
                                    }
                                }
                                div class="cv-layer cv-made" {
                                    div class="cv-page" {
                                        img class="cv-part" alt="" draggable="false" hidden;
                                    }
                                }
                                span class="cv-split" aria-hidden="true" {}
                                span class="cv-state" { "Encoding…" }
                            }
                            div class="cv-caption" {
                                span { b { "Now" } span class="dim small" { " · " (s.format.to_uppercase()) " · " (bpp_text(s.bpp)) " · " (human_size(s.length)) } }
                                span data-made { b { (p.cmp.label()) } span class="dim small" data-made-text { " · encoding the part in view…" } }
                            }
                            p class="dim small cv-hint" { "At 1:1: one pixel of the page to one of the screen. Drag to move around the page (or the arrow keys); the part in view is encoded again where you let go. Drag the line to compare." }
                            div class="cv-strip" {
                                span class="dim small" { "The heaviest pages · bits per pixel" }
                                nav class="cv-thumbs" aria-label="Pages to preview" {
                                    @for (i, t) in p.pages.iter().enumerate() {
                                        a href=(link(p.cmp, i)) aria-current=[(i == p.picked_page).then_some("true")] title=(t.label) {
                                            img src=(t.thumb) alt=(t.label) loading="lazy" decoding="async";
                                            span { (format!("{:.1}", t.bpp)) }
                                        }
                                    }
                                }
                            }
                        },
                    }
                }
            }
        },
        bar: Some(bar),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_name_marks_what_it_adds() {
        let m = name_change(
            "low_tide_club_001.cbz",
            "[Saltmarsh (Nami Oshiro)] Low Tide Club - Ch. 01 [EN].cbz",
        )
        .into_string();
        assert!(
            m.starts_with(
                "<code class=\"fl-path\"><mark>[Saltmarsh (Nami Oshiro)]</mark> Low Tide Club"
            ),
            "{m}"
        );
        assert!(m.contains("<mark>Ch. 01 [EN]</mark>.cbz</code>"), "{m}");
        let same = name_change("Starfall - Ch. 2.cbz", "Starfall - Ch. 2.cbz").into_string();
        assert!(!same.contains("<mark>"), "{same}");
    }

    #[test]
    fn a_path_marks_where_it_starts_to_differ() {
        let m = path_change(
            "manga/Starfall/Starfall v02.cbz",
            "manga/Moonforge/Starfall v02.cbz",
        )
        .into_string();
        assert_eq!(
            m,
            "<code class=\"fl-path\"><span class=\"dim\">manga/</span><mark>Moonforge/Starfall v02.cbz</mark></code>"
        );
    }

    #[test]
    fn reasons_become_filters() {
        assert_eq!(
            Why::of("no number, and not the series' only book"),
            Why::NoNumber
        );
        assert_eq!(
            Why::of("another file would also be Starfall - Ch. 1.cbz"),
            Why::SameName
        );
        assert_eq!(Why::of("no cosplayer in the name"), Why::NoCosplayer);
        assert_eq!(Why::of("no series name"), Why::Other);
    }

    #[test]
    fn the_flow_has_its_steps_and_bar() {
        let f = flow(Flow {
            title: "Move",
            theme: Theme::Paper,
            follow: false,
            back: ("/s/4", "Starfall"),
            heading: "Move 2 volumes",
            sub: html! { "Volumes 2 and 3 of Starfall" },
            steps: &[
                Step::Done("Choose"),
                Step::Now("Where to"),
                Step::Todo("Check the plan"),
            ],
            aside: None,
            head: html! {},
            main: html! { p { "Moonforge" } },
            bar: Some(html! { b { "2 volumes" } }),
        })
        .into_string();
        assert!(f.contains("<a class=\"fl-back\" href=\"/s/4\">"), "{f}");
        assert!(f.contains("<h1>Move 2 volumes</h1>"), "{f}");
        assert!(
            f.contains("aria-current=\"step\"><span class=\"n\">2</span>Where to"),
            "{f}"
        );
        assert!(
            f.contains("class=\"actions fl-bar\" role=\"toolbar\""),
            "{f}"
        );
        assert!(!f.contains("class=\"side\""), "no sidebar");
    }
}
