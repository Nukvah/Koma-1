//! The admin's settings pages (docs/UI/settings: Libraries, Users, Jobs,
//! Trash, Uploads, Takeout), in the settings shell ([`super::settings`]).
//! A user sees its own libraries, jobs, trash and uploads in the same
//! pages; Users and roles is the admin's alone. Every form works without
//! a script; the settings script (assets/ui/settings.js) adds the jobs'
//! live progress, Copy for a sign-in link, and saving a choice at once.

use maud::{Markup, html};

use super::icons::{Icon, icon};
use super::library::{capitalised, plural};
use super::settings::{Here, ago, avatar_colour, head, initial, notes, short_date};
use crate::accounts::{Account, Op, Role};
use crate::html::human_size;
use crate::journal::{OpState, TrashItem};
use crate::libraries::{COLOURS, Direction, Kind, Library, SCREEN_CHOICES};

// Libraries.

/// A library as the Libraries page lists it.
pub struct LibraryRow {
    pub library: Library,
    /// Its books' bytes.
    pub size: u64,
    /// Whether the viewer may change it.
    pub editable: bool,
    /// A change to it waits for the worker.
    pub queued: bool,
    /// Its owner's name, if private.
    pub owner: Option<String>,
    /// The preset its new uploads are converted with, if any.
    pub convert: Option<crate::convert::Preset>,
}

/// What `/libraries` shows.
pub struct LibrariesPage<'a> {
    /// No worker runs: what that means.
    pub notice: Option<String>,
    pub me_id: i64,
    pub admin: bool,
    /// Whether the viewer may make libraries (a user or the admin).
    pub may_make: bool,
    pub rows: &'a [LibraryRow],
    /// The folder of the library open in the editor.
    pub open: Option<&'a str>,
    pub done: Option<&'a str>,
    pub error: Option<&'a str>,
    /// How long the trash keeps things, in days (0: until emptied).
    pub trash_days: i64,
}

/// `/library/manga`: where a library is.
fn place(folder: &str) -> String {
    if folder.is_empty() {
        "/library".to_owned()
    } else {
        format!("/library/{folder}")
    }
}

fn library_line(l: &LibraryRow) -> String {
    let w = l.library.kind.words();
    format!(
        "{} · {} · {}",
        capitalised(l.library.kind.as_str()),
        plural(l.library.series, w.series),
        human_size(l.size)
    )
}

fn who_sees(l: &LibraryRow, me: i64) -> &'static str {
    match l.library.owner {
        None => "Shared",
        Some(o) if o == me => "Private · yours",
        Some(_) => "Private",
    }
}

pub fn libraries(p: &LibrariesPage<'_>) -> Markup {
    let open = p
        .open
        .and_then(|f| p.rows.iter().find(|r| r.library.folder == f))
        .or_else(|| p.rows.iter().find(|r| r.editable))
        .or_else(|| p.rows.first());
    let lead = if p.admin {
        html! { "Every top-level folder of " code { "/library" } " is a library. Shared ones are yours to keep as admin; private ones belong to their owner." }
    } else {
        html! { "Your private libraries are yours alone: nobody else sees them, the admin included. The shared ones are the admin's." }
    };
    html! {
        (head(Here::Libraries, lead, html! {
            @if p.may_make {
                button class="btn primary" type="button" popovertarget="new-library" { (icon(Icon::Plus)) "New library" }
            }
        }))
        (super::parts::warning(p.notice.as_deref()))
        (notes(p.done, p.error))
        @for r in p.rows.iter().filter(|r| r.queued) {
            div class="note info" role="status" {
                (icon(Icon::Clock))
                span class="grow" { b { (r.library.name) } " changed. Queued for the worker, which applies it within a minute; nothing moves on disk." }
            }
        }
        @if p.rows.is_empty() {
            section class="st-card" { p class="dim small" { "No library yet." } }
        } @else {
            div class="st-libs" {
                nav class="st-liblist" aria-label="Libraries" {
                    @for r in p.rows {
                        a class="st-lib" href={ "/libraries?l=" (crate::libraries::encode_path_part(&r.library.folder)) }
                            aria-current=[open.is_some_and(|o| std::ptr::eq(o, r)).then_some("true")] {
                            span class="st-ico" style={ "--c:" (r.library.colour.1) } { span class="dot" {} }
                            span class="grow" { b { (r.library.name) } span class="dim" { (library_line(r)) } }
                            span class="st-tag" { (who_sees(r, p.me_id)) }
                        }
                    }
                }
                @if let Some(r) = open { (editor(r, p.me_id, p.trash_days)) }
            }
        }
        @if p.may_make {
            (new_library(p.admin))
        }
    }
}

fn editor(r: &LibraryRow, me: i64, trash_days: i64) -> Markup {
    let l = &r.library;
    let id = |s: &str| format!("lib-{s}");
    html! {
        form class="st-card st-form st-editor" method="post" action="/libraries" {
            input type="hidden" name="folder" value=(l.folder);
            input type="hidden" name="back" value="1";
            div class="st-card-head" {
                h2 { span class="dot" style={ "--c:" (l.colour.1) } {} (l.name) }
                code class="dim" { (place(&l.folder)) }
            }
            @if r.editable {
                div class="st-pair" {
                    label class="field" { "Name"
                        input name="name" value=(l.name) maxlength="64" required;
                    }
                    label class="field" { "Type"
                        select name="kind" {
                            @for k in Kind::ALL {
                                option value=(k.as_str()) selected[k == l.kind] { (capitalised(k.as_str())) }
                            }
                        }
                    }
                }
                fieldset class="st-field" {
                    legend { "Reading direction" }
                    div class="st-seg" {
                        @for d in [Direction::RightToLeft, Direction::LeftToRight] {
                            label {
                                input type="radio" name="dir" value=(d.code()) checked[d == l.direction];
                                span { (capitalised(d.as_str())) }
                            }
                        }
                    }
                    p class="dim small" { "Readers can still change it per series for themselves; tall webtoon strips switch to one scroll by themselves." }
                }
                fieldset class="st-field" {
                    legend { "Colour" }
                    div class="st-swatches" {
                        @for (name, css) in COLOURS {
                            label style={ "--c:" (css) } {
                                input type="radio" name="colour" value=(name) checked[name == l.colour.0] aria-label=(name);
                                span {}
                            }
                        }
                    }
                }
                label class="field" { "Screen copies of large pages"
                    select name="screen" {
                        @for (screen, text) in SCREEN_CHOICES {
                            option value=(screen.edge()) selected[screen == l.screen] { (text) }
                        }
                    }
                    small { "Pages are read as they are. A page larger than this is read from a copy of this size, and zooming in loads the page itself. Changing it makes those copies again." }
                }
                label class="field" { "Optimize new uploads"
                    select name="convert" {
                        option value="off" selected[r.convert.is_none()] { "Off" }
                        @for p in crate::convert::Preset::ALL {
                            option value=(p.as_str()) selected[r.convert == Some(p)] { (p.label()) " · " (p.pages()) }
                        }
                    }
                    small { "Books added from now on are optimized after their upload, a book at a time, in the night window when one is set on Jobs. The originals are kept for a while, with Undo." }
                }
                (who(r, me, &id("who")))
                div class="st-foot" {
                    @if r.queued {
                        span class="st-tag warn" { "Queued" }
                    } @else {
                        button class="btn primary" type="submit" { "Save changes" }
                    }
                    a class="btn" href={ "/takeout?l=" (crate::libraries::encode_path_part(&l.folder)) } { "Take out…" }
                    @if !l.folder.is_empty() {
                        button class="btn danger" type="button" popovertarget="delete-library" { "Delete library…" }
                    }
                    span class="grow" {}
                    span class="dim small" { (plural(l.series, l.kind.words().series)) " · " (human_size(r.size)) }
                }
            } @else {
                dl class="st-facts" {
                    dt { "Type" } dd { (capitalised(l.kind.as_str())) }
                    dt { "Reading direction" } dd { (capitalised(l.direction.as_str())) }
                    dt { "Size" } dd { (plural(l.series, l.kind.words().series)) " · " (human_size(r.size)) }
                }
                (who(r, me, &id("who")))
                p class="dim small" { "Only the admin changes a shared library." }
            }
        }
        @if r.editable && !l.folder.is_empty() { (delete_library(r, trash_days)) }
    }
}

