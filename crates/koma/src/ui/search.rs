//! Search (docs/UI/search): the quick search panel that opens with `/`
//! from anywhere in the shell and shows results as you type, and the page
//! of all results (`/search?q=`), with recent searches beside it.
//!
//! The panel is a `<dialog>` in every shell page; its results come from
//! `GET /search/quick` as a piece of HTML that its script
//! (assets/ui/search.js) puts in place. Without the script the shell's
//! search field is a form to the results page.

use maud::{Markup, PreEscaped, html};

use super::icons::{Icon, icon};
use super::library::{capitalised, picture, plural, short_book, tint};
use super::parts::{State, Tone, state};
use super::series::Progress;
use super::shell::{Here, Shell, page};
use crate::auth::Viewer;
use crate::catalog::Cover;
use crate::libraries::{Library, encode_path_part};

/// How far the account is in a series a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Going {
    /// Nothing read; `new` if a book came in lately.
    Unread { new: bool },
    /// Part way: the book it reads on in ("Volume 7"), how far through the
    /// series' books (0 to 100).
    Reading { book: String, percent: u8 },
    /// Every book finished.
    Done,
}

/// A series a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesHit {
    pub id: i64,
    pub name: String,
    /// Its library, by index in the account's libraries.
    pub library: usize,
    pub books: i64,
    pub going: Going,
    /// Where Read on goes (the series page's Read on).
    pub read_on: String,
    pub cover: Option<Cover>,
}

/// A book a search found.
#[derive(Clone, Debug, PartialEq)]
pub struct BookHit {
    pub id: i64,
    /// What it is called: "Vol 3: The Lantern Road", else its name.
    pub title: String,
    pub series: String,
    pub library: usize,
    /// Pages, or chapters for an EPUB.
    pub length: i64,
    pub epub: bool,
    pub progress: Progress,
    pub cover: Option<Cover>,
}

impl BookHit {
    /// Where it opens and reads on: where the account is in it, else its
    /// start.
    pub fn url(&self) -> String {
        let at = match self.progress {
            Progress::At { at, .. } => at,
            _ => 1,
        };
        if self.epub {
            format!("/e/{}/{}", self.id, at.max(1))
        } else {
            format!("/r/{}/{}", self.id, at.max(1))
        }
    }

    fn length_text(&self) -> String {
        if self.epub {
            plural(self.length, ("chapter", "chapters"))
        } else {
            plural(self.length, ("page", "pages"))
        }
    }
}

/// A person, genre or tag a search found, with how many books have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermHit {
    /// `author`, `publisher`, `genre` or `tag`.
    pub kind: String,
    pub name: String,
    pub books: i64,
}

impl TermHit {
    /// The search for it: `author:"Sela Marr"`.
    pub fn query(&self) -> String {
        let field = match self.kind.as_str() {
            "author" | "publisher" => "author",
            "genre" => "genre",
            _ => "tag",
        };
        format!("{field}:\"{}\"", self.name)
    }

    /// As shown: a tag for one sex with its sign (`robot♀️`).
    fn shown(&self) -> String {
        match self.kind.as_str() {
            "author" | "publisher" | "genre" => self.name.clone(),
            _ => crate::meta::tag_label(&self.name),
        }
    }

    fn person(&self) -> bool {
        matches!(self.kind.as_str(), "author" | "publisher")
    }

    /// "ML" for Mei Lanternwood.
    fn initials(&self) -> String {
        self.name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect()
    }
}

/// What a search found, in the library asked for (or every one).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// The first few series; `series_total` in all.
    pub series: Vec<SeriesHit>,
    pub series_total: usize,
    pub books: Vec<BookHit>,
    pub books_total: usize,
    pub terms: Vec<TermHit>,
    /// Series and books found in each library (by index), in every
    /// library, whatever was asked for.
    pub by_library: Vec<(usize, usize)>,
}

impl Found {
    pub fn total(&self) -> usize {
        self.series_total + self.books_total + self.terms.len()
    }
}

/// Which kind of result the page shows: every kind, or one in full.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    All,
    Series,
    Volumes,
    Tags,
}

impl Kind {
    pub fn parse(s: &str) -> Kind {
        match s {
            "series" => Kind::Series,
            "volumes" => Kind::Volumes,
            "tags" => Kind::Tags,
            _ => Kind::All,
        }
    }

