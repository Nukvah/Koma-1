//! A series (docs/UI/series/Series.html, Select.html, Phone.html): a
//! banner tinted by its cover with its facts, summary and genres, Read on
//! and its other actions; then its volumes as a grid of covers, the one it
//! reads on ringed, each with a download. Select mode (wave 2-2) folds the
//! banner into a slim header, turns the volumes into checkboxes and puts
//! what can be done with them in a floating bar.
//!
//! Without a script everything works: the summary opens with a checkbox,
//! the ⋯ menu is a `<details>`, Select all and Select unread are links and
//! the bar's buttons submit the form. The series' script
//! (assets/ui/series.js) adds the count and size of what is picked, picks
//! in place and R to read on.

use maud::{Markup, html};

use super::assets;
use super::icons::{Icon, icon};
use super::library::{capitalised, picture, plural, short_book, tint};
use super::parts::fit;
use super::shell::{Here, Shell, page};
use crate::auth::Viewer;
use crate::catalog::{Cover, SeriesAbout};
use crate::html::human_size;
use crate::libraries::{Direction, Library, encode_path_part};

/// A summary longer than this is clipped, with More to open it.
const LONG_SUMMARY: usize = 240;
/// A title longer than this is set smaller.
const LONG_NAME: usize = 48;

/// How far the account is in one volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Not begun; `new` if it came in lately ([`super::library::NEW_FOR`]).
    Unread { new: bool },
    /// Begun: at page (or chapter) `at`, `percent` through, when
    /// (`when`, Unix seconds).
    At { at: i64, percent: u8, when: i64 },
    /// Finished.
    Done,
}

impl Progress {
    /// From a position: page or chapter `at` of `length`, kept at `when`;
    /// none, it is unread (new if it came in at `added`, `now`).
    pub fn of(position: Option<(i64, i64)>, length: i64, added: i64, now: i64) -> Progress {
        match position {
            Some((at, _)) if at >= length && length > 0 => Progress::Done,
            Some((at, when)) if at > 0 => Progress::At {
                at,
                percent: (at * 100 / length.max(1)).clamp(1, 99) as u8,
                when,
            },
            _ => Progress::Unread {
                new: now - added < super::library::NEW_FOR,
            },
        }
    }

    fn strip(self) -> u8 {
        match self {
            Progress::At { percent, .. } => percent,
            _ => 0,
        }
    }
}

/// A volume (a book of the series) as its page shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub id: i64,
    /// "Volume 7", "Chapter 12", else its name.
    pub label: String,
    /// Its number, if its details have one.
    pub number: Option<f64>,
    /// Pages, or chapters for an EPUB.
    pub length: i64,
    pub epub: bool,
    /// Bytes.
    pub size: u64,
    pub progress: Progress,
    pub cover: Option<Cover>,
    /// A photo set's videos (M10): how many, and their length in all
    /// (milliseconds). `length` counts them with the photos.
    pub videos: (i64, u64),
}

impl Volume {
    fn reader(&self, at: i64) -> String {
        if self.epub {
            format!("/e/{}/{}", self.id, at.max(1))
        } else {
            format!("/r/{}/{}", self.id, at.max(1))
        }
    }

    /// Where it opens: where the account is in it, else its start.
    fn url(&self) -> String {
        match self.progress {
            Progress::At { at, .. } => self.reader(at),
            _ => self.reader(1),
        }
    }

    /// The number on its cover: "07", "12.5".
    fn badge(&self) -> Option<String> {
        let n = self.number?;
        Some(if n.fract() == 0.0 {
            format!("{:02}", n as i64)
        } else {
            format!("{n}")
        })
    }

    /// "188 pages · 140 MB".
    fn facts(&self) -> String {
        let length = if self.epub {
            plural(self.length, ("chapter", "chapters"))
        } else {
            plural(self.length, ("page", "pages"))
        };
        format!("{length} · {}", human_size(self.size))
    }

    fn done(&self) -> bool {
        self.progress == Progress::Done
    }
}

/// Where Read on goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The volume (by index) read last and not finished, at its page.
    On(usize),
    /// Every volume begun is finished: the first unread one after the
    /// last finished, from its start.
    Next(usize),
    /// Nothing begun, or every volume finished: the first, from the start.
    FromStart,
}

impl Start {
    /// Where the account reads on in `volumes` (in reading order).
    pub fn of(volumes: &[Volume]) -> Start {
        let begun = volumes
            .iter()
            .enumerate()
            .filter_map(|(i, v)| match v.progress {
                Progress::At { when, .. } => Some((i, when)),
                _ => None,
            })
            .max_by_key(|&(i, when)| (when, std::cmp::Reverse(i)));
        if let Some((i, _)) = begun {
            return Start::On(i);
        }
        match volumes.iter().rposition(Volume::done) {
            Some(last) => volumes[last..]
                .iter()
                .position(|v| !v.done())
                .map(|i| last + i)
                .or_else(|| volumes.iter().position(|v| !v.done()))
                .map_or(Start::FromStart, Start::Next),
            None => Start::FromStart,
        }
    }