/// Asks before a library is deleted: its series go to the trash for the
/// keep time (restorable there, or the whole change undone from Jobs);
/// nothing is erased now, and a folder books were imported from is never
/// touched.
fn delete_library(r: &LibraryRow, trash_days: i64) -> Markup {
    let l = &r.library;
    let kept = match trash_days {
        0 => "until the trash is emptied".to_owned(),
        1 => "for a day".to_owned(),
        d => format!("for {d} days"),
    };
    html! {
        div id="delete-library" class="st-pop" popover {
            form class="st-form" method="post" action="/libraries/remove" {
                input type="hidden" name="folder" value=(l.folder);
                input type="hidden" name="confirm" value="yes";
                h2 { "Delete " (l.name) "?" }
                @if l.series == 0 {
                    p class="dim small" { "It is empty. It goes from the list of libraries; nothing else changes." }
                } @else {
                    p class="dim small" {
                        "Its " b { (plural(l.series, l.kind.words().series)) " (" (human_size(r.size)) ")" }
                        " go to the trash and are kept there " b { (kept) } ", then deleted for good. "
                        "Until then you can restore them from the Trash, or undo the whole deletion from Jobs."
                    }
                    p class="dim small" { "Nothing is erased now, and a folder you imported books from is never touched." }
                }
                div class="st-foot" {
                    button class="btn danger-fill" type="submit" { "Delete library" }
                    button class="btn" type="button" popovertarget="delete-library" popovertargetaction="hide" { "Cancel" }
                }
            }
        }
    }
}

/// Who sees a library: a fact, not a setting (a library changes hands
/// only by moving its folder).
fn who(r: &LibraryRow, me: i64, id: &str) -> Markup {
    let (title, text) = match (r.library.owner, &r.owner) {
        (None, _) => (
            "Shared",
            "Every account reads it; only the admin organises it.".to_owned(),
        ),
        (Some(o), _) if o == me => ("Private", "Only you see it, the admin included.".to_owned()),
        (Some(_), Some(name)) => ("Private", format!("Only {name} sees it.")),
        (Some(_), None) => ("Private", "Only its owner sees it.".to_owned()),
    };
    html! {
        div class="st-field" id=(id) {
            span class="st-legend" { "Who sees it" }
            div class="st-fact" { b { (title) } span class="dim" { (text) } }
        }
    }
}

fn new_library(admin: bool) -> Markup {
    html! {
        div id="new-library" class="st-pop" popover {
            form class="st-form" method="post" action="/libraries/new" {
                h2 { "New library" }
                label class="field" { "Name"
                    input name="name" maxlength="64" required placeholder="Manga";
                }
                label class="field" { "Type"
                    select name="kind" data-kind {
                        option value="" selected { "From its name" }
                        @for k in Kind::ALL { option value=(k.as_str()) { (capitalised(k.as_str())) } }
                    }
                    small { "How file names are read, and the reading direction: right to left for manga." }
                }
                @if admin {
                    label class="check" {
                        input type="checkbox" name="shared" value="1" checked;
                        "Shared: every account reads it. Unticked, it is yours alone."
                    }
                } @else {
                    p class="dim small" { "It is yours alone: no one else sees it, the admin included." }
                }
                div class="st-foot" {
                    button class="btn primary" type="submit" { "Make the library" }
                    button class="btn" type="button" popovertarget="new-library" popovertargetaction="hide" { "Cancel" }
                }
            }
        }
    }
}

// Users and roles.

/// An account as Users and roles lists it.
pub struct UserRow {
    pub account: Account,
    pub passkeys: usize,
    /// It has a sign-in link not used yet.
    pub link: bool,
    /// Its private libraries.
    pub libraries: usize,
}

/// What the admin is asked before a change that sends an account's
/// private libraries to the trash: how many and how big, never what is in
/// them.
pub struct Ask {
    /// Making a user a guest, else removing the account.
    pub guest: bool,
    pub name: String,
    pub libraries: usize,
    pub series: usize,
    pub size: u64,
    /// The trash's keep time; 0: until emptied.
    pub days: i64,
}

/// What `/users` shows.
pub struct UsersPage<'a> {
    pub me_id: i64,
    pub rows: &'a [UserRow],
    /// A sign-in link just made: for whom, and the link.
    pub made: Option<(&'a str, &'a str)>,
    pub ask: Option<&'a Ask>,
    /// The proxy's header, when sign-in through a proxy is on.
    pub proxy: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// "2 private libraries (34 series, 1.2 GB)".
fn how_much(libraries: usize, series: usize, size: u64) -> String {
    format!(
        "{libraries} private librar{} ({series} series, {})",
        if libraries == 1 { "y" } else { "ies" },
        human_size(size)
    )
}

fn ask_box(a: &Ask) -> Markup {
    let kept = match a.days {
        0 => "until the trash is emptied".to_owned(),
        1 => "for a day".to_owned(),
        d => format!("for {d} days"),
    };
    let n = &a.name;
    html! {
        div class="st-ask" role="alert" {
            @if a.guest {
                b { "Make " (n) " a guest?" }
                p { (n) " has " b { (how_much(a.libraries, a.series, a.size)) } ". They go to the trash " b { (kept) } ", where nobody sees them, you included, and " (n) " is offered a takeout. Made a user again in time, " (n) " gets them back." }
            } @else {
                b { "Remove " (n) "?" }
                p { (n) " has " b { (how_much(a.libraries, a.series, a.size)) } ". They go to the trash " b { (kept) } ", where nobody sees them, you included, and are then erased. The account is removed at once; to keep them, " (n) " can take them out first." }
            }
            form method="post" action=(if a.guest { "/users/role" } else { "/users/remove" }) {
                input type="hidden" name="name" value=(n);
                input type="hidden" name="confirm" value="yes";
                @if a.guest { input type="hidden" name="role" value="guest"; }
                button class="btn danger-fill" type="submit" { (if a.guest { "Make a guest" } else { "Remove" }) }
                a class="btn" href="/users" { "Cancel" }
            }
        }
    }
}