    fn code(self) -> Option<&'static str> {
        match self {
            Kind::All => None,
            Kind::Series => Some("series"),
            Kind::Volumes => Some("volumes"),
            Kind::Tags => Some("tags"),
        }
    }
}

/// Series, books and terms the panel shows.
pub const QUICK_SERIES: usize = 4;
pub const QUICK_BOOKS: usize = 3;
pub const QUICK_TERMS: usize = 6;

/// What the results page shows of each kind when it shows every kind.
pub const PAGE_SERIES: usize = 12;
pub const PAGE_BOOKS: usize = 5;
pub const PAGE_TERMS: usize = 8;

/// What it shows of one kind in full.
pub const ALL_SERIES: usize = 120;
pub const ALL_BOOKS: usize = 200;
pub const ALL_TERMS: usize = 40;

/// `/search?q=…&l=…&k=…`.
pub fn url(query: &str, library: Option<&str>, kind: Kind) -> String {
    let mut u = format!("/search?q={}", encode_path_part(query));
    if let Some(l) = library {
        u.push_str("&l=");
        u.push_str(&encode_path_part(l));
    }
    if let Some(k) = kind.code() {
        u.push_str("&k=");
        u.push_str(k);
    }
    u
}

/// `text` with every match of `needles` in `<mark>`.
pub fn marked(text: &str, needles: &[&str]) -> Markup {
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    for (from, to) in crate::search::matches(text, needles) {
        out.push_str(&html! { (&text[at..from]) }.into_string());
        out.push_str("<mark>");
        out.push_str(&html! { (&text[from..to]) }.into_string());
        out.push_str("</mark>");
        at = to;
    }
    out.push_str(&html! { (&text[at..]) }.into_string());
    PreEscaped(out)
}

fn lib_dot(l: &Library) -> Markup {
    html! { span class="dot" style={ "--c:" (l.colour.1) } {} }
}

/// "12 books · reading Vol 7", as the panel says it.
fn going_line(s: &SeriesHit, l: &Library) -> String {
    let books = plural(s.books, l.kind.words().book);
    match &s.going {
        Going::Unread { new: true } => format!("{books} · new"),
        Going::Unread { new: false } => format!("{books} · unread"),
        Going::Reading { book, .. } => format!("{books} · reading {}", short_book(book)),
        Going::Done => format!("{books} · finished"),
    }
}

/// A book's state, in words: "not started", "35%", "read".
fn progress_text(p: Progress) -> (&'static str, String) {
    match p {
        Progress::Unread { .. } => ("dim", "not started".into()),
        Progress::At { percent, .. } => ("going", format!("{percent}%")),
        Progress::Done => ("ok", "read".into()),
    }
}

/// The panel: a dialog with the field, the library picker and the
/// results, written once into every shell page and opened by its script.
pub fn panel(libraries: &[Library]) -> Markup {
    html! {
        dialog id="qs" class="qs" aria-label="Search" {
            form class="qs-field" role="search" action="/search" {
                (icon(Icon::Search))
                input name="q" type="search" autocomplete="off" spellcheck="false"
                    aria-label="Search" placeholder="Search titles, authors, tags"
                    aria-controls="qs-body";
                @if libraries.len() > 1 {
                    select name="l" aria-label="Where" {
                        option value="" { "All libraries" }
                        @for l in libraries {
                            option value=(l.folder) { (l.name) }
                        }
                    }
                }
                kbd class="qs-esc" { "esc" }
                button class="qs-cancel" type="button" value="cancel" formmethod="dialog" { "Cancel" }
            }
            div id="qs-body" class="qs-body" aria-live="polite" {}
        }
    }
}

/// The keys at the panel's foot, and "All n results".
fn quick_foot(all: Option<(usize, String)>) -> Markup {
    html! {
        div class="qs-foot" {
            span class="qs-keys" { kbd { "↑ ↓" } " move" }
            span class="qs-keys" { kbd { "↵" } " open" }
            span class="qs-keys" { kbd { "r" } " read on" }
            span class="qs-keys" {
                "Try " b { "author:" } " " b { "genre:" } " " b { "tag:" } " " b { "name:" }
            }
            span class="grow" {}
            @if let Some((n, href)) = all {
                a class="qs-all" href=(href) data-all {
                    "All " (plural(n as i64, ("result", "results"))) " " kbd { "⇧↵" }
                }
            }
        }
    }
}