    /// Where Read on goes in `volumes`: the volume at its page, else the
    /// first from its start.
    pub fn url(self, volumes: &[Volume]) -> String {
        match self {
            Start::On(i) => volumes[i].url(),
            Start::Next(i) => volumes[i].reader(1),
            Start::FromStart => volumes.first().map_or_else(String::new, |v| v.reader(1)),
        }
    }

    /// The volume ringed as the one being read.
    fn current(self) -> Option<usize> {
        match self {
            Start::On(i) | Start::Next(i) => Some(i),
            Start::FromStart => None,
        }
    }
}

/// Other series by the series' first author, for the sidebar.
pub struct MoreBy {
    pub author: String,
    /// `(id, name, books, cover)`.
    pub series: Vec<(i64, String, i64, Option<Cover>)>,
}

/// The note at the top after a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// Done; with Undo (the form's action and its `undo` value) if it can
    /// be undone.
    Done {
        text: String,
        undo: Option<(String, String)>,
    },
    /// It failed: why.
    Failed(String),
    /// Still going, in the background.
    Going(String),
}

/// What select mode starts with picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Nothing,
    All,
    Unread,
}

impl Pick {
    /// From the value of `?select`.
    pub fn parse(s: &str) -> Pick {
        match s {
            "all" => Pick::All,
            "unread" => Pick::Unread,
            _ => Pick::Nothing,
        }
    }

    fn picks(self, v: &Volume) -> bool {
        match self {
            Pick::Nothing => false,
            Pick::All => true,
            Pick::Unread => matches!(v.progress, Progress::Unread { .. }),
        }
    }
}

/// A series' page.
pub struct SeriesPage<'a> {
    pub me: &'a Viewer,
    pub libraries: &'a [Library],
    pub library: &'a Library,
    pub id: i64,
    pub name: &'a str,
    /// The collection it is in.
    pub collection: Option<&'a str>,
    pub about: &'a SeriesAbout,
    /// In reading order.
    pub volumes: &'a [Volume],
    /// Shown last to first.
    pub reversed: bool,
    pub more_by: Option<&'a MoreBy>,
    /// The account may organise it: the ⋯ menu, and moving, editing and
    /// deleting in select mode.
    pub organise: bool,
    /// Select mode, and what it starts with picked.
    pub select: Option<Pick>,
    pub note: Option<&'a Note>,
    /// A cosplay set: each variant's photos and videos, in its books' order.
    pub photos: &'a [(
        i64,
        Vec<crate::ui::reader::PageImage>,
        Vec<crate::catalog::Video>,
    )],
    /// The variant tab chosen (`?v=`), else all.
    pub variant: Option<i64>,
}

impl SeriesPage<'_> {
    fn url(&self) -> String {
        format!("/s/{}", self.id)
    }

    /// The page's own URL with the order, for links that keep it.
    fn with(&self, rest: &str) -> String {
        let mut parts = Vec::new();
        if !rest.is_empty() {
            parts.push(rest.to_owned());
        }
        if self.reversed {
            parts.push("order=desc".into());
        }
        if parts.is_empty() {
            self.url()
        } else {
            format!("{}?{}", self.url(), parts.join("&"))
        }
    }

    /// What its books are called: volumes, chapters, else the library's
    /// word.
    fn words(&self) -> (&'static str, &'static str) {
        let all = |p: &str| {
            !self.volumes.is_empty() && self.volumes.iter().all(|v| v.label.starts_with(p))
        };
        if all("Volume ") {
            ("volume", "volumes")
        } else if all("Chapter ") {
            ("chapter", "chapters")
        } else {
            self.library.kind.words().book
        }
    }

    fn size(&self) -> u64 {
        self.volumes.iter().map(|v| v.size).sum()
    }

    fn cover(&self) -> Option<&Cover> {
        self.volumes.first().and_then(|v| v.cover.as_ref())
    }

    fn tint(&self) -> String {
        tint(self.cover(), self.id)
    }
}

/// The breadcrumb: library / collection / series.
fn crumbs(s: &SeriesPage<'_>) -> Markup {
    let l = s.library;
    html! {
        nav class="crumbs" aria-label="Breadcrumb" {
            a href=(l.url()) { (fit(&l.name)) }
            @if let Some(c) = s.collection {
                span { "/" }
                a href={ (l.url()) "?c=" (encode_path_part(c)) } { (fit(c)) }
            }
            span { "/" }
            span class="here" aria-current="page" { (fit(s.name)) }
        }
    }
}