fn user_line(r: &UserRow, now: i64) -> String {
    let a = &r.account;
    let mut parts = Vec::new();
    if a.role != Role::Guest {
        parts.push(match r.libraries {
            0 => "no private library".to_owned(),
            1 => "1 private library".to_owned(),
            n => format!("{n} private libraries"),
        });
    } else {
        parts.push("Guest".to_owned());
    }
    match a.seen {
        Some(t) if now - t < 300 => parts.push("active now".to_owned()),
        Some(t) => parts.push(format!("active {}", ago(t, now))),
        None if r.link => parts.push("sign-in link not used yet".to_owned()),
        None => parts.push("never signed in".to_owned()),
    }
    if r.passkeys > 0 {
        parts.push(plural(r.passkeys as i64, ("passkey", "passkeys")));
    }
    let s = parts.join(" · ");
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

pub fn users(p: &UsersPage<'_>) -> Markup {
    let now = crate::accounts::now();
    let others: Vec<&UserRow> = p
        .rows
        .iter()
        .filter(|r| r.account.role != Role::Admin)
        .collect();
    html! {
        (head(Here::Users, html! {
            (plural(p.rows.len() as i64, ("account", "accounts"))) " · sign-in through a proxy is "
            @match p.proxy { Some(h) => { "on (" code { (h) } ")" }, None => "off" }
        }, html! {}))
        (notes(None, p.error))
        section class="st-card st-form" {
            form class="st-new" method="post" action="/users/add" {
                label class="field grow" { "New account"
                    input name="name" required autocapitalize="none" autocomplete="off" placeholder="Name or e-mail";
                }
                button class="btn primary" type="submit" { "Make a sign-in link" }
            }
            @if let Some((name, url)) = p.made {
                div class="st-link-made" role="status" {
                    span class="grow" { "For " b { (name) } ", works once, for 24 hours: " code data-copied { (url) } }
                    button class="btn" type="button" data-copy=(url) hidden { (icon(Icon::Copy)) "Copy" }
                }
            } @else {
                p class="dim small" { "Every new account starts as a guest; make it a user below to let it keep libraries." }
            }
        }
        section class="st-card" {
            h2 { "Accounts" }
            div class="st-rows" {
                @for r in p.rows {
                    @let a = &r.account;
                    @let you = a.id == p.me_id;
                    div class="st-row st-user" {
                        span class="avatar" style={ "--c:" (avatar_colour(a.id, p.me_id)) } aria-hidden="true" { (initial(&a.name)) }
                        span class="grow" {
                            b { (a.name) @if you { span class="dim" { " (you)" } } }
                            span class="dim" { (user_line(r, now)) }
                        }
                        @if a.role == Role::Admin {
                            span class="st-badge" { "ADMIN" }
                        } @else {
                            form class="st-acts" method="post" action="/users/role" {
                                input type="hidden" name="name" value=(a.name);
                                div class="st-seg small" role="group" aria-label={ "Role of " (a.name) } {
                                    @for role in [Role::Guest, Role::User] {
                                        button type="submit" name="role" value=(role.as_str()) aria-pressed=(if role == a.role { "true" } else { "false" }) {
                                            (super::settings::role_label(role))
                                        }
                                    }
                                }
                                button class="btn" type="submit" formaction="/users/link" { "Sign-in link" }
                                button class="btn danger icon" type="submit" formaction="/users/remove" aria-label={ "Remove " (a.name) } title="Remove" {
                                    (icon(Icon::Trash)) span class="phone" { "Remove" }
                                }
                            }
                        }
                    }
                    @if let Some(ask) = p.ask.filter(|x| x.name == a.name) { (ask_box(ask)) }
                }
            }
        }
        div class="st-three" {
            div class="st-card" { b { "Guest" } p class="dim small" { "Reads and downloads the shared libraries, keeps its own progress. Every new account starts here." } }
            div class="st-card" { b { "User" } p class="dim small" { "Also keeps private libraries of its own and does anything in them: uploads, moves, details, trash." } }
            div class="st-card" { b { "Admin · one" } p class="dim small" { "Keeps the shared libraries and the accounts. Can hand the role to anyone, and becomes a user." } }
        }
        @if !others.is_empty() {
            form class="st-card st-form st-danger" method="post" action="/users/handover" {
                h2 { "Hand over the admin role" }
                p class="dim small" { "There is always exactly one admin. You become a user in the same step." }
                div class="st-pair st-end" {
                    label class="field" { "To"
                        select name="to" { @for r in &others { option { (r.account.name) } } }
                    }
                    label class="field" { "Your password"
                        input name="password" type="password" autocomplete="current-password" required;
                    }
                    button class="btn danger" type="submit" { "Hand over" }
                }
            }
        }
    }
}

// Jobs.

/// A change as Jobs lists it.
pub struct JobRow<'a> {
    pub op: &'a Op,
    pub state: Option<&'a OpState>,
    /// Whether the viewer may undo it.
    pub may_undo: bool,
    /// An optimization whose originals are gone: nothing to undo.
    pub freed: bool,
}

/// Who the journal shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Everyone,
    Mine,
    Worker,
}

impl Who {
    pub fn parse(s: &str) -> Who {
        match s {
            "mine" => Who::Mine,
            "worker" => Who::Worker,
            _ => Who::Everyone,
        }
    }
}

/// What `/jobs` shows.
pub struct JobsPage<'a> {
    /// No worker runs: what that means.
    pub notice: Option<String>,
    pub admin: bool,
    pub now_running: &'a [JobRow<'a>],
    pub journal: &'a [JobRow<'a>],
    pub who: Who,
    /// More changes than shown: a link to them all.
    pub more: bool,
    pub done: Option<Markup>,
    /// The admin's converter settings and page copies.
    pub converter: Option<crate::optimise::Converter>,
    /// Failed page copies were just asked to be tried again.
    pub retried: bool,
}

/// A job's state: `running`, `paused`, `waiting`, `done`, `failed` or
/// `cancelled`.
pub fn state_of(s: Option<&OpState>) -> &str {
    s.map_or("waiting", |s| s.state.as_str())
}

/// `8 of 12 · about 40 s left`.
fn progress_text(s: &OpState, kind: &str, now: i64) -> String {
    if kind == "convert" {
        // In pages, with the book it is on or what it waits for.
        return format!("{} of {} pages · {}", s.done, s.total, s.message);
    }
    if s.total <= 0 {
        return "Starting".to_owned();
    }
    let mut t = format!("{} of {}", s.done, s.total);
    let spent = now - s.started;
    if s.state == "running" && s.done > 0 && spent > 0 {
        let left = spent * (s.total - s.done) / s.done;
        t.push_str(&match left {
            0..5 => " · a moment left".to_owned(),
            5..90 => format!(" · about {left} s left"),
            _ => format!(" · about {} min left", (left + 59) / 60),
        });
    }
    t
}

fn job_now(j: &JobRow<'_>, now: i64) -> Markup {
    let o = j.op;
    let state = state_of(j.state);
    let (done, total) = j.state.map_or((0, 0), |s| (s.done, s.total));
    let pct = if total > 0 { done * 100 / total } else { 0 };
    let button = |action: &'static str, label: &'static str, class: &'static str| {
        html! { button class=(class) type="submit" formaction={ "/jobs/" (o.id) "/" (action) } { (label) } }
    };
    html! {
        div class="st-job" data-op=(o.id) data-state=(state) {
            div class="st-job-head" {
                span class="grow" {
                    b { (o.title) }
                    span class="dim" {
                        (o.by) " · "
                        @match state {
                            "paused" => { "paused" },
                            "waiting" | "queued" => { "queued " (ago(o.created, now)) },
                            _ => { "started " (ago(j.state.map_or(o.created, |s| s.started), now)) },
                        }
                    }
                }
                @match state {
                    "running" => span class="st-tag accent" { "Running" },
                    "paused" => span class="st-tag warn" { "Paused" },
                    _ => span class="st-tag" { "Queued" },
                }
                form class="st-acts" method="post" {
                    @match state {
                        "running" => { (button("pause", "Pause", "btn")) (button("cancel", "Cancel", "btn")) },
                        "paused" => { (button("resume", "Resume", "btn primary")) (button("cancel", "Cancel", "btn")) },
                        "queued" => { (button("now", "Run now", "btn primary")) (button("cancel", "Cancel", "btn")) },
                        _ => { (button("cancel", "Cancel", "btn")) },
                    }
                }
            }
            @if let Some(s) = j.state {
                div class={ "bar" @if state == "paused" { " warn" } } style={ "--p:" (pct) } role="progressbar"
                    aria-valuenow=(pct) aria-valuemin="0" aria-valuemax="100" {}
                p class="dim small" data-text data-pages[o.kind == "convert"] { (progress_text(s, &o.kind, now)) }
            } @else {
                p class="dim small" data-text { "Starts when the worker is free." }
            }
        }
    }
}