/// What the panel shows as you type: series, books, then people, genres
/// and tags, the first selected; with nothing typed, the recent searches.
pub struct Quick<'a> {
    pub query: &'a str,
    pub needles: &'a [&'a str],
    pub libraries: &'a [Library],
    /// The library picked, by index.
    pub library: Option<usize>,
    pub found: &'a Found,
    pub recent: &'a [String],
}

pub fn quick(q: &Quick<'_>) -> String {
    let folder = q.library.map(|i| q.libraries[i].folder.as_str());
    if q.query.trim().is_empty() {
        return html! {
            div class="qs-list" role="listbox" aria-label="Recent searches" {
                @if q.recent.is_empty() {
                    p class="qs-none" { "Search names, titles, authors, genres and tags, in every library or one." }
                } @else {
                    p class="qs-head" { "Recent searches" }
                    @for r in q.recent {
                        a class="qs-item qs-recent" role="option" href=(url(r, folder, Kind::All)) data-q=(r) {
                            (icon(Icon::History))
                            span class="grow" { (r) }
                        }
                    }
                }
            }
            (quick_foot(None))
        }
        .into_string();
    }
    let f = q.found;
    let all = url(q.query, folder, Kind::All);
    html! {
        div class="qs-list" role="listbox" aria-label="Results" {
            @if f.total() == 0 {
                p class="qs-none" {
                    "Nothing for “" (q.query) "”"
                    @if let Some(i) = q.library { " in " (q.libraries[i].name) }
                    "."
                }
            }
            @if !f.series.is_empty() {
                p class="qs-head" { "Series" }
                @for s in f.series.iter().take(QUICK_SERIES) {
                    @let l = &q.libraries[s.library];
                    a class="qs-item" role="option" href={ "/s/" (s.id) } data-read=(s.read_on) {
                        span class="mini" style={ "--c:" (tint(s.cover.as_ref(), s.id)) } {
                            @if let Some(c) = &s.cover { (picture(c)) }
                        }
                        span class="grow" {
                            b { (marked(&s.name, q.needles)) }
                            span class="dim" { (going_line(s, l)) }
                        }
                        span class="qs-lib" { (lib_dot(l)) (l.name) }
                        kbd class="qs-enter" { "↵" }
                    }
                }
            }
            @if !f.books.is_empty() {
                p class="qs-head" { "Volumes" }
                @for b in f.books.iter().take(QUICK_BOOKS) {
                    @let l = &q.libraries[b.library];
                    @let (class, state) = progress_text(b.progress);
                    a class="qs-item" role="option" href=(b.url()) data-read=(b.url()) {
                        span class="mini" style={ "--c:" (tint(b.cover.as_ref(), b.id)) } {
                            @if let Some(c) = &b.cover { (picture(c)) }
                        }
                        span class="grow" {
                            span class="qs-book" { (marked(&b.series, q.needles)) " · " (marked(&b.title, q.needles)) }
                            span class="dim" { (l.name) " · " (b.length_text()) }
                        }
                        span class=(class) { (state) }
                        kbd class="qs-enter" { "↵" }
                    }
                }
            }
            @if !f.terms.is_empty() {
                p class="qs-head" { "People, genres and tags" }
                div class="qs-chips" {
                    @for t in f.terms.iter().take(QUICK_TERMS) {
                        a class="qs-item qs-chip" role="option" href=(url(&t.query(), folder, Kind::All)) data-q=(t.query()) {
                            span class="dim" { (t.kind) }
                            span { (marked(&t.shown(), q.needles)) }
                            span class="dim" { (t.books) }
                        }
                    }
                }
            }
        }
        (quick_foot((f.total() > 0).then_some((f.total(), all))))
    }
    .into_string()
}

/// The page of every result.
pub struct ResultsPage<'a> {
    pub me: &'a Viewer,
    pub libraries: &'a [Library],
    pub query: &'a str,
    pub needles: &'a [&'a str],
    /// The library asked for, by index.
    pub library: Option<usize>,
    pub kind: Kind,
    pub found: &'a Found,
    pub recent: &'a [String],
}