/// The ⋯ menu: the organise actions.
fn more_menu(s: &SeriesPage<'_>, class: &str) -> Markup {
    let id = s.id;
    let all: Vec<String> = s.volumes.iter().map(|v| format!("b={}", v.id)).collect();
    html! {
        details class={ "drop more " (class) } {
            summary class="icon-btn glass-btn" aria-label="More actions" { (icon(Icon::Ellipsis)) }
            div class="drop-menu" role="menu" {
                a class="menu-item" role="menuitem" href={ "/move?s=" (id) } { "Move or rename…" }
                a class="menu-item" role="menuitem" href={ "/naming?s=" (id) } { "Naming standard…" }
                a class="menu-item" role="menuitem" href={ "/add?s=" (id) } { "Add files…" }
                a class="menu-item" role="menuitem" href={ "/details?" (all.join("&")) } { "Edit details…" }
                a class="menu-item" role="menuitem" href={ "/convert?s=" (id) } { "✨Optimize Pages…" }
                hr;
                form method="post" action="/organise" {
                    input type="hidden" name="s" value=(id);
                    button class="menu-item danger" role="menuitem" type="submit" name="action" value="trash-series" {
                        "Delete series"
                    }
                }
            }
        }
    }
}

/// Read on: where the account is, else the start.
fn read_on(s: &SeriesPage<'_>, start: Start) -> Markup {
    let v = s.volumes;
    let (href, text) = match start {
        Start::On(i) => {
            let at = match v[i].progress {
                Progress::At { at, .. } => at,
                _ => 1,
            };
            let place = if v[i].epub {
                format!("ch {at}")
            } else {
                format!("p {at}")
            };
            (
                v[i].url(),
                format!("Read on · {}, {place}", short_book(&v[i].label)),
            )
        }
        Start::Next(i) => (
            v[i].reader(1),
            format!("Read on · {}", short_book(&v[i].label)),
        ),
        Start::FromStart => (
            v.first().map(|f| f.reader(1)).unwrap_or_default(),
            "Read from the start".to_owned(),
        ),
    };
    // Photos are looked at, not read.
    let text = if s.library.kind == crate::libraries::Kind::Cosplay {
        text.replacen("Read", "View", 1)
    } else {
        text
    };
    html! {
        a class="btn light big" href=(href) data-read-on {
            (icon(Icon::Play)) (fit(&text)) kbd { "R" }
        }
    }
}

/// The summary, clipped with More when it is long.
fn summary(text: &str) -> Markup {
    let long = text.chars().count() > LONG_SUMMARY || text.lines().count() > 3;
    html! {
        @if long {
            input type="checkbox" id="more-summary" class="more-toggle" hidden;
            p class="summary clip" { (text) }
            label for="more-summary" class="more-label" {
                span class="when-closed" { "More" }
                span class="when-open" { "Less" }
            }
        } @else {
            p class="summary" { (text) }
        }
    }
}