fn journal_row(j: &JobRow<'_>, now: i64) -> Markup {
    let o = j.op;
    let state = state_of(j.state);
    let ok = matches!(state, "done");
    let when = j.state.and_then(|s| s.finished).unwrap_or(o.created);
    html! {
        div class="st-row" {
            span class={ "st-dot " (if ok { "ok" } else { "bad" }) } { (icon(if ok { Icon::Check } else { Icon::X })) }
            span class="grow" {
                b { (o.title) }
                span class="dim" { (o.by) " · " (ago(when, now)) }
            }
            @if j.may_undo && !j.freed && matches!(state, "done" | "cancelled") && crate::organise::undoable(&o.kind) {
                form method="post" action={ "/jobs/" (o.id) "/undo" } {
                    button class="btn" type="submit" aria-label={ "Undo: " (o.title) } { "Undo" }
                }
            } @else {
                span class="dim small st-why" {
                    @match state {
                        "failed" => { "Failed: " (j.state.map(|s| s.message.as_str()).unwrap_or_default()) },
                        "cancelled" => { "Cancelled" },
                        _ if j.freed => { "Originals deleted: can't be undone" },
                        _ if o.kind == "undo" => { "An undo" },
                        _ if !crate::organise::undoable(&o.kind) => { "Can't be undone" },
                        _ => {},
                    }
                }
            }
        }
    }
}

pub fn jobs(p: &JobsPage<'_>) -> Markup {
    let now = crate::accounts::now();
    let filter = |w: Who, label: &'static str, href: &'static str| {
        html! { a href=(href) aria-current=[(p.who == w).then_some("true")] { (label) } }
    };
    html! {
        (head(Here::Jobs, html! { "Long changes run here and go on after a restart. Every change is journaled, so it can be undone while its files are as it left them." },
            html! { span class="st-live" data-live hidden { span class="dot" {} "Live" } }))
        (super::parts::warning(p.notice.as_deref()))
        @if let Some(d) = &p.done { (d) }
        section class="st-card" data-jobs {
            h2 { "Now" }
            @if p.now_running.is_empty() {
                p class="dim small" { "Nothing running." }
            }
            @for j in p.now_running { (job_now(j, now)) }
        }
        section class="st-card" {
            div class="st-card-head" {
                h2 { "Journal" }
                nav class="seg" aria-label="Whose changes" {
                    (filter(Who::Everyone, if p.admin { "Everyone" } else { "All" }, "/jobs"))
                    (filter(Who::Mine, "Mine", "/jobs?who=mine"))
                    @if p.admin { (filter(Who::Worker, "The worker", "/jobs?who=worker")) }
                }
            }
            @if p.journal.is_empty() {
                p class="dim small" { "No change yet." }
            } @else {
                div class="st-rows" { @for j in p.journal { (journal_row(j, now)) } }
            }
            @if p.more {
                a class="st-more" href={ "/jobs?all" @if p.who != Who::Everyone { "&who=" (if p.who == Who::Mine { "mine" } else { "worker" }) } } { "Older changes" }
            }
        }
        @if let Some(c) = &p.converter {
            (converter(c))
            (copies(&c.copies, p.retried))
        }
    }
}

/// The admin's converter settings: how long originals are kept, and the
/// night window.
fn converter(c: &crate::optimise::Converter) -> Markup {
    let hours = |name: &'static str, at: u8| {
        html! {
            select name=(name) aria-label=(if name == "start" { "From" } else { "To" }) {
                @for h in 0..24u8 {
                    option value=(h) selected[h == at] { (format!("{h:02}:00")) }
                }
            }
        }
    };
    let (start, end) = c.window.map_or((1, 6), |w| (w.start, w.end));
    html! {
        section class="st-card" id="converter" {
            div class="st-card-head" {
                h2 { "✨Optimize Pages" }
                span class="dim small" { "Makes books' pages smaller: from a series' ⋯ menu, its select mode, or a library's new uploads." }
            }
            div class="st-line" {
                div class="grow" {
                    b { "Kept originals" }
                    p class="dim small" {
                        @if c.kept.0 > 0 {
                            (plural(c.kept.0, ("original", "originals"))) " kept · " (human_size(c.kept.1)) ", "
                        }
                        "kept " @if c.days > 0 { (c.days) " days" } @else { "until removed" }
                        ". Undo puts a book back as it was while its original is kept."
                    }
                }
                a class="btn" href="/storage#kept" { "On Storage" }
            }
            form class="st-line" method="post" action="/jobs/converter" {
                input type="hidden" name="tz" value="0" data-tz;
                div class="grow" {
                    b { "Night window" }
                    p class="dim small" {
                        @match &c.window {
                            Some(w) => { "Optimizing runs from " (w.label()) ", your time when it was set. Run now on a waiting one starts it at once." },
                            None => { "Off: optimizing runs whenever the worker is free. With a window it waits for the night." },
                        }
                    }
                }
                div class="st-acts" {
                    (hours("start", start)) span class="dim" { "to" } (hours("end", end))
                    button class="btn primary" type="submit" name="window" value="on" { @if c.window.is_some() { "Change" } @else { "Set window" } }
                    @if c.window.is_some() {
                        button class="btn" type="submit" name="window" value="off" { "Turn off" }
                    }
                }
            }
        }
    }
}

/// Page copies: how many are made, waiting or failed, and why.
fn copies(c: &crate::catalog::CopyStatus, retried: bool) -> Markup {
    let as_they_are = c.unsupported + c.narrow;
    html! {
        section class="st-card" id="copies" {
            div class="st-card-head" {
                h2 { "Page copies" }
                span class="dim small" { "The smaller copies of every large page that the reader loads first." }
            }
            @if retried {
                p class="note" role="status" { "Failed pages will be tried again at the worker's next look." }
            }
            dl class="st-facts" {
                dt { "Pages" } dd { (c.pages) }
                dt { "Copies made" } dd { (c.made) }
                dt { "Waiting" } dd { (c.waiting) }
                dt { "Failed" } dd { (c.failed) @if c.failed > 0 { span class="dim" { " · tried again after a day, then two, four and eight" } } }
                @if as_they_are > 0 {
                    dt { "Served as they are" } dd {
                        (as_they_are)
                        span class="dim" {
                            @if c.narrow > 0 { " · " (c.narrow) " small enough already" }
                            @if c.unsupported > 0 { " · " (c.unsupported) " of a kind not read yet" }
                        }
                    }
                }
            }
            @if !c.reasons.is_empty() {
                ul class="st-reasons dim small" {
                    @for (why, n) in &c.reasons {
                        li { (n) " × " (why) }
                    }
                }
            }
            @if c.failed > 0 {
                form class="st-foot" method="post" action="/jobs/copies" {
                    button class="btn" type="submit" { "Try failed pages again" }
                }
            }
        }
    }
}

// Trash.

/// A thing in the trash as the page lists it.
pub struct TrashRow<'a> {
    pub item: &'a TrashItem,
    /// The library it was in, by name.
    pub library: String,
    /// Books in it (a series' volumes).
    pub books: usize,
    pub colour: String,
}

/// What `/trash` shows.
/// The trash items of other accounts' own libraries, and of them those
/// that removed accounts left, which the admin may delete unseen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Others {
    pub items: usize,
    pub bytes: u64,
    pub removed: usize,
    pub removed_bytes: u64,
}

pub struct TrashPage<'a> {
    /// The originals optimizations kept for Undo (the admin's), and how
    /// many days they are kept (0: until freed).
    pub kept: &'a [crate::storage::KeptLine],
    pub kept_days: i64,
    pub admin: bool,
    /// The keep time in days; 0: until emptied.
    pub days: i64,
    pub rows: &'a [TrashRow<'a>],
    /// Every item, and their bytes.
    pub total: usize,
    pub bytes: u64,
    /// What is in other accounts' own libraries (the admin's): counted
    /// on the storage page, never named here.
    pub others: Others,
    /// Whether every item is shown.
    pub all: bool,
    pub done: Option<Markup>,
}