impl ResultsPage<'_> {
    fn folder(&self) -> Option<&str> {
        self.library.map(|i| self.libraries[i].folder.as_str())
    }

    fn with_kind(&self, kind: Kind) -> String {
        url(self.query, self.folder(), kind)
    }

    fn with_library(&self, library: Option<usize>) -> String {
        url(
            self.query,
            library.map(|i| self.libraries[i].folder.as_str()),
            self.kind,
        )
    }

    fn shows(&self, kind: Kind) -> bool {
        self.kind == Kind::All || self.kind == kind
    }
}

/// The libraries as pills, each with what it holds of the results.
fn library_pills(p: &ResultsPage<'_>) -> Markup {
    let all: usize = p.found.by_library.iter().map(|(_, n)| n).sum();
    html! {
        nav class="pills qr-libs" aria-label="Libraries" {
            a class="pill" href=(p.with_library(None)) aria-current=[p.library.is_none().then_some("true")] {
                "All libraries " span class="n" { (all) }
            }
            @for &(i, n) in &p.found.by_library {
                @if n > 0 || p.library == Some(i) {
                    @let l = &p.libraries[i];
                    a class="pill" href=(p.with_library(Some(i))) aria-current=[(p.library == Some(i)).then_some("true")] {
                        (lib_dot(l)) (l.name) " " span class="n" { (n) }
                    }
                }
            }
        }
    }
}

/// The kinds as tabs (a phone's, and on any screen once one is open).
fn kind_tabs(p: &ResultsPage<'_>) -> Markup {
    let f = p.found;
    let tabs = [
        (Kind::All, "All", f.total()),
        (Kind::Series, "Series", f.series_total),
        (Kind::Volumes, "Volumes", f.books_total),
        (Kind::Tags, "Tags", f.terms.len()),
    ];
    html! {
        nav class={ "pills qr-kinds" @if p.kind != Kind::All { " on" } } aria-label="Kind" {
            @for (k, label, n) in tabs {
                @if n > 0 || k == Kind::All || k == p.kind {
                    a class="pill" href=(p.with_kind(k)) aria-current=[(p.kind == k).then_some("true")] {
                        (label) " " span class="n" { (n) }
                    }
                }
            }
        }
    }
}

fn hint() -> Markup {
    html! {
        span class="qr-hint dim" {
            "Narrow with " b { "author:" } " " b { "genre:" } " " b { "tag:" } " " b { "name:" } " · " b { "\"exact words\"" }
        }
    }
}

fn series_section(p: &ResultsPage<'_>) -> Markup {
    let f = p.found;
    let shown = if p.kind == Kind::Series {
        ALL_SERIES
    } else {
        PAGE_SERIES
    };
    html! {
        section class="qr-series" aria-label="Series" {
            div class="qr-head" { h2 { "Series" } span class="dim" { (f.series_total) } }
            div class="covers qr-covers" {
                @for s in f.series.iter().take(shown) {
                    @let l = &p.libraries[s.library];
                    @let (strip, words) = match &s.going {
                        Going::Reading { percent, book } => (*percent, format!(" · {}", short_book(book))),
                        Going::Done => (0, " · read".to_owned()),
                        Going::Unread { .. } => (0, String::new()),
                    };
                    a class="tile" href={ "/s/" (s.id) } {
                        span class=(if s.going == Going::Done { "cover done" } else { "cover" }) style={ "--c:" (tint(s.cover.as_ref(), s.id)) } {
                            span class="cover-name" aria-hidden="true" { (s.name) }
                            @if let Some(c) = &s.cover { (picture(c)) }
                            span class="qr-badge" { (lib_dot(l)) (l.name) }
                            @if s.going == (Going::Unread { new: true }) { span class="tag" { "NEW" } }
                            span class="strip" style={ "--p:" (strip) } {}
                        }
                        span class="tile-text" {
                            b { (marked(&s.name, p.needles)) }
                            span class="dim" { (plural(s.books, l.kind.words().book)) (words) }
                        }
                    }
                }
            }
            @if p.kind == Kind::All && f.series_total > shown {
                a class="qr-more" href=(p.with_kind(Kind::Series)) { "All " (f.series_total) " series" }
            }
        }
    }
}