/// The banner: cover, title, chips, summary, genres, actions.
fn banner(s: &SeriesPage<'_>, start: Start) -> Markup {
    let w = s.words();
    let (epubs, pictures): (Vec<&Volume>, Vec<&Volume>) = s.volumes.iter().partition(|v| v.epub);
    let pages: i64 = pictures.iter().map(|v| v.length - v.videos.0).sum();
    let (videos, video_ms) = pictures
        .iter()
        .fold((0, 0), |(n, ms), v| (n + v.videos.0, ms + v.videos.1));
    let cosplay = s.library.kind == crate::libraries::Kind::Cosplay;
    let page_word = if cosplay {
        ("photo", "photos")
    } else {
        ("page", "pages")
    };
    let chapters: i64 = epubs.iter().map(|v| v.length).sum();
    let download = match s.volumes {
        [one] => format!("/d/{}", one.id),
        _ => format!("/d/s/{}", s.id),
    };
    html! {
        section class="series-banner" style={ "--tint:" (s.tint()) } {
            div class="series-bar" {
                a class="icon-btn glass-btn back" href=(match s.collection {
                    Some(c) => format!("{}?c={}", s.library.url(), encode_path_part(c)),
                    None => s.library.url(),
                }) aria-label={ "Back to " (s.collection.unwrap_or(&s.library.name)) } {
                    (icon(Icon::ChevronLeft))
                }
                (crumbs(s))
                @if s.organise { (more_menu(s, "phone-only")) }
            }
            div class="series-top" {
                span class="cover series-cover" style={ "--c:" (s.tint()) } {
                    @if let Some(c) = s.cover() { (picture(c)) }
                }
                div class="series-text" {
                    h1 class=[(s.name.chars().count() > LONG_NAME).then_some("long")] { (s.name) }
                    div class="chips" {
                        @for a in &s.about.authors {
                            a class="chip glass strong" href={ "/search?q=" (encode_path_part(&format!("author:\"{a}\""))) } { (a) }
                        }
                        span class="chip glass" { (plural(s.volumes.len() as i64, w)) }
                        @if pages > 0 { span class="chip glass" { (plural(pages, page_word)) } }
                        @if videos > 0 {
                            span class="chip glass" {
                                (plural(videos, ("video", "videos")))
                                @if video_ms > 0 { " · " (crate::ui::reader::clock(video_ms)) }
                            }
                        }
                        @if chapters > 0 { span class="chip glass" { (plural(chapters, ("chapter", "chapters"))) } }
                        span class="chip glass" { (human_size(s.size())) }
                        @if !cosplay {
                            span class="chip solid" {
                                @match s.library.direction {
                                    Direction::RightToLeft => { "← Right to left" }
                                    Direction::LeftToRight => { "Left to right →" }
                                }
                            }
                        }
                    }
                    p class="series-facts" {
                        @if let Some(a) = s.about.authors.first() {
                            a href={ "/search?q=" (encode_path_part(&format!("author:\"{a}\""))) } { (a) }
                        }
                        span class="facts-line" {
                            (plural(s.volumes.len() as i64, w))
                            @if pages > 0 { " · " (plural(pages, page_word)) }
                            @if videos > 0 { " · " (plural(videos, ("video", "videos"))) }
                            @if chapters > 0 { " · " (plural(chapters, ("chapter", "chapters"))) }
                            " · " (human_size(s.size()))
                            @if !cosplay {
                                " · "
                                @match s.library.direction {
                                    Direction::RightToLeft => { "← RTL" }
                                    Direction::LeftToRight => { "LTR →" }
                                }
                            }
                        }
                    }
                    div class="series-about" {
                        @if !s.about.summary.is_empty() { (summary(&s.about.summary)) }
                        @if !s.about.genres.is_empty() {
                            div class="genres" {
                                @for g in &s.about.genres {
                                    a href={ "/search?q=" (encode_path_part(&format!("genre:\"{g}\""))) } { (g) }
                                }
                            }
                        }
                    }
                    div class="series-actions" {
                        (read_on(s, start))
                        a class="btn glass" href=(s.with("select")) { "Select" }
                        a class="btn glass" href=(download) download data-no-prefetch {
                            (icon(Icon::Download))
                            span class="wide-only" { "Download all · " (human_size(s.size())) }
                            span class="phone-only" { "Download all" }
                        }
                        @if s.organise { (more_menu(s, "wide-only")) }
                    }
                }
            }
        }
    }
}

/// The note after a change.
pub(crate) fn note(n: &Note) -> Markup {
    match n {
        Note::Done { text, undo } => {
            super::parts::done_note(text, undo.as_ref().map(|(a, v)| (a.as_str(), v.as_str())))
        }
        Note::Failed(text) => html! {
            div class="note danger" role="alert" { (icon(Icon::TriangleAlert)) span class="grow" { (text) } }
        },
        Note::Going(text) => html! {
            div class="note info" role="status" {
                (icon(Icon::Clock)) span class="grow" { (text) }
                a href="/jobs" { "See jobs" }
            }
        },
    }
}

/// A volume's cover: number, tag, strip.
fn cover(v: &Volume, tint_id: i64) -> Markup {
    html! {
        span class="cover" style={ "--c:" (tint(v.cover.as_ref(), tint_id)) } {
            span class="cover-name" aria-hidden="true" { (v.label) }
            @if let Some(c) = &v.cover { (picture(c)) }
            @if let Some(n) = v.badge() { span class="vol-number" aria-hidden="true" { (n) } }
            @match v.progress {
                Progress::Done => { span class="tag quiet" { "READ" } }
                Progress::At { percent, .. } => { span class="tag quiet" { (percent) "%" } }
                Progress::Unread { new: true } => { span class="tag" { "NEW" } }
                Progress::Unread { new: false } => {}
            }
            span class="strip" style={ "--p:" (v.progress.strip()) } {}
        }
    }
}

/// The volumes' heading: how many read, and the order.
fn volumes_head(s: &SeriesPage<'_>) -> Markup {
    let n = s.volumes.len();
    let read = s.volumes.iter().filter(|v| v.done()).count();
    let w = s.words();
    html! {
        div class="vol-head" {
            h2 { (capitalised(w.1)) }
            span class="dim" { (read) " of " (n) " read" }
            span class="bar" style={ "--p:" (read * 100 / n.max(1)) } {}
            span class="grow" {}
            @if n > 1 {
                div class="seg" role="group" aria-label="Order" {
                    a href=(s.url()) aria-current=[(!s.reversed).then_some("true")] { "1 → " (n) }
                    a href={ (s.url()) "?order=desc" } aria-current=[s.reversed.then_some("true")] { (n) " → 1" }
                }
            }
        }
    }
}