/// Items shown before Show all.
pub const TRASH_PAGE: usize = 50;

/// Where an item was: `Manga / Starfall` (its library, then its folder).
fn was_in(row: &TrashRow<'_>) -> String {
    let parent = row.item.from.rsplit_once('/').map_or("", |(d, _)| d);
    let inner = parent.split_once('/').map_or("", |(_, rest)| rest);
    if inner.is_empty() || row.item.kind == "series" {
        row.library.clone()
    } else {
        format!("{} / {}", row.library, inner.replace('/', " / "))
    }
}

/// What other accounts' own libraries put in the trash: how much, never
/// what. What removed accounts left, the admin may delete now.
fn others_in_trash(o: &Others) -> Markup {
    html! {
        section class="st-card st-line" {
            div class="grow" {
                h2 { "From people's own libraries" }
                p class="dim small" {
                    (plural(o.items as i64, ("item", "items"))) " · " (human_size(o.bytes)) ", not listed: what is in them is theirs to restore or delete. A guest's come back if it is made a user again."
                    @if o.removed > 0 {
                        " " (plural(o.removed as i64, ("item", "items"))) " (" (human_size(o.removed_bytes)) ") are what removed accounts left."
                    }
                }
            }
            @if o.removed > 0 {
                button class="btn danger" type="button" popovertarget="removed" { "Delete those for good…" }
                div id="removed" class="st-pop" popover {
                    form class="st-form" method="post" action="/trash" {
                        h2 { "Delete what removed accounts left?" }
                        p class="dim small" { "The " (plural(o.removed as i64, ("item", "items"))) " (" (human_size(o.removed_bytes)) ") are deleted for good, unseen. This can't be undone." }
                        div class="st-foot" {
                            button class="btn danger-fill" type="submit" name="action" value="removed" { "Delete for good" }
                            button class="btn" type="button" popovertarget="removed" popovertargetaction="hide" { "Cancel" }
                        }
                    }
                }
            }
        }
    }
}

pub fn trash(p: &TrashPage<'_>) -> Markup {
    let now = crate::accounts::now();
    let left = |at: i64| (at + p.days * 86_400 - now).div_euclid(86_400).max(0);
    html! {
        (head(Here::Trash, html! {
            (plural(p.total as i64, ("item", "items"))) " · " (human_size(p.bytes)) ". The trash sits on the same drive as the books, so deleting and restoring are instant."
        }, html! {
            @if p.total > 0 {
                button class="btn danger" type="button" popovertarget="empty" { "Empty trash…" }
            }
        }))
        @if let Some(d) = &p.done { (d) }
        @if p.total > 0 {
            div id="empty" class="st-pop" popover {
                form class="st-form" method="post" action="/trash" {
                    h2 { "Empty the trash?" }
                    p class="dim small" { "The " (plural(p.total as i64, ("item", "items"))) " (" (human_size(p.bytes)) ") are deleted for good. This can't be undone." }
                    div class="st-foot" {
                        button class="btn danger-fill" type="submit" name="action" value="empty" { "Delete everything for good" }
                        button class="btn" type="button" popovertarget="empty" popovertargetaction="hide" { "Cancel" }
                    }
                }
            }
        }
        section class="st-card st-line" {
            div class="grow" {
                h2 { "Keep things for" }
                p class="dim small" { "After that they are deleted for good." }
            }
            @if p.admin {
                form class="st-seg" method="post" action="/trash" {
                    input type="hidden" name="action" value="keep";
                    @for (d, label) in [(7, "7 days"), (14, "14 days"), (30, "30 days"), (90, "90 days"), (0, "Until emptied")] {
                        button type="submit" name="days" value=(d) aria-pressed=(if d == p.days { "true" } else { "false" }) { (label) }
                    }
                }
            } @else {
                b { @if p.days > 0 { (p.days) " days" } @else { "Until emptied" } }
            }
        }
        @if p.others.items > 0 { (others_in_trash(&p.others)) }
        @if !p.kept.is_empty() { (kept_in_trash(p)) }
        @if p.rows.is_empty() {
            (super::parts::state(super::parts::State {
                tone: super::parts::Tone::Done,
                place: "Trash · empty",
                icon: Icon::Trash,
                title: if p.others.items > 0 { "Nothing here you can see" } else { "The trash is empty" },
                text: html! { "A delete moves things here first: they stay for the keep time, then go for good. Restore puts them back where they were." },
                next: html! { a class="btn" href="/" { "Back to library" } },
            }))
        } @else {
            form class="st-card" method="post" action="/trash" {
                div class="st-card-head" {
                    h2 { "In the trash" }
                    span class="dim small" { "Restore puts things back where they were; a name that is taken gets “(2)”." }
                }
                div class="st-rows" {
                    @for r in p.rows {
                        @let t = r.item;
                        @let l = left(t.at);
                        div class="st-row st-trash" {
                            input type="checkbox" name="t" value=(t.id) aria-label={ "Pick " (t.name) };
                            span class={ "st-thumb" @if t.kind == "series" { " stack" } } style={ "--c:" (r.colour) } {}
                            span class="grow" {
                                b { (t.name) @if t.kind == "series" { " (" (plural(r.books as i64, ("volume", "volumes"))) ")" } }
                                span class="dim" { "Was in " (was_in(r)) }
                            }
                            span class="st-size dim small" { (human_size(t.size.max(0) as u64)) br; "by " (t.by) }
                            span class={ "st-left" @if p.days > 0 && l <= 3 { " soon" } } {
                                @if p.days > 0 {
                                    span class="small" { (plural(l, ("day left", "days left"))) }
                                    span class="bar" style={ "--p:" (l * 100 / p.days.max(1)) } {}
                                } @else {
                                    span class="small dim" { "Deleted " (ago(t.at, now)) }
                                }
                            }
                            span class="st-acts" {
                                button class="btn" type="submit" name="one" value={ "restore:" (t.id) } { "Restore" }
                                button class="btn danger" type="submit" name="one" value={ "erase:" (t.id) } { "Delete for good" }
                            }
                        }
                    }
                }
                div class="st-foot" {
                    span class="dim small grow" {
                        "Showing " (p.rows.len()) " of " (p.total) " · newest first"
                    }
                    button class="btn" type="submit" name="action" value="restore" { "Restore selected" }
                    button class="btn danger" type="submit" name="action" value="erase" { "Delete selected" }
                    @if !p.all && p.rows.len() < p.total { a class="st-more" href="/trash?all" { "Show all" } }
                }
            }
        }
    }
}