fn books_section(p: &ResultsPage<'_>) -> Markup {
    let f = p.found;
    let shown = if p.kind == Kind::Volumes {
        ALL_BOOKS
    } else {
        PAGE_BOOKS
    };
    html! {
        section class="qr-books" aria-label="Volumes" {
            div class="qr-head" { h2 { "Volumes" } span class="dim" { (f.books_total) } }
            div class="qr-list" {
                @for b in f.books.iter().take(shown) {
                    @let l = &p.libraries[b.library];
                    @let (class, state) = progress_text(b.progress);
                    a class="qr-row" href=(b.url()) {
                        span class="mini" style={ "--c:" (tint(b.cover.as_ref(), b.id)) } {
                            @if let Some(c) = &b.cover { (picture(c)) }
                        }
                        span class="grow" {
                            span class="qr-title" { (marked(&b.title, p.needles)) }
                            span class="dim" { (marked(&b.series, p.needles)) }
                        }
                        span class="qr-lib" { (lib_dot(l)) (l.name) }
                        span class={ "qr-state " (class) } { (state) }
                    }
                }
                @if p.kind == Kind::All && f.books_total > shown {
                    a class="qr-more" href=(p.with_kind(Kind::Volumes)) {
                        "Show " (f.books_total - shown) " more"
                    }
                }
            }
        }
    }
}

fn terms_section(p: &ResultsPage<'_>) -> Markup {
    let f = p.found;
    let shown = if p.kind == Kind::Tags {
        ALL_TERMS
    } else {
        PAGE_TERMS
    };
    html! {
        section class="qr-terms" aria-label="People, genres and tags" {
            div class="qr-head" { h2 { "People and tags" } span class="dim" { (f.terms.len()) } }
            div class="qr-cards" {
                @for t in f.terms.iter().take(shown) {
                    a class="qr-term" href=(url(&t.query(), p.folder(), Kind::All)) {
                        @if t.person() {
                            span class="qr-face" { (t.initials()) }
                        } @else {
                            span class="qr-face square" { (icon(Icon::Hash)) }
                        }
                        span class="grow" {
                            b { (marked(&t.shown(), p.needles)) }
                            span class="dim" { (capitalised(&t.kind)) " · " (plural(t.books, ("book", "books"))) }
                        }
                        (icon(Icon::ChevronRight))
                    }
                }
            }
            @if p.kind == Kind::All && f.terms.len() > shown {
                a class="qr-more" href=(p.with_kind(Kind::Tags)) { "All " (f.terms.len()) }
            }
        }
    }
}

/// The recent searches, in the sidebar (and on the page itself, on a phone
/// or with nothing typed).
fn recent_list(recent: &[String], class: &str) -> Markup {
    html! {
        div class=(class) {
            div class="side-head qr-recent-head" {
                span class="grow" { "Recent searches" }
                form method="post" action="/search/recent" {
                    input type="hidden" name="clear" value="1";
                    button type="submit" { "Clear" }
                }
            }
            @for r in recent {
                a class="side-link qr-recent" href=(url(r, None, Kind::All)) {
                    (icon(Icon::History)) span class="grow" { (r) }
                }
            }
        }
    }
}

fn nothing(p: &ResultsPage<'_>) -> Markup {
    let place = p.library.map(|i| p.libraries[i].name.as_str());
    state(State {
        tone: Tone::Nothing,
        place: "Search · no match",
        icon: Icon::Search,
        title: &format!("Nothing for “{}”", p.query),
        text: html! {
            "Check the spelling or try fewer words"
            @if let Some(name) = place { ", or search every library instead of " (name) " only" }
            "."
        },
        next: html! {
            @if p.library.is_some() {
                a class="btn primary" href=(p.with_library(None)) { "Search all libraries" }
            }
            a class="btn" href="/search" { "Clear" }
        },
    })
}

fn start(p: &ResultsPage<'_>) -> Markup {
    html! {
        (state(State {
            tone: Tone::Nothing,
            place: "Search",
            icon: Icon::Search,
            title: "Search your libraries",
            text: html! {
                "Names and titles, authors, genres and tags. Narrow with "
                b { "author:" } ", " b { "genre:" } ", " b { "tag:" } " or " b { "name:" }
                ", and put \"exact words\" in quotes."
            },
            next: html! {},
        }))
        @if !p.recent.is_empty() { (recent_list(p.recent, "qr-recent-here")) }
    }
}