fn ordered<'a>(s: &'a SeriesPage<'a>) -> Vec<(usize, &'a Volume)> {
    let mut v: Vec<(usize, &Volume)> = s.volumes.iter().enumerate().collect();
    if s.reversed {
        v.reverse();
    }
    v
}

fn grid(s: &SeriesPage<'_>, start: Start) -> Markup {
    let current = start.current();
    html! {
        div class="vols" {
            @for (i, v) in ordered(s) {
                div class={ "vol" @if v.done() { " done" } @if current == Some(i) { " current" } } {
                    a class="vol-cover" href=(v.url()) aria-label=(v.label) { (cover(v, s.id)) }
                    div class="vol-text" {
                        a class="grow" href=(v.url()) tabindex="-1" {
                            b class="wide-only" { (fit(&v.label)) }
                            b class="phone-only" { (fit(&short_book(&v.label))) }
                            span class="dim wide-only" { (v.facts()) }
                        }
                        a class="icon-btn dl" href={ "/d/" (v.id) } download data-no-prefetch
                            aria-label={ "Download " (v.label) " · " (human_size(v.size)) } {
                            (icon(Icon::Download))
                        }
                    }
                }
            }
        }
    }
}

/// Select mode: the slim header, the volumes as checkboxes, the bar.
fn select(s: &SeriesPage<'_>, pick: Pick) -> Markup {
    let w = s.words();
    html! {
        header class="select-head" {
            span class="mini" style={ "--c:" (s.tint()) } {
                @if let Some(c) = s.cover() { (picture(c)) }
            }
            span class="grow" {
                b { "Select " (w.1) }
                span class="dim" { (s.name) " · " (plural(s.volumes.len() as i64, w)) }
            }
            a class="btn" href=(s.with("select=all")) data-pick="all" { "Select all" }
            a class="btn" href=(s.with("select=unread")) data-pick="unread" { "Select unread" }
            a class="btn light" href=(s.with("")) { "Done" }
        }
        // Not in the form: the note's Undo is a form of its own.
        @if let Some(n) = s.note { (note(n)) }
        form class="picking" method="post" action="/organise" data-select {
            input type="hidden" name="s" value=(s.id);
            div class="vols" {
                @for (_, v) in ordered(s) {
                    label class={ "vol pick" @if v.done() { " done" } } {
                        span class="pick-cover" {
                            (cover(v, s.id))
                            input type="checkbox" name="b" value=(v.id) checked[pick.picks(v)]
                                aria-label=(v.label) data-size=(v.size)
                                data-unread[matches!(v.progress, Progress::Unread { .. })];
                        }
                        span class="vol-text" {
                            span class="grow" {
                                b class="wide-only" { (v.label) }
                                b class="phone-only" { (short_book(&v.label)) }
                                span class="dim wide-only" { (v.facts()) }
                            }
                        }
                    }
                }
            }
            div class="actions" role="toolbar" aria-label={ "Selected " (w.1) } {
                b data-count {
                    span data-n { "Pick " (w.1) ", then" }
                    span class="dim" data-size {}
                }
                button class="btn" type="submit" name="action" value="read" { "Mark read" }
                button class="btn" type="submit" name="action" value="unread" { "Mark unread" }
                button class="btn" type="submit" formmethod="get" formaction={ "/d/s/" (s.id) } { (icon(Icon::Download)) "Download" }
                @if s.organise {
                    button class="btn" type="submit" name="action" value="convert" { "✨Optimize…" }
                    button class="btn" type="submit" name="action" value="details" { "Edit details" }
                    button class="btn primary" type="submit" name="action" value="move" { "Move to…" }
                    button class="btn icon danger-btn" type="submit" name="action" value="trash" aria-label="Delete selected" {
                        (icon(Icon::Trash))
                    }
                }
            }
        }
    }
}

/// The sidebar's "More by": the first author's other series.
fn more_by(m: &MoreBy) -> Markup {
    html! {
        div class="side-list more-by" {
            p class="side-head" { "More by " (m.author) }
            @for (id, name, books, c) in &m.series {
                a class="side-series" href={ "/s/" (id) } {
                    span class="mini" style={ "--c:" (tint(c.as_ref(), *id)) } {
                        @if let Some(c) = c { (picture(c)) }
                    }
                    span class="grow" {
                        span class="name" { (name) }
                        span class="dim" { (plural(*books, ("book", "books"))) }
                    }
                }
            }
        }
    }
}