/// The originals optimizations kept for Undo, in the trash too: each
/// deleted early from here, which ends that optimization's Undo.
fn kept_in_trash(p: &TrashPage<'_>) -> Markup {
    let now = crate::accounts::now();
    let left = |at: i64| (at + p.kept_days * 86_400 - now).div_euclid(86_400).max(0);
    let bytes: u64 = p.kept.iter().map(|k| k.before).sum();
    html! {
        section class="st-card" aria-label="Originals kept for Undo" {
            div class="st-card-head" {
                h2 { "Originals kept for Undo" }
                span class="dim small" {
                    (human_size(bytes)) " · the books' files before an optimization. "
                    @if p.kept_days > 0 { "Deleted by themselves after " (p.kept_days) " days" } @else { "Kept until deleted" }
                    "; deleting one now ends its Undo in Jobs."
                }
            }
            div class="st-rows" {
                @for k in p.kept {
                    @let id = format!("kept-{}", k.op);
                    div class="st-row" {
                        span class="grow" {
                            b { @if k.title.is_empty() { "An optimization" } @else { (k.title) } " (" (plural(k.books, ("book", "books"))) ")" }
                            span class="dim" { "by " (if k.by.is_empty() { "the worker" } else { k.by.as_str() }) " · " (human_size(k.before)) " → " (human_size(k.after)) }
                        }
                        span class="st-size dim small" { (human_size(k.before)) }
                        span class="dim small sg-left" { @if p.kept_days > 0 { (plural(left(k.at), ("day left", "days left"))) } @else { "until deleted" } }
                        button class="btn danger" type="button" popovertarget=(id) { "Delete now…" }
                        div id=(id) class="st-pop" popover {
                            form class="st-form" method="post" action="/storage/free" {
                                input type="hidden" name="op" value=(k.op);
                                input type="hidden" name="back" value="trash";
                                h2 { "Delete these originals?" }
                                p class="dim small" { (human_size(k.before)) " are deleted for good, and this optimization can't be undone after. The optimized books stay." }
                                div class="st-foot" {
                                    button class="btn danger-fill" type="submit" { "Delete " (human_size(k.before)) }
                                    button class="btn" type="button" popovertarget=(id) popovertargetaction="hide" { "Cancel" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// The upload log.

/// One drop in the log.
pub struct Drop<'a> {
    /// `2026-11-29 21:02 UTC · mirelle → library “Manga”`.
    pub head: &'a str,
    pub summary: &'a str,
    /// `name: why`.
    pub failed: &'a [String],
}

/// What `/uploads` shows.
pub struct UploadsPage<'a> {
    pub month: &'a str,
    /// The months to switch to, oldest first.
    pub months: &'a [String],
    pub drops: &'a [Drop<'a>],
}

/// `29 Nov 21:02 · mirelle → Manga`, from an entry's head.
fn drop_title(head: &str) -> String {
    let Some((when, rest)) = head.split_once(" UTC · ") else {
        return head.to_owned();
    };
    let (by, lib) = rest.rsplit_once(" → library “").unwrap_or((rest, ""));
    let lib = lib.strip_suffix('”').unwrap_or(lib);
    let when = match (when.get(5..7), when.get(8..10), when.get(11..)) {
        (Some(m), Some(d), Some(time)) => {
            let m: usize = m.parse().unwrap_or(1);
            let d: u32 = d.parse().unwrap_or(1);
            let months = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            format!("{d} {} {time}", months[m.clamp(1, 12) - 1])
        }
        _ => when.to_owned(),
    };
    format!("{when} · {by} → {lib}")
}

pub fn uploads(p: &UploadsPage<'_>) -> Markup {
    html! {
        (head(Here::Uploads, html! {
            "One entry per drop. Files that went in fine are only counted; every one that didn't is written out with its reason. Kept as "
            code { "logs/uploads-" (p.month) ".log" } " in the data folder."
        }, html! {
            nav class="seg st-months" aria-label="Month" {
                @for m in p.months {
                    a href={ "/uploads?m=" (m) } aria-current=[(m == p.month).then_some("true")] { (m) }
                }
            }
        }))
        section class="st-card" {
            @if p.drops.is_empty() {
                p class="dim small" { "No drops this month." }
            } @else {
                div class="st-rows" {
                    @for d in p.drops {
                        @let ok = d.failed.is_empty();
                        div class="st-row st-drop" {
                            span class={ "st-dot " (if ok { "ok" } else { "bad" }) } { (icon(if ok { Icon::Check } else { Icon::CircleAlert })) }
                            div class="grow" {
                                b { (drop_title(d.head)) }
                                span class="dim" { (d.summary) }
                                @if !ok {
                                    ul class="st-fails" {
                                        @for f in d.failed {
                                            @let (name, why) = f.split_once(": ").unwrap_or((f, ""));
                                            li { (icon(Icon::X)) span { code { (name) } span { (why) } } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// Takeout.

/// One part of a takeout.
pub struct Part {
    pub size: u64,
    pub series: usize,
    /// Its first and last series.
    pub first: String,
    pub last: String,
}

/// A takeout kept.
pub struct TakeoutRow {
    pub id: i64,
    pub title: String,
    pub expires: i64,
    pub parts: Vec<Part>,
    pub bytes: u64,
    pub left_out: Vec<(String, String)>,
}

/// What may be taken out: a library (or `trash`, a guest's libraries kept
/// in the trash), its name and a line under it.
pub struct Choice {
    pub value: String,
    pub name: String,
    pub line: String,
    pub colour: &'static str,
}

/// What `/takeout` shows.
pub struct TakeoutPage<'a> {
    pub choices: &'a [Choice],
    /// The choice picked first.
    pub picked: Option<&'a str>,
    pub takeouts: &'a [TakeoutRow],
    pub done: Option<&'a str>,
    pub error: Option<&'a str>,
    /// The admin: it may restore a takeout here.
    pub admin: bool,
}

/// The parts of a plan: each one's bytes, series, first and last series.
pub fn parts_of(plan: &crate::takeout::Plan, sizes: &[u64]) -> Vec<Part> {
    plan.chunks
        .iter()
        .zip(sizes)
        .map(|(chunk, &size)| {
            let mut series: Vec<&str> = Vec::new();
            for p in chunk {
                if let crate::takeout::Part::Blob { name, .. } = p {
                    let dir = name.rsplit_once('/').map_or("", |(d, _)| d);
                    // `Library/Series`, or the library itself.
                    let s = dir.rsplit('/').next().unwrap_or(dir);
                    if series.last() != Some(&s) {
                        series.push(s);
                    }
                }
            }
            let first = series.first().copied().unwrap_or_default().to_owned();
            let last = series.last().copied().unwrap_or_default().to_owned();
            series.sort_unstable();
            series.dedup();
            Part {
                size,
                series: series.len(),
                first,
                last,
            }
        })
        .collect()
}

pub fn takeout(p: &TakeoutPage<'_>) -> Markup {
    let now = crate::accounts::now();
    let picked = p
        .picked
        .filter(|v| p.choices.iter().any(|c| c.value == *v))
        .or_else(|| p.choices.first().map(|c| c.value.as_str()));
    html! {
        (head(Here::Takeout, html! { "A library as ZIP files of its folders, to keep or move elsewhere. Each part is made while it downloads, so nothing extra is stored on the server." }, html! {}))
        (notes(p.done, p.error))
        div class="st-two st-takeout" {
            form class="st-card st-form" method="post" action="/takeout" {
                h2 { "Which library" }
                @if p.choices.is_empty() {
                    p class="dim small" { "There is nothing for you to take out: a takeout is of your own libraries (the admin's: any)." }
                } @else {
                    div class="st-choices" {
                        @for c in p.choices {
                            label class="st-choice" {
                                input type="radio" name="l" value=(c.value) checked[Some(c.value.as_str()) == picked];
                                span class="dot" style={ "--c:" (c.colour) } {}
                                span class="grow" { b { (c.name) } span class="dim" { (c.line) } }
                            }
                        }
                    }
                    p class="dim small" { "You can take out the libraries you own; the admin can also take out the shared ones." }
                    div { button class="btn primary" type="submit" { "Make the parts" } }
                }
            }
            div class="st-stack" {
                @if p.takeouts.is_empty() {
                    section class="st-card" {
                        h2 { "Parts" }
                        p class="dim small" { "Pick a library and make its parts: ZIP files of under 4 GB that any tool opens, kept for 7 days. Each resumes if a download is cut off." }
                    }
                }
                @for t in p.takeouts {
                    section class="st-card" {
                        div class="st-card-head" {
                            h2 { (t.title) " in " (plural(t.parts.len() as i64, ("part", "parts"))) }
                            span class="dim small" { (human_size(t.bytes)) " together · until " (short_date(t.expires, now)) }
                        }
                        div class="st-rows" {
                            @for (i, part) in t.parts.iter().enumerate() {
                                div class="st-row" {
                                    span class="st-num" { (i + 1) }
                                    span class="grow" {
                                        b { "Part " (i + 1) " of " (t.parts.len())
                                            @if !part.first.is_empty() { " · " (part.first) @if part.last != part.first { " – " (part.last) } } }
                                        span class="dim" { (human_size(part.size)) " · " (plural(part.series as i64, ("series", "series"))) }
                                    }
                                    a class="btn" href={ "/takeout/" (t.id) "/" (i + 1) } download { (icon(Icon::Download)) "Download ZIP" }
                                }
                            }
                        }
                        @for (name, why) in &t.left_out {
                            p class="dim small" { "Left out: " (name) ": " (why) "." }
                        }
                        div class="st-foot" {
                            p class="dim small grow" { "Folders, file names, " code { "metadata.json" } " and covers are kept as they are on the server; your reading progress is in " code { "koma-takeout.json" } "." }
                            form method="post" action="/takeout/remove" {
                                input type="hidden" name="id" value=(t.id);
                                button class="btn" type="submit" { "Remove" }
                            }
                        }
                    }
                }
            }
        }
        @if p.admin { (restore_card()) }
    }
}

/// Restoring a takeout from its ZIP parts (the admin's): the script sends
/// them (assets/ui/settings.js), the worker restores them.
fn restore_card() -> Markup {
    html! {
        section class="st-card" data-restore {
            div class="st-card-head" {
                h2 { "Restore a takeout" }
                span class="dim small" { "Its ZIP parts as you downloaded them: no need to unpack them" }
            }
            p class="dim small" {
                "Pick every part of one takeout. They are sent in pieces that pick up again after a dropped connection; then every book is checked against the takeout, each library comes back under its name (made if there is none, shared or yours as it was) with its details and your reading progress. "
                "It is one change on Jobs, which Undo takes back. The server needs free space for the books and one part more."
            }
            input type="file" multiple accept=".zip,application/zip" hidden;
            div class="st-rows" data-restore-list {}
            p class="dim small" data-restore-note hidden {}
            div class="st-foot" {
                noscript { p class="dim small grow" { "Sending the parts needs JavaScript." } }
                button class="btn" type="button" data-restore-pick hidden { "Choose the ZIP parts…" }
                button class="btn primary" type="button" data-restore-go hidden { "Restore" }
            }
        }
    }
}

// Storage (M9, wave 4b).

/// `1.1 TB`, a share of a total as a bar's flex.
fn share(bytes: u64) -> String {
    format!("flex:{}", (bytes / 1_000_000).max(1))
}

pub fn storage(s: &crate::storage::Storage, all: bool, done: Option<Markup>) -> Markup {
    let now = crate::accounts::now();
    let total = s.books + s.copies + s.old_copies.1 + s.kept.1 + s.trash.1 + s.catalogue;
    let mut parts = vec![
        ("Books", s.books, "var(--accent)"),
        ("Page copies", s.copies, "var(--ok)"),
    ];
    // Shown until the worker has removed them all.
    if s.old_copies.0 > 0 {
        parts.push(("Old page copies", s.old_copies.1, "var(--line)"));
    }
    parts.extend([
        ("Kept originals", s.kept.1, "var(--warn)"),
        ("Trash", s.trash.1, "var(--danger)"),
        ("Catalogue", s.catalogue, "var(--dim)"),
    ]);
    let saved = s.converted.1.saturating_sub(s.converted.2);
    let left = |at: i64| (at + s.days * 86_400 - now).div_euclid(86_400).max(0);
    html! {
        (head(Here::Storage, html! {
            "Koma-1 uses " (human_size(total)) " of the data drive"
            @if let Some((free, _)) = s.disk { "; " (human_size(free)) " is free" }
            ". Every book is stored once, by its bytes, however many places it is in."
        }, html! {}))
        @if let Some(d) = &done { (d) }
        section class="st-card" aria-label="What takes the space" {
            div class="st-card-head" { h2 { "What takes the space" } span class="dim small" { (human_size(total)) " in all" } }
            div class="sg-stack" role="img" aria-label={
                @for (i, (name, bytes, _)) in parts.iter().enumerate() { @if i > 0 { ", " } (name) " " (human_size(*bytes)) }
            } {
                @for (_, bytes, colour) in &parts { @if *bytes > 0 { i style={ (share(*bytes)) ";background:" (colour) } {} } }
            }
            div class="sg-legend" {
                @for (name, bytes, colour) in &parts {
                    span { s style={ "background:" (colour) } {} (name) " " b { (human_size(*bytes)) } }
                }
            }
            @if s.old_copies.0 > 0 {
                p class="dim small" {
                    (plural(s.old_copies.0, ("old page copy", "old page copies")))
                    " from before this version: removed in the background as their pages get new ones."
                }
            }
        }
        div class="st-two" {
            section class="st-card" aria-label="Saved by optimizing" {
                h2 { "Saved by optimizing" }
                span class="sg-big ok" { (human_size(saved)) }
                p class="dim small" {
                    @if s.converted.0 == 0 { "No book optimized yet: ✨Optimize… on a series, a collection or a library." }
                    @else {
                        (plural(s.converted.0, ("book", "books"))) " optimized, " (human_size(s.converted.1)) " → " (human_size(s.converted.2)) "."
                        @if s.kept.0 > 0 { " Undo is still possible for the " (s.kept.0) " whose originals are kept." }
                    }
                }
            }
            section class="st-card" aria-label="Saved by storing once" {
                h2 { "Saved by storing once" }
                span class="sg-big" { (human_size(s.once.1)) }
                p class="dim small" {
                    @if s.once.0 == 0 { "No book is in two places." }
                    @else { (plural(s.once.0, ("book", "books"))) " in another place too, or added twice, take no more space." }
                }
            }
        }
        section class="st-card" aria-label="Libraries" {
            div class="st-card-head" { h2 { "Libraries" } span class="dim small" { "Books only: page copies, the trash and kept originals are above." } }
            table class="sg-table" {
                thead { tr { th { "Library" } th class="num" { "Books" } th class="num" { "Size" } th class="wide" { "Optimized" } th class="num" { "Saved" } th class="wide" {} } }
                tbody {
                    @for l in &s.libraries {
                        tr {
                            td { span class="dot" style={ "--c:" (l.library.colour.1) } {} (l.library.name) @if l.library.owner().is_some() { " " span class="dim small" { "private" } } }
                            td class="num" { (l.books) }
                            td class="num" { (human_size(l.size)) }
                            td class="wide" {
                                span class="dim small" { @if l.converted == 0 { "none" } @else { (plural(l.converted, ("book", "books"))) } }
                                span class="bar sg-mini" style={ "--p:" ((l.converted * 100).checked_div(l.books).unwrap_or(0)) } {}
                            }
                            td class="num" { @if l.saved > 0 { (human_size(l.saved)) } @else { span class="dim" { "—" } } }
                            td class="num wide" {
                                @if l.convert {
                                    a class="btn small" href={ "/convert?l=" (crate::libraries::encode_path_part(&l.library.folder)) } { "✨Optimize…" }
                                }
                            }
                        }
                    }
                }
            }
        }
        section class="st-card" id="biggest" aria-label="Biggest books not optimized yet" {
            div class="st-card-head" { h2 { "Biggest books not optimized yet" } span class="dim small" { "EPUBs and books optimized already are left out." } }
            @if s.biggest.is_empty() {
                p class="dim small" { "Every book is optimized." }
            } @else {
                div class="st-rows" {
                    @for b in &s.biggest {
                        div class="st-row" {
                            span class="st-thumb" style={ "--c:" (b.colour) } {}
                            span class="grow" { a href={ "/s/" (b.series) } { b { (b.label) } } span class="dim" { (b.about) } }
                            span class="sg-size" { (human_size(b.size)) }
                            @match b.left {
                                None => a class="btn small" href={ "/convert?b=" (b.id) } { "✨Optimize…" },
                                Some(why) => span class="dim small sg-why" { "Left: " (why) },
                            }
                        }
                    }
                }
                div class="st-line sg-foot" {
                    span class="dim small grow" { (s.biggest.len()) " of " (s.not_converted) " books not optimized yet" }
                    @if !all && s.not_converted as usize > s.biggest.len() { a class="st-more" href="/storage?all#biggest" { "Show " (crate::storage::BIGGEST_ALL) } }
                }
            }
        }
        section class="st-card" id="kept" aria-label="Kept originals" {
            div class="st-card-head" {
                h2 { "Kept originals" }
                span class="dim small" { (plural(s.kept.0, ("book", "books"))) " · " (human_size(s.kept.1)) " · for Undo of an optimization" }
            }
            div class="st-line" {
                p class="dim small grow" {
                    "Kept " @if s.days > 0 { "for " (s.days) " days, then freed" } @else { "until freed" } ". Freeing one early ends its Undo."
                }
                form class="st-seg" method="post" action="/storage/keep" {
                    @for d in crate::convert::KEEP_CHOICES {
                        button type="submit" name="days" value=(d) aria-pressed=(if d == s.days { "true" } else { "false" }) {
                            @if d > 0 { (d) " days" } @else { "Until removed" }
                        }
                    }
                }
            }
            @if !s.kept_lines.is_empty() {
                div class="st-rows" {
                    @for k in &s.kept_lines {
                        @let id = format!("free-{}", k.op);
                        div class="st-row" {
                            span class="grow" {
                                b { @if k.title.is_empty() { "An optimization" } @else { (k.title) } " (" (plural(k.books, ("book", "books"))) ")" }
                                span class="dim" { "by " (if k.by.is_empty() { "the worker" } else { k.by.as_str() }) " · " (human_size(k.before)) " → " (human_size(k.after)) }
                            }
                            span class="sg-size" { (human_size(k.before)) }
                            span class="dim small sg-left" { @if s.days > 0 { (plural(left(k.at), ("day", "days"))) " left" } @else { "until freed" } }
                            button class="btn small danger" type="button" popovertarget=(id) { "Free now…" }
                            div id=(id) class="st-pop" popover {
                                form class="st-form" method="post" action="/storage/free" {
                                    input type="hidden" name="op" value=(k.op);
                                    h2 { "Free these originals?" }
                                    p class="dim small" { (human_size(k.before)) " are freed for good, and Undo of this optimization ends. The optimized books stay." }
                                    div class="st-foot" {
                                        button class="btn danger-fill" type="submit" { "Free " (human_size(k.before)) }
                                        button class="btn" type="button" popovertarget=(id) popovertargetaction="hide" { "Cancel" }
                                    }
                                }
                            }
                        }
                    }
                }
                div class="st-line sg-foot" {
                    span class="dim small grow" { "One line per optimization · the newest first" }
                    button class="btn small danger" type="button" popovertarget="free-all" { "Free all now…" }
                    div id="free-all" class="st-pop" popover {
                        form class="st-form" method="post" action="/storage/free" {
                            input type="hidden" name="all" value="1";
                            h2 { "Free every kept original?" }
                            p class="dim small" { (human_size(s.kept.1)) " are freed for good, and no optimization can be undone after. The optimized books stay." }
                            div class="st-foot" {
                                button class="btn danger-fill" type="submit" { "Free " (human_size(s.kept.1)) }
                                button class="btn" type="button" popovertarget="free-all" popovertargetaction="hide" { "Cancel" }
                            }
                        }
                    }
                }
            }
        }
        section class="st-card st-line" aria-label="Trash" {
            div class="grow" {
                h2 { "Trash" }
                p class="dim small" {
                    (plural(s.trash.0, ("item", "items"))) " · " (human_size(s.trash.1))
                    ", kept " @if s.trash_days > 0 { (s.trash_days) " days" } @else { "until emptied" } "."
                }
            }
            a class="btn" href="/trash" { "Open the trash" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trash_lists_kept_originals_to_delete_early() {
        let kept = [crate::storage::KeptLine {
            op: 42,
            title: "Optimize Starfall".into(),
            by: "mirelle".into(),
            preset: "default".into(),
            books: 3,
            before: 5_100_000_000,
            after: 1_200_000_000,
            at: crate::accounts::now(),
        }];
        let page = |kept: &[crate::storage::KeptLine]| {
            trash(&TrashPage {
                kept,
                kept_days: 30,
                admin: true,
                days: 30,
                rows: &[],
                total: 0,
                bytes: 0,
                others: Others::default(),
                all: false,
                done: None,
            })
            .into_string()
        };
        let p = page(&kept);
        assert!(p.contains("Originals kept for Undo"), "{p}");
        assert!(p.contains("Optimize Starfall"), "{p}");
        assert!(p.contains("name=\"op\" value=\"42\""), "{p}");
        assert!(p.contains("name=\"back\" value=\"trash\""), "{p}");
        assert!(!page(&[]).contains("Originals kept for Undo"));
    }

    #[test]
    fn the_trash_counts_what_others_own_without_naming_it() {
        let page = |others: Others| {
            trash(&TrashPage {
                kept: &[],
                kept_days: 0,
                admin: true,
                days: 30,
                rows: &[],
                total: 0,
                bytes: 0,
                others,
                all: false,
                done: None,
            })
            .into_string()
        };
        let p = page(Others {
            items: 3,
            bytes: 25_000_000_000,
            removed: 2,
            removed_bytes: 24_000_000_000,
        });
        assert!(p.contains("3 items · 25 GB, not listed"), "{p}");
        assert!(
            p.contains("2 items (24 GB) are what removed accounts left"),
            "{p}"
        );
        assert!(p.contains("value=\"removed\""), "{p}");
        // A guest's only: counted, nothing to delete.
        let p = page(Others {
            items: 1,
            bytes: 1_000,
            ..Others::default()
        });
        assert!(p.contains("1 item · "), "{p}");
        assert!(!p.contains("value=\"removed\""), "{p}");
        assert!(!page(Others::default()).contains("people's own libraries"));
    }

    #[test]
    fn an_upload_logs_head_reads_short() {
        assert_eq!(
            drop_title("2026-11-29 21:02 UTC · mirelle → library “Manga”"),
            "29 Nov 21:02 · mirelle → Manga"
        );
        assert_eq!(drop_title("odd"), "odd");
    }

    #[test]
    fn a_job_says_how_long_is_left() {
        let s = OpState {
            id: 1,
            state: "running".into(),
            done: 8,
            total: 12,
            message: String::new(),
            started: 1000,
            finished: None,
        };
        assert_eq!(progress_text(&s, "move", 1080), "8 of 12 · about 40 s left");
        assert_eq!(
            progress_text(&s, "move", 1000 + 8 * 60),
            "8 of 12 · about 4 min left"
        );
    }

    #[test]
    fn a_takeouts_parts_name_their_first_and_last_series() {
        let blob = |name: &str| crate::takeout::Part::Blob {
            name: name.into(),
            len: 1,
            crc: 0,
            hash: blake3::hash(name.as_bytes()),
            ext: "cbz".into(),
        };
        let plan = crate::takeout::Plan {
            chunks: vec![
                vec![
                    blob("Manga/Moonforge/Moonforge v01.cbz"),
                    blob("Manga/Moonforge/Moonforge v02.cbz"),
                    blob("Manga/Starfall/Starfall v01.cbz"),
                ],
                vec![blob("Manga/Tidewater/Tidewater v01.cbz")],
            ],
            left_out: Vec::new(),
        };
        let parts = parts_of(&plan, &[10, 20]);
        assert_eq!(
            (
                parts[0].series,
                parts[0].first.as_str(),
                parts[0].last.as_str()
            ),
            (2, "Moonforge", "Starfall")
        );
        assert_eq!((parts[1].series, parts[1].size), (1, 20));
    }
}