pub fn results_page(p: &ResultsPage<'_>) -> String {
    let f = p.found;
    let back = url(p.query, p.folder(), p.kind);
    let main = if p.query.trim().is_empty() {
        start(p)
    } else if f.total() == 0 && f.by_library.iter().all(|&(_, n)| n == 0) {
        // Nothing anywhere; else the other libraries' pills lead to it.
        nothing(p)
    } else {
        html! {
            div class="qr-bar" {
                (library_pills(p))
                (hint())
            }
            (kind_tabs(p))
            @if f.total() == 0 { (nothing(p)) }
            @if p.shows(Kind::Series) && !f.series.is_empty() { (series_section(p)) }
            div class="qr-pair" {
                @if p.shows(Kind::Volumes) && !f.books.is_empty() { (books_section(p)) }
                @if p.shows(Kind::Tags) && !f.terms.is_empty() { (terms_section(p)) }
            }
        }
    };
    let title = if p.query.trim().is_empty() {
        "Search".to_owned()
    } else {
        format!("{} · Search", p.query)
    };
    page(Shell {
        title: &title,
        me: p.me,
        libraries: p.libraries,
        here: Here::Search,
        query: p.query,
        back: &back,
        head: html! {},
        list: (!p.recent.is_empty()).then(|| recent_list(p.recent, "side-list")),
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
            role: Role::User,
            session: None,
            owners: Default::default(),
            theme: Theme::default(),
            follow: false,
            update: None,
        }
    }

    fn libs() -> Vec<Library> {
        vec![
            Library::from_folder("manga", 0, 214),
            Library::from_folder("comics", 1, 58),
        ]
    }

    fn found() -> Found {
        Found {
            series: vec![
                SeriesHit {
                    id: 4,
                    name: "Harbor of Lanterns".into(),
                    library: 0,
                    books: 12,
                    going: Going::Reading {
                        book: "Volume 7".into(),
                        percent: 57,
                    },
                    read_on: "/r/40/112".into(),
                    cover: None,
                },
                SeriesHit {
                    id: 5,
                    name: "Lantern Bearers".into(),
                    library: 1,
                    books: 2,
                    going: Going::Unread { new: true },
                    read_on: "/r/50/1".into(),
                    cover: None,
                },
            ],
            series_total: 2,
            books: (0..7)
                .map(|i| BookHit {
                    id: 60 + i,
                    title: format!("Vol {i}: Lanternfish"),
                    series: "Signal Fox".into(),
                    library: 0,
                    length: 172,
                    epub: false,
                    progress: if i == 0 {
                        Progress::At {
                            at: 60,
                            percent: 35,
                            when: 1,
                        }
                    } else {
                        Progress::Done
                    },
                    cover: None,
                })
                .collect(),
            books_total: 7,
            terms: vec![
                TermHit {
                    kind: "author".into(),
                    name: "Mei Lanternwood".into(),
                    books: 6,
                },
                TermHit {
                    kind: "tag".into(),
                    name: "lanterns".into(),
                    books: 14,
                },
            ],
            by_library: vec![(0, 8), (1, 1)],
        }
    }

    #[test]
    fn marks_every_match_and_escapes() {
        assert_eq!(
            marked("Lanterns <&> lantern", &["lantern"]).into_string(),
            "<mark>Lantern</mark>s &lt;&amp;&gt; <mark>lantern</mark>"
        );
        assert_eq!(marked("Starfall", &[]).into_string(), "Starfall");
    }

    #[test]
    fn term_queries_and_urls() {
        let t = TermHit {
            kind: "publisher".into(),
            name: "Moonforge Press".into(),
            books: 2,
        };
        assert_eq!(t.query(), "author:\"Moonforge Press\"");
        assert_eq!(t.initials(), "MP");
        assert_eq!(
            url("tag:\"a b\"", Some("comics"), Kind::Volumes),
            "/search?q=tag%3A%22a%20b%22&l=comics&k=volumes"
        );
        assert_eq!(Kind::parse("tags"), Kind::Tags);
        assert_eq!(Kind::parse("x"), Kind::All);
    }

    #[test]
    fn the_panel_groups_and_selects() {
        let libs = libs();
        let f = found();
        let p = quick(&Quick {
            query: "lantern",
            needles: &["lantern"],
            libraries: &libs,
            library: None,
            found: &f,
            recent: &[],
        });
        let at = |s: &str| p.find(s).unwrap_or_else(|| panic!("{s} in {p}"));
        assert!(at(">Series</p>") < at(">Volumes</p>"));
        assert!(at(">Volumes</p>") < at(">People, genres and tags</p>"));
        assert!(p.contains("<b>Harbor of <mark>Lantern</mark>s</b>"), "{p}");
        assert!(p.contains("12 books · reading Vol 7"), "{p}");
        assert!(p.contains("href=\"/s/4\" data-read=\"/r/40/112\""), "{p}");
        assert_eq!(p.matches("class=\"qs-book\"").count(), QUICK_BOOKS);
        assert!(p.contains(">35%</span>"), "{p}");
        assert!(
            p.contains("href=\"/search?q=author%3A%22Mei%20Lanternwood%22\""),
            "{p}"
        );
        assert!(p.contains("All 11 results"), "{p}");
        assert!(p.contains("href=\"/search?q=lantern\" data-all"), "{p}");
    }

    #[test]
    fn the_panel_with_nothing_typed_shows_recent_searches() {
        let libs = libs();
        let f = Found::default();
        let recent = vec!["genre:drama".to_owned()];
        let p = quick(&Quick {
            query: " ",
            needles: &[],
            libraries: &libs,
            library: Some(1),
            found: &f,
            recent: &recent,
        });
        assert!(p.contains("Recent searches"), "{p}");
        assert!(
            p.contains("href=\"/search?q=genre%3Adrama&amp;l=comics\""),
            "{p}"
        );
        let none = quick(&Quick {
            query: "zzz",
            needles: &["zzz"],
            libraries: &libs,
            library: Some(1),
            found: &f,
            recent: &recent,
        });
        assert!(none.contains("Nothing for “zzz” in Comics."), "{none}");
        assert!(!none.contains("data-all"), "{none}");
    }

    #[test]
    fn the_page_shows_each_kind_and_the_libraries() {
        let libs = libs();
        let f = found();
        let me = viewer();
        let recent = vec!["fox".to_owned()];
        let page = |kind: Kind, library: Option<usize>| {
            results_page(&ResultsPage {
                me: &me,
                libraries: &libs,
                query: "lantern",
                needles: &["lantern"],
                library,
                kind,
                found: &f,
                recent: &recent,
            })
        };
        let p = page(Kind::All, None);
        assert!(
            p.contains("<title>lantern · Search · Koma-1</title>"),
            "{p}"
        );
        // The libraries with what each holds.
        assert!(
            p.contains("All libraries <span class=\"n\">9</span>"),
            "{p}"
        );
        assert!(p.contains("Comics <span class=\"n\">1</span>"), "{p}");
        // Five volumes, then the rest on their own.
        assert_eq!(p.matches("class=\"qr-row\"").count(), PAGE_BOOKS);
        assert!(
            p.contains("href=\"/search?q=lantern&amp;k=volumes\">Show 2 more"),
            "{p}"
        );
        assert!(p.contains("Author · 6 books"), "{p}");
        assert!(p.contains("<span class=\"qr-face\">ML</span>"), "{p}");
        assert!(p.contains("12 books · Vol 7"), "{p}");
        // Recent searches in the sidebar.
        assert!(p.contains("href=\"/search?q=fox\""), "{p}");
        let v = page(Kind::Volumes, None);
        assert_eq!(v.matches("class=\"qr-row\"").count(), 7);
        assert!(!v.contains("qr-series"), "{v}");
        assert!(v.contains("class=\"pills qr-kinds on\""), "{v}");
        let c = page(Kind::All, Some(1));
        assert!(
            c.contains("href=\"/search?q=lantern&amp;l=comics\" aria-current=\"true\""),
            "{c}"
        );
    }

    #[test]
    fn nothing_found_and_nothing_asked() {
        let libs = libs();
        let me = viewer();
        let f = Found {
            by_library: vec![(0, 0), (1, 0)],
            ..Found::default()
        };
        let page = |query: &str, library: Option<usize>| {
            results_page(&ResultsPage {
                me: &me,
                libraries: &libs,
                query,
                needles: &[],
                library,
                kind: Kind::All,
                found: &f,
                recent: &[],
            })
        };
        let p = page("lantren", Some(0));
        assert!(p.contains("Nothing for “lantren”"), "{p}");
        assert!(p.contains("instead of Manga only"), "{p}");
        assert!(p.contains("Search all libraries"), "{p}");
        let p = page("", None);
        assert!(p.contains("Search your libraries"), "{p}");
    }
}