/// A variant's name in its set: what follows the set in its name, else
/// its own label.
fn variant_name(v: &Volume) -> String {
    let n = crate::names::cosplay_name(&v.label);
    if n.variant.is_empty() {
        if n.set.is_empty() {
            v.label.clone()
        } else {
            n.set
        }
    } else {
        n.variant
    }
}

/// What a variant holds, in words: "52 photos · 1 video", "2 videos".
fn holds(v: &Volume) -> String {
    let photos = v.length - v.videos.0;
    match (photos, v.videos.0) {
        (p, 0) => plural(p, ("photo", "photos")),
        (0, n) => plural(n, ("video", "videos")),
        (p, n) => format!(
            "{} · {}",
            plural(p, ("photo", "photos")),
            plural(n, ("video", "videos"))
        ),
    }
}

/// A video's tile (M10): its first key frame once the worker made its
/// thumbnail, else a placeholder; a play mark and its length over it.
fn video_tile(href: &str, v: &crate::catalog::Video) -> Markup {
    let frame = v.thumb.map(|(width, height, version)| {
        (
            crate::copies::Src::of(&v.hash, crate::copies::Kind::Thumb, width, version),
            width,
            height,
        )
    });
    html! {
        a class={ "vid" @if frame.is_some() { " vid-frame" } } href=(href) aria-label={ "Video, " (v.name) } {
            @if let Some((src, w, h)) = &frame {
                picture {
                    (crate::ui::library::avif_source(src))
                    img src=(src.url) width=(w) height=(h) alt="" loading="lazy";
                }
            }
            span class="vid-play" { (icon(Icon::Play)) }
            @if let Some(ms) = v.duration_ms { span class="vid-len" { (crate::ui::reader::clock(ms)) } }
        }
    }
}

/// A cosplay set's photos and videos: a tab per variant (and All), then
/// them in a grid in the set's order, each opening in the reader. With
/// videos, a choice of photos and videos, photos or videos (no script: the
/// radios hide the others).
fn photos(s: &SeriesPage<'_>) -> Markup {
    let total: i64 = s.volumes.iter().map(|v| v.length).sum();
    let shown: Vec<&Volume> = s
        .volumes
        .iter()
        .filter(|v| s.variant.is_none_or(|id| v.id == id))
        .collect();
    let many = s.volumes.len() > 1;
    let videos = s.volumes.iter().any(|v| v.videos.0 > 0);
    let tab = |id: Option<i64>| match id {
        Some(id) => s.with(&format!("v={id}")),
        None => s.with(""),
    };
    html! {
        section class="set" aria-label="Photos" {
            @if videos {
                input type="radio" name="show" id="show-all" class="show-pick" checked;
                input type="radio" name="show" id="show-photos" class="show-pick";
                input type="radio" name="show" id="show-videos" class="show-pick";
            }
            div class="set-bar" {
                @if many {
                    nav class="pills set-tabs" aria-label="Variants" {
                        a class="pill" href=(tab(None)) aria-current=[s.variant.is_none().then_some("true")] {
                            "All " span class="dim" { (crate::ui::library::thousands(total)) }
                        }
                        @for v in s.volumes {
                            a class="pill" href=(tab(Some(v.id))) aria-current=[(s.variant == Some(v.id)).then_some("true")] {
                                (variant_name(v)) " " span class="dim" { (crate::ui::library::thousands(v.length)) }
                            }
                        }
                    }
                }
                @if videos {
                    div class="seg set-show" role="group" aria-label="Show" {
                        label for="show-all" { "Photos and videos" }
                        label for="show-photos" { "Photos" }
                        label for="show-videos" { "Videos" }
                    }
                }
            }
            @for v in shown {
                @if many && s.variant.is_none() {
                    h2 class="set-head" { (variant_name(v)) " " span class="dim" { (holds(v)) } }
                }
                div class="photos" {
                    @if let Some((_, pages, vids)) = s.photos.iter().find(|(b, ..)| *b == v.id) {
                        @for (i, m) in crate::pack::media_order(pages.len(), vids).into_iter().enumerate() {
                            @match m {
                                crate::pack::Media::Page(p) => {
                                    a href={ "/r/" (v.id) "/" (i + 1) } { (pages[p].thumb(&format!("{} · {}", variant_name(v), i + 1))) }
                                }
                                crate::pack::Media::Video(j) => {
                                    (video_tile(&format!("/r/{}/{}", v.id, i + 1), &vids[j]))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The page.
pub fn series_page(s: &SeriesPage<'_>) -> String {
    let start = Start::of(s.volumes);
    let back = match s.select {
        Some(_) => s.with("select"),
        None => s.with(""),
    };
    let main = match s.select {
        Some(pick) => select(s, pick),
        None if s.library.kind == crate::libraries::Kind::Cosplay && !s.photos.is_empty() => {
            html! {
                (banner(s, start))
                @if let Some(n) = s.note { (note(n)) }
                (photos(s))
            }
        }
        None => html! {
            (banner(s, start))
            @if let Some(n) = s.note { (note(n)) }
            section class="volumes" aria-label=(capitalised(s.words().1)) {
                (volumes_head(s))
                (grid(s, start))
            }
        },
    };
    let title = format!("{} · {}", s.name, s.library.name);
    page(Shell {
        title: &title,
        me: s.me,
        libraries: s.libraries,
        here: Here::In(&s.library.folder),
        query: "",
        back: &back,
        head: html! {
            script type="module" src=(assets::series_js_url()) {}
        },
        list: s.more_by.filter(|m| !m.series.is_empty()).map(more_by),
        side: None,
        main,
    })
    .into_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Role;
    use crate::ui::Theme;

    fn viewer() -> Viewer {
        Viewer {
            id: 1,
            name: "mirelle".into(),
            role: Role::Admin,
            session: None,
            owners: Default::default(),
            theme: Theme::default(),
            follow: false,
        }
    }

    fn vol(id: i64, n: i64, progress: Progress) -> Volume {
        Volume {
            id,
            label: format!("Volume {n}"),
            number: Some(n as f64),
            length: 200,
            epub: false,
            size: 150_000_000,
            progress,
            cover: None,
            videos: (0, 0),
        }
    }

    fn at(at: i64, when: i64) -> Progress {
        Progress::At {
            at,
            percent: (at * 100 / 200) as u8,
            when,
        }
    }

    const UNREAD: Progress = Progress::Unread { new: false };

    #[test]
    fn progress_from_a_position() {
        assert_eq!(Progress::of(None, 200, 0, 100 * 86_400), UNREAD);
        assert_eq!(
            Progress::of(None, 200, 99 * 86_400, 100 * 86_400),
            Progress::Unread { new: true }
        );
        assert_eq!(Progress::of(Some((200, 5)), 200, 0, 0), Progress::Done);
        assert_eq!(
            Progress::of(Some((1, 5)), 200, 0, 0),
            Progress::At {
                at: 1,
                percent: 1,
                when: 5
            }
        );
    }

    #[test]
    fn where_it_reads_on() {
        // The volume read last and not finished.
        let v = [
            vol(1, 1, Progress::Done),
            vol(2, 2, at(40, 9)),
            vol(3, 3, at(10, 5)),
        ];
        assert_eq!(Start::of(&v), Start::On(1));
        // Every one begun is finished: the next after the last finished.
        let v = [
            vol(1, 1, Progress::Done),
            vol(2, 2, Progress::Done),
            vol(3, 3, UNREAD),
        ];
        assert_eq!(Start::of(&v), Start::Next(2));
        // A gap before it: the first unread, wherever it is.
        let v = [vol(1, 1, UNREAD), vol(2, 2, Progress::Done)];
        assert_eq!(Start::of(&v), Start::Next(0));
        // Nothing read, or all of it.
        assert_eq!(Start::of(&[vol(1, 1, UNREAD)]), Start::FromStart);
        assert_eq!(Start::of(&[vol(1, 1, Progress::Done)]), Start::FromStart);
    }

    fn render(
        volumes: &[Volume],
        select: Option<Pick>,
        organise: bool,
        note: Option<&Note>,
    ) -> String {
        let libraries = [Library::from_folder("manga", 0, 3)];
        let about = SeriesAbout {
            summary: "Lanterns over the harbour.".into(),
            authors: vec!["Mirelle Osk".into()],
            genres: vec!["Drama".into(), "Slice of life".into()],
        };
        let more = MoreBy {
            author: "Mirelle Osk".into(),
            series: vec![(9, "Blue Hour Courier".into(), 9, None)],
        };
        series_page(&SeriesPage {
            me: &viewer(),
            libraries: &libraries,
            library: &libraries[0],
            id: 4,
            name: "Harbor of Lanterns",
            collection: Some("Moonforge"),
            about: &about,
            volumes,
            reversed: false,
            more_by: Some(&more),
            organise,
            select,
            note,
            photos: &[],
            variant: None,
        })
    }

    #[test]
    fn the_banner_has_the_facts_and_reads_on() {
        let v = [
            vol(11, 1, Progress::Done),
            vol(12, 2, at(112, 9)),
            vol(13, 3, Progress::Unread { new: true }),
        ];
        let p = render(&v, None, true, None);
        assert!(p.contains("<h1>Harbor of Lanterns</h1>"), "{p}");
        assert!(
            p.contains("href=\"/l/manga?c=Moonforge\"><span class=\"fit\" title=\"Moonforge\"><span>Moonforge</span></span></a>"),
            "{p}"
        );
        assert!(
            p.contains("author%3A%22Mirelle%20Osk%22\">Mirelle Osk</a>"),
            "{p}"
        );
        assert!(
            p.contains("<span class=\"chip glass\">3 volumes</span>"),
            "{p}"
        );
        assert!(
            p.contains("<span class=\"chip glass\">600 pages</span>"),
            "{p}"
        );
        assert!(
            p.contains("<span class=\"chip solid\">← Right to left</span>"),
            "{p}"
        );
        assert!(
            p.contains("<p class=\"summary\">Lanterns over the harbour.</p>"),
            "{p}"
        );
        assert!(p.contains("href=\"/r/12/112\" data-read-on>"), "{p}");
        assert!(
            p.contains("Read on · Vol 2, p 112</span></span><kbd>R</kbd>"),
            "{p}"
        );
        assert!(p.contains("href=\"/d/s/4\" download"), "{p}");
        assert!(p.contains("Download all · 450 MB"), "{p}");
        assert!(p.contains("value=\"trash-series\""), "{p}");
        assert!(p.contains("More by Mirelle Osk"), "{p}");
        // The volumes: read, ringed, new; a download each.
        assert!(p.contains("1 of 3 read"), "{p}");
        assert!(p.contains("class=\"vol done\""), "{p}");
        assert!(p.contains("class=\"vol current\""), "{p}");
        assert!(p.contains("<span class=\"tag quiet\">READ</span>"), "{p}");
        assert!(p.contains("<span class=\"tag quiet\">56%</span>"), "{p}");
        assert!(p.contains("<span class=\"tag\">NEW</span>"), "{p}");
        assert!(
            p.contains("<span class=\"vol-number\" aria-hidden=\"true\">02</span>"),
            "{p}"
        );
        assert!(p.contains("href=\"/d/13\" download"), "{p}");
        assert_eq!(p.matches("class=\"vol-cover\"").count(), 3);
        // Who may not organise has no ⋯.
        let p = render(&v, None, false, None);
        assert!(
            !p.contains("trash-series") && !p.contains("/move?s="),
            "{p}"
        );
    }

    #[test]
    fn nothing_read_reads_from_the_start() {
        let p = render(&[vol(11, 1, UNREAD), vol(12, 2, UNREAD)], None, false, None);
        assert!(p.contains("href=\"/r/11/1\" data-read-on>"), "{p}");
        assert!(p.contains("Read from the start"), "{p}");
        assert!(!p.contains("vol current"), "{p}");
    }

    #[test]
    fn a_long_summary_opens_with_more() {
        let long = "Night falls on the harbour. ".repeat(20);
        let p = summary(&long).into_string();
        assert!(
            p.contains("class=\"more-toggle\"") && p.contains("summary clip"),
            "{p}"
        );
        assert!(!summary("Short.").into_string().contains("more-toggle"));
    }

    #[test]
    fn select_mode_is_a_form_with_the_bar() {
        let v = [vol(11, 1, Progress::Done), vol(12, 2, UNREAD)];
        let note = Note::Done {
            text: "Marked volume 1 as read.".into(),
            undo: Some(("/marked/undo".into(), "4".into())),
        };
        let p = render(&v, Some(Pick::Unread), true, Some(&note));
        assert!(
            p.contains("<form class=\"picking\" method=\"post\" action=\"/organise\""),
            "{p}"
        );
        assert!(p.contains("<b>Select volumes</b>"), "{p}");
        assert!(!p.contains("series-banner"), "the banner folds away");
        assert!(
            p.contains("name=\"b\" value=\"11\" aria-label=\"Volume 1\""),
            "{p}"
        );
        assert!(
            p.contains("name=\"b\" value=\"12\" checked"),
            "unread picked: {p}"
        );
        assert!(p.contains("Marked volume 1 as read."), "{p}");
        assert!(p.contains("action=\"/marked/undo\""), "{p}");
        // Its Undo is a form of its own: before select mode's, not in it.
        let form = p.find("<form class=\"picking\"").unwrap();
        assert!(p.find("action=\"/marked/undo\"").unwrap() < form, "{p}");
        assert!(p.contains("formaction=\"/d/s/4\""), "{p}");
        for a in ["read", "unread", "convert", "details", "move", "trash"] {
            assert!(p.contains(&format!("value=\"{a}\"")), "{a}: {p}");
        }
        let p = render(&v, Some(Pick::Nothing), false, None);
        assert!(
            !p.contains("value=\"move\"") && !p.contains("value=\"trash\""),
            "{p}"
        );
        assert!(
            p.contains("value=\"read\""),
            "a reader marks its own reading"
        );
        assert!(!p.contains("checked"), "{p}");
    }
}
