//! The library (docs/UI/Afterglow.html, library/Table.html,
//! library/Phone.html): a library's series as a grid of covers or as a
//! table, with filter pills (All, Reading, Unread), a sort, and the grid /
//! table switch. Each cover has a strip of how far the account is and a
//! tag: NEW, READ or a percentage; finished ones are dimmed. The grid comes
//! a chunk at a time, and scrolls on without end with the library's script
//! (assets/ui/library.js); without it the chunks are pages with a link to
//! the next.

use maud::{Markup, PreEscaped, html};

use super::assets;
use super::icons::{Icon, icon};
use super::parts::{State, Tone, state};
use super::shell::{Here, Shell, page};
use crate::auth::Viewer;
use crate::catalog::Cover;
use crate::libraries::{Library, encode_path_part};
use crate::variants::{self, Format};

/// Series a grid chunk holds: whole rows at most column counts (2 to 6,
/// 10, 12).
pub const GRID_CHUNK: usize = 60;
/// Rows a table page holds.
pub const TABLE_PAGE: usize = 50;
/// How long a series with nothing read counts as new after a book of it
/// came in.
pub const NEW_FOR: i64 = 14 * 86_400;

/// How far the account is in a series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Nothing of it read; `new` if a book came in in the last
    /// [`NEW_FOR`].
    Unread { new: bool },
    /// Part way: the book read last is `percent` through, or (`percent`
    /// `None`) every book begun is finished but not every book.
    At { percent: Option<u8>, done: i64 },
    /// Every book finished.
    Done,
}

impl Reading {
    /// How far a series is: `books` it has, the newest `latest` added, and
    /// the account's positions in its books, as `(page or chapter, out of,
    /// when)`.
    pub fn of(books: i64, latest: i64, now: i64, positions: &[(i64, i64, i64)]) -> Reading {
        if positions.is_empty() {
            return Reading::Unread {
                new: now - latest < NEW_FOR,
            };
        }
        let finished = |&(at, total, _): &(i64, i64, i64)| total > 0 && at >= total;
        let done = positions.iter().filter(|p| finished(p)).count() as i64;
        if done >= books {
            return Reading::Done;
        }
        let percent = positions
            .iter()
            .filter(|p| !finished(p))
            .max_by_key(|p| p.2)
            .map(|&(at, total, _)| (at * 100 / total.max(1)).clamp(0, 99) as u8);
        Reading::At { percent, done }
    }

    /// Its strip, 0 to 100.
    fn strip(self) -> u8 {
        match self {
            Reading::At {
                percent: Some(p), ..
            } => p,
            _ => 0,
        }
    }
}

/// A series as the library shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub name: String,
    /// The collection it is in, if any.
    pub collection: Option<String>,
    pub books: i64,
    pub pages: i64,
    /// Unix seconds: its first book came in.
    pub added: i64,
    /// Its first two authors and first three genres (the table only).
    pub authors: String,
    pub genres: String,
    pub reading: Reading,
    /// Unix seconds: when the account last read in it, 0 if never.
    pub read_at: i64,
    pub cover: Option<Cover>,
}

/// What the grid shows: a series, or a collection as a stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tile {
    Series(Entry),
    Collection {
        name: String,
        series: i64,
        books: i64,
        cover: Option<Cover>,
    },
}

/// Grid or table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Grid,
    Table,
}

/// The filter pills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    /// Begun and not finished.
    Reading,
    /// Nothing read.
    Unread,
}

impl Filter {
    const ALL: [Filter; 3] = [Filter::All, Filter::Reading, Filter::Unread];

    fn code(self) -> &'static str {
        match self {
            Filter::All => "",
            Filter::Reading => "reading",
            Filter::Unread => "unread",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Reading => "Reading",
            Filter::Unread => "Unread",
        }
    }

    /// Whether a series in `reading` shows.
    pub fn keeps(self, reading: Reading) -> bool {
        match self {
            Filter::All => true,
            Filter::Reading => matches!(reading, Reading::At { .. }),
            Filter::Unread => matches!(reading, Reading::Unread { .. }),
        }
    }
}

/// What a library can be sorted by. Each has a way it goes first
/// (`sort=<key>`) and the other way round (`sort=-<key>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Title,
    Collection,
    Author,
    Books,
    Pages,
    Genres,
    Added,
    /// When the account last read in it.
    Read,
}

impl Key {
    const ALL: [Key; 8] = [
        Key::Title,
        Key::Collection,
        Key::Author,
        Key::Books,
        Key::Pages,
        Key::Genres,
        Key::Added,
        Key::Read,
    ];

    fn code(self) -> &'static str {
        match self {
            Key::Title => "title",
            Key::Collection => "collection",
            Key::Author => "author",
            Key::Books => "books",
            Key::Pages => "pages",
            Key::Genres => "genres",
            Key::Added => "added",
            Key::Read => "read",
        }
    }

    /// Whether sorting needs the authors and genres of every series, not
    /// only of those shown.
    pub fn needs_terms(self) -> bool {
        matches!(self, Key::Author | Key::Genres)
    }
}

/// A sort: a key, and whether it goes the other way round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: Key,
    pub reversed: bool,
}

impl Sort {
    pub const TITLE: Sort = Sort {
        key: Key::Title,
        reversed: false,
    };

    pub fn parse(s: &str) -> Option<Sort> {
        let (reversed, code) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let key = Key::ALL.into_iter().find(|k| k.code() == code)?;
        Some(Sort { key, reversed })
    }

    fn code(self) -> String {
        format!(
            "{}{}",
            if self.reversed { "-" } else { "" },
            self.key.code()
        )
    }

    /// What the sort menu calls it.
    fn label(self) -> &'static str {
        match (self.key, self.reversed) {
            (Key::Title, false) => "Title A–Z",
            (Key::Title, true) => "Title Z–A",
            (Key::Added, true) => "Recently added",
            (Key::Added, false) => "Added first",
            (Key::Read, true) => "Recently read",
            (Key::Read, false) => "Read longest ago",
            (Key::Books, true) => "Most books",
            (Key::Books, false) => "Fewest books",
            (Key::Pages, true) => "Most pages",
            (Key::Pages, false) => "Fewest pages",
            (Key::Collection, _) => "Collection",
            (Key::Author, _) => "Author",
            (Key::Genres, _) => "Genres",
        }
    }

    /// The sorts the grid's menu offers.
    const MENU: [Sort; 5] = [
        Sort::TITLE,
        Sort {
            key: Key::Title,
            reversed: true,
        },
        Sort {
            key: Key::Added,
            reversed: true,
        },
        Sort {
            key: Key::Read,
            reversed: true,
        },
        Sort {
            key: Key::Books,
            reversed: true,
        },
    ];

    /// Sorts `entries` (in natural order of names already: a stable sort
    /// keeps it for ties). Empty values (no author, never read) last,
    /// whichever way round.
    pub fn apply(self, entries: &mut [Entry]) {
        use crate::natsort::compare_paths;
        use std::cmp::Ordering;
        let text = |a: &str, b: &str| -> Ordering {
            a.is_empty()
                .cmp(&b.is_empty())
                .then_with(|| compare_paths(a, b))
        };
        let flip = |o: Ordering| if self.reversed { o.reverse() } else { o };
        match self.key {
            Key::Title => {
                if self.reversed {
                    entries.reverse();
                }
            }
            Key::Collection => entries.sort_by(|a, b| {
                let (x, y) = (
                    a.collection.as_deref().unwrap_or(""),
                    b.collection.as_deref().unwrap_or(""),
                );
                x.is_empty()
                    .cmp(&y.is_empty())
                    .then_with(|| flip(compare_paths(x, y)))
            }),
            Key::Author => entries.sort_by(|a, b| {
                a.authors
                    .is_empty()
                    .cmp(&b.authors.is_empty())
                    .then_with(|| flip(text(&a.authors, &b.authors)))
            }),
            Key::Genres => entries.sort_by(|a, b| {
                a.genres
                    .is_empty()
                    .cmp(&b.genres.is_empty())
                    .then_with(|| flip(text(&a.genres, &b.genres)))
            }),
            Key::Books => entries.sort_by(|a, b| flip(a.books.cmp(&b.books))),
            Key::Pages => entries.sort_by(|a, b| flip(a.pages.cmp(&b.pages))),
            Key::Added => entries.sort_by(|a, b| flip(a.added.cmp(&b.added))),
            Key::Read => entries.sort_by(|a, b| {
                (a.read_at == 0)
                    .cmp(&(b.read_at == 0))
                    .then_with(|| flip(a.read_at.cmp(&b.read_at)))
            }),
        }
    }
}

/// What a library page was asked for: its query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub view: View,
    pub filter: Filter,
    pub sort: Sort,
    /// One collection's series.
    pub collection: Option<String>,
    /// 1-based.
    pub page: usize,
}

impl Default for Ask {
    fn default() -> Self {
        Ask {
            view: View::Grid,
            filter: Filter::All,
            sort: Sort::TITLE,
            collection: None,
            page: 1,
        }
    }
}

impl Ask {
    /// From a query's values (`get(key)`, decoded); `None` if one is not
    /// a value the page has.
    pub fn parse(get: impl Fn(&str) -> Option<String>) -> Option<Ask> {
        let view = match get("view").as_deref() {
            None | Some("grid") => View::Grid,
            Some("table") => View::Table,
            Some(_) => return None,
        };
        let filter = match get("show") {
            None => Filter::All,
            Some(s) => Filter::ALL
                .into_iter()
                .find(|f| !f.code().is_empty() && f.code() == s)?,
        };
        let sort = match get("sort") {
            None => Sort::TITLE,
            Some(s) => Sort::parse(&s)?,
        };
        let page = match get("page") {
            None => 1,
            Some(p) => p.parse::<usize>().ok().filter(|&p| p > 0)?,
        };
        Some(Ask {
            view,
            filter,
            sort,
            collection: get("c"),
            page,
        })
    }

    /// Whether the grid shows the library's collections as stacks before
    /// the series in none: browsing it as it is, all of it by title. Any
    /// other filter or sort lists every series, wherever it is.
    pub fn stacks(&self) -> bool {
        self.view == View::Grid
            && self.collection.is_none()
            && self.filter == Filter::All
            && self.sort == Sort::TITLE
    }

    /// Series a page holds.
    pub fn per_page(&self) -> usize {
        match self.view {
            View::Grid => GRID_CHUNK,
            View::Table => TABLE_PAGE,
        }
    }

    /// This page of `library` with what is asked: its URL.
    pub fn url(&self, library: &Library) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(c) = &self.collection {
            parts.push(format!("c={}", encode_path_part(c)));
        }
        if self.view == View::Table {
            parts.push("view=table".into());
        }
        if self.filter != Filter::All {
            parts.push(format!("show={}", self.filter.code()));
        }
        if self.sort != Sort::TITLE {
            parts.push(format!("sort={}", self.sort.code()));
        }
        if self.page > 1 {
            parts.push(format!("page={}", self.page));
        }
        let mut url = library.url();
        if !parts.is_empty() {
            url.push('?');
            url.push_str(&parts.join("&"));
        }
        url
    }

    fn with(&self, f: impl FnOnce(&mut Ask)) -> Ask {
        let mut a = self.clone();
        a.page = 1;
        f(&mut a);
        a
    }
}

/// What the worker is doing, for the sidebar's card: `(what, how many,
/// in which library)`.
pub struct Ingest {
    pub what: &'static str,
    pub count: i64,
    pub library: String,
}

/// A library page.
pub struct Shelf<'a> {
    pub me: &'a Viewer,
    pub libraries: &'a [Library],
    pub library: &'a Library,
    pub ask: &'a Ask,
    /// This page's tiles.
    pub tiles: &'a [Tile],
    /// Tiles in all, on every page.
    pub total: usize,
    /// Series in the library or collection, whatever the filter.
    pub series: usize,
    pub ingest: &'a [Ingest],
    /// A note at the top (escaped HTML): what a guest is told.
    pub notice: Option<&'a str>,
}

/// A cover's colour while it loads, or if it has no picture.
fn shade(id: i64) -> &'static str {
    const SHADES: [&str; 8] = [
        "#1E3A6E", "#2F5E4C", "#6B3426", "#4E3A6B", "#6E5A22", "#1F5468", "#704622", "#3F4C5C",
    ];
    SHADES[id.rem_euclid(SHADES.len() as i64) as usize]
}

/// A cover's picture: its variant at [`crate::html::COVER_WIDTH`] (WebP
/// where the browser takes it, else JPEG), else the page itself.
fn picture(c: &Cover) -> Markup {
    let has = |f: Format| c.variant_formats.iter().any(|x| x == f.ext());
    let w = crate::html::COVER_WIDTH;
    let src = match (has(Format::Jpeg), has(Format::Webp)) {
        (true, _) => variants::url(&c.hash, w, Format::Jpeg),
        (false, true) => variants::url(&c.hash, w, Format::Webp),
        (false, false) => format!("/p/{}.{}", c.hash.to_hex(), c.format),
    };
    html! {
        picture {
            @if has(Format::Webp) && has(Format::Jpeg) {
                source type="image/webp" srcset=(variants::url(&c.hash, w, Format::Webp));
            }
            img src=(src) alt="" loading="lazy" decoding="async";
        }
    }
}

fn plural(n: i64, (one, many): (&str, &str)) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// `2,341`.
fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// `14 Jan 2026`.
fn day(unix: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let iso = crate::html::date(unix);
    let mut it = iso.split('-');
    let (y, m, d) = (it.next(), it.next(), it.next());
    match (
        y,
        m.and_then(|m| m.parse::<usize>().ok()),
        d.and_then(|d| d.parse::<u32>().ok()),
    ) {
        (Some(y), Some(m @ 1..=12), Some(d)) => format!("{d} {} {y}", MONTHS[m - 1]),
        _ => iso,
    }
}

/// A cover's tag.
fn tag(r: Reading) -> Markup {
    match r {
        Reading::Unread { new: true } => html! { span class="tag" { "NEW" } },
        Reading::Unread { new: false } => html! {},
        Reading::Done => html! { span class="tag quiet" { "READ" } },
        Reading::At {
            percent: Some(p), ..
        } => html! { span class="tag quiet" { (p) "%" } },
        Reading::At {
            percent: None,
            done,
        } => html! { span class="tag quiet" { (done) " read" } },
    }
}

fn series_tile(e: &Entry, words: crate::libraries::Words, flat: bool) -> Markup {
    let done = e.reading == Reading::Done;
    html! {
        a class="tile" href={ "/s/" (e.id) } {
            span class=(if done { "cover done" } else { "cover" }) style={ "--c:" (shade(e.id)) } {
                span class="cover-name" aria-hidden="true" { (e.name) }
                @if let Some(c) = &e.cover { (picture(c)) }
                (tag(e.reading))
                span class="strip" style={ "--p:" (e.reading.strip()) } {}
            }
            span class="tile-text" {
                b { (e.name) }
                span class="dim" {
                    @if flat {
                        @if let Some(c) = &e.collection { (c) " · " }
                    }
                    (plural(e.books, words.book))
                }
            }
        }
    }
}

fn collection_tile(
    library: &Library,
    name: &str,
    series: i64,
    books: i64,
    cover: Option<&Cover>,
) -> Markup {
    let w = library.kind.words();
    let url = format!("{}?c={}", library.url(), encode_path_part(name));
    let id = name.bytes().map(i64::from).sum::<i64>();
    html! {
        a class="tile" href=(url) {
            span class="stack" {
                span class="stack-back" style={ "--c:" (shade(id + 2)) } {}
                span class="stack-mid" style={ "--c:" (shade(id + 1)) } {}
                span class="cover" style={ "--c:" (shade(id)) } {
                    span class="cover-name" aria-hidden="true" { (name) }
                    @if let Some(c) = cover { (picture(c)) }
                    span class="tag quiet stack-count" { (plural(series, w.series)) }
                }
            }
            span class="tile-text" {
                b { (name) }
                span class="dim" { (capitalised(w.collection.0)) " · " (plural(books, w.book)) }
            }
        }
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The sidebar's card: what the worker is busy with.
fn ingest_card(ingest: &[Ingest]) -> Option<Markup> {
    if ingest.is_empty() {
        return None;
    }
    Some(html! {
        a class="ingest" href="/jobs" {
            @for i in ingest {
                span class="ingest-line" {
                    (i.what) " " b { (i.library) } " · " (plural(i.count, ("book", "books")))
                }
            }
            span class="ingest-bar" {}
        }
    })
}

/// The heading of a library page: its name, how many, the pills, the sort
/// and the switch.
fn toolbar(s: &Shelf<'_>) -> Markup {
    let l = s.library;
    let a = s.ask;
    let w = l.kind.words();
    let title = a.collection.as_deref().unwrap_or(&l.name);
    html! {
        div class="lib-head" {
            div class="lib-title" {
                @if a.collection.is_some() {
                    a class="crumb" href=(l.url()) { (l.name) " /" }
                }
                h1 { (title) }
                span class="dim" { (plural(s.series as i64, w.series)) }
            }
            span class="grow" {}
            nav class="pills" aria-label="Show" {
                @for f in Filter::ALL {
                    a class="pill" href=(a.with(|x| x.filter = f).url(l))
                        aria-current=[(a.filter == f).then_some("true")] { (f.label()) }
                }
            }
            @if a.view == View::Grid {
                details class="drop" {
                    summary class="pill" { (a.sort.label()) (icon(Icon::ChevronDown)) }
                    div class="drop-menu" role="menu" {
                        @for o in Sort::MENU {
                            a class="menu-item" role="menuitem" href=(a.with(|x| x.sort = o).url(l))
                                aria-current=[(a.sort == o).then_some("true")] { (o.label()) }
                        }
                    }
                }
            }
            div class="seg" role="group" aria-label="View" {
                a href=(a.with(|x| x.view = View::Grid).url(l))
                    aria-current=[(a.view == View::Grid).then_some("true")] {
                    (icon(Icon::LayoutGrid)) span { "Grid" }
                }
                a href=(a.with(|x| { x.view = View::Table; }).url(l))
                    aria-current=[(a.view == View::Table).then_some("true")] {
                    (icon(Icon::List)) span { "Table" }
                }
            }
        }
    }
}

/// The libraries as pills, for a phone, where the sidebar is a drawer.
fn library_pills(s: &Shelf<'_>) -> Markup {
    html! {
        nav class="lib-pills" aria-label="Libraries" {
            @for l in s.libraries {
                a class="pill" href=(l.url())
                    aria-current=[(l.folder == s.library.folder).then_some("page")] {
                    span class="dot" style={ "--c:" (l.colour.1) } {}
                    (l.name)
                }
            }
        }
    }
}

/// What shows when nothing matches.
fn nothing(s: &Shelf<'_>) -> Markup {
    let l = s.library;
    let w = l.kind.words();
    let (title, text) = match s.ask.filter {
        Filter::Reading => (
            "Nothing you’re reading here",
            format!(
                "A {} shows here once you open one of its {}.",
                w.series.0, w.book.1
            ),
        ),
        Filter::Unread => (
            "You’ve begun every one",
            format!("Every {} here has something read.", w.series.0),
        ),
        Filter::All => (
            "Nothing here yet",
            "Books come in by upload, or by an import of a folder on the server.".to_owned(),
        ),
    };
    state(State {
        tone: if s.ask.filter == Filter::Unread {
            Tone::Done
        } else {
            Tone::Nothing
        },
        place: &format!("{} · nothing to show", l.name),
        icon: if s.ask.filter == Filter::Unread {
            Icon::CircleCheck
        } else {
            Icon::Library
        },
        title,
        text: html! { (text) },
        next: html! { a class="btn" href=(s.ask.with(|x| x.filter = Filter::All).url(l)) { "Show all" } },
    })
}

/// Previous and next: `1–50 of 214 · page 1 of 5`.
fn pager(s: &Shelf<'_>) -> Markup {
    let per = s.ask.per_page();
    let pages = s.total.div_ceil(per).max(1);
    let n = s.ask.page;
    if pages <= 1 {
        return html! {};
    }
    let first = (n - 1) * per + 1;
    let last = (n * per).min(s.total);
    let at = |p: usize| {
        let mut a = s.ask.clone();
        a.page = p;
        a.url(s.library)
    };
    html! {
        nav class="pager" aria-label="Pages" {
            span class="dim" { (first) "–" (last) " of " (thousands(s.total as i64)) " · page " (n) " of " (pages) }
            span class="grow" {}
            @if n > 1 { a class="btn" rel="prev" href=(at(n - 1)) { (icon(Icon::ChevronLeft)) "Previous" } }
            @if n < pages { a class="btn" rel="next" href=(at(n + 1)) { "Next" (icon(Icon::ChevronRight)) } }
        }
    }
}

fn grid(s: &Shelf<'_>) -> Markup {
    let w = s.library.kind.words();
    let flat = !s.ask.stacks() && s.ask.collection.is_none();
    html! {
        div class="covers" data-scroll {
            @for t in s.tiles {
                @match t {
                    Tile::Series(e) => { (series_tile(e, w, flat)) }
                    Tile::Collection { name, series, books, cover } => {
                        (collection_tile(s.library, name, *series, *books, cover.as_ref()))
                    }
                }
            }
        }
    }
}

fn reading_cell(r: Reading) -> Markup {
    match r {
        Reading::Unread { new: false } => html! {},
        Reading::Unread { new: true } => html! { span class="tag" { "NEW" } },
        Reading::Done => html! { span class="tag quiet" { "READ" } },
        Reading::At { percent, done } => html! {
            span class="how-far" {
                span class="bar" style={ "--p:" (percent.unwrap_or(0)) } {}
                @if let Some(p) = percent { (p) "%" } @else { (done) " read" }
            }
        },
    }
}

fn table(s: &Shelf<'_>) -> Markup {
    let a = s.ask;
    let l = s.library;
    let w = l.kind.words();
    let collections = a.collection.is_none()
        && s.tiles
            .iter()
            .any(|t| matches!(t, Tile::Series(e) if e.collection.is_some()))
        || (a.collection.is_none() && a.sort.key == Key::Collection);
    let head = |key: Key, label: &str, class: &str| {
        let on = a.sort.key == key;
        // Again turns it round; the first time, when the account read
        // goes latest first, the others from the start.
        let next = Sort {
            key,
            reversed: if on {
                !a.sort.reversed
            } else {
                key == Key::Read
            },
        };
        let sort = if !on {
            "none"
        } else if a.sort.reversed {
            "descending"
        } else {
            "ascending"
        };
        html! {
            th scope="col" class=(class) aria-sort=[on.then_some(sort)] {
                a href=(a.with(|x| x.sort = next).url(l)) {
                    (label)
                    @if on { span class="arrow" aria-hidden="true" { (if a.sort.reversed { "▾" } else { "▴" }) } }
                }
            }
        }
    };
    html! {
        div class="table-wrap" {
            table class="lib-table" {
                caption class="dim" {
                    "Sorted by " (a.sort.label().to_lowercase())
                    ". Choose a heading to sort by it, again to turn it round."
                }
                thead {
                    tr {
                        (head(Key::Title, "Title", ""))
                        @if collections { (head(Key::Collection, &capitalised(w.collection.0), "opt")) }
                        (head(Key::Author, "Authors", "opt"))
                        (head(Key::Books, &capitalised(w.book.1), "num"))
                        (head(Key::Pages, "Pages", "num opt"))
                        (head(Key::Genres, "Genres", "opt"))
                        (head(Key::Added, "Added", "opt"))
                        (head(Key::Read, "Your reading", ""))
                    }
                }
                tbody {
                    @for t in s.tiles {
                        @if let Tile::Series(e) = t {
                            tr class=[(e.reading == Reading::Done).then_some("done")] {
                                td {
                                    a class="row-title" href={ "/s/" (e.id) } {
                                        span class="mini" style={ "--c:" (shade(e.id)) } {
                                            @if let Some(c) = &e.cover { (picture(c)) }
                                        }
                                        (e.name)
                                    }
                                }
                                @if collections {
                                    td class="opt" {
                                        @match &e.collection {
                                            Some(c) => {
                                                a href={ (l.url()) "?c=" (encode_path_part(c)) } { (c) }
                                            }
                                            None => { span class="dim" { "—" } }
                                        }
                                    }
                                }
                                td class="opt" { (e.authors) }
                                td class="num" { (thousands(e.books)) }
                                td class="num opt" { (thousands(e.pages)) }
                                td class="opt" { (e.genres) }
                                td class="opt nowrap" { (day(e.added)) }
                                td { (reading_cell(e.reading)) }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The library page: grid or table.
pub fn shelf(s: &Shelf<'_>) -> String {
    let l = s.library;
    let title = match &s.ask.collection {
        Some(c) => format!("{c} · {}", l.name),
        None => l.name.clone(),
    };
    let back = s.ask.url(l);
    let main = html! {
        (library_pills(s))
        @if let Some(n) = s.notice {
            div class="note warn" role="status" { (icon(Icon::TriangleAlert)) span class="grow" { (PreEscaped(n)) } }
        }
        (toolbar(s))
        @if s.tiles.is_empty() {
            (nothing(s))
        } @else {
            @match s.ask.view {
                View::Grid => { (grid(s)) }
                View::Table => { (table(s)) }
            }
            (pager(s))
        }
    };
    page(Shell {
        title: &title,
        me: s.me,
        libraries: s.libraries,
        here: Here::In(&l.folder),
        query: "",
        back: &back,
        head: html! {
            @if s.ask.view == View::Grid {
                script type="module" src=(assets::library_js_url()) {}
            }
        },
        side: ingest_card(s.ingest),
        main,
    })
    .into_string()
}

/// The page for an account that sees no library at all.
pub fn no_library(me: &Viewer) -> String {
    page(Shell {
        title: "Library",
        me,
        libraries: &[],
        here: Here::Library,
        query: "",
        back: "/",
        head: html! {},
        side: None,
        main: state(State {
            tone: Tone::Nothing,
            place: "Library · nothing yet",
            icon: Icon::Library,
            title: "Nothing here yet",
            text: html! {
                "Books come in by upload, or by an import of a folder on the server ("
                code { "koma import" } "). Each top-level folder of the library is a library: manga, comics…"
            },
            next: html! {
                @if me.role != crate::accounts::Role::Guest {
                    a class="btn primary" href="/add" { "Add files" }
                }
            },
        }),
    })
    .into_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Role;

    const NOW: i64 = 1_800_000_000;

    fn entry(id: i64, name: &str, reading: Reading) -> Entry {
        Entry {
            id,
            name: name.into(),
            collection: None,
            books: 3,
            pages: 1200 + id,
            added: NOW - id * 86_400,
            authors: String::new(),
            genres: String::new(),
            reading,
            read_at: 0,
            cover: None,
        }
    }

    fn viewer() -> Viewer {
        Viewer {
            id: 1,
            name: "mirelle".into(),
            role: Role::Admin,
            session: None,
            owners: Default::default(),
            theme: crate::ui::Theme::default(),
            follow: false,
        }
    }

    #[test]
    fn how_far_a_series_is() {
        assert_eq!(
            Reading::of(3, NOW - 86_400, NOW, &[]),
            Reading::Unread { new: true }
        );
        assert_eq!(
            Reading::of(3, NOW - 30 * 86_400, NOW, &[]),
            Reading::Unread { new: false }
        );
        // The book read last says how far.
        assert_eq!(
            Reading::of(3, 0, NOW, &[(196, 196, 5), (112, 196, 9), (10, 100, 7)]),
            Reading::At {
                percent: Some(57),
                done: 1
            }
        );
        assert_eq!(
            Reading::of(3, 0, NOW, &[(196, 196, 5)]),
            Reading::At {
                percent: None,
                done: 1
            }
        );
        assert_eq!(
            Reading::of(2, 0, NOW, &[(10, 10, 5), (20, 20, 6)]),
            Reading::Done
        );
    }

    #[test]
    fn a_query_comes_and_goes() {
        let get = |q: &'static str| {
            move |k: &str| {
                q.split('&').find_map(|p| {
                    let (a, b) = p.split_once('=')?;
                    (a == k).then(|| b.to_owned())
                })
            }
        };
        let a = Ask::parse(get("view=table&show=reading&sort=-added&page=2")).unwrap();
        assert_eq!(a.view, View::Table);
        assert_eq!(a.filter, Filter::Reading);
        assert_eq!(
            a.sort,
            Sort {
                key: Key::Added,
                reversed: true
            }
        );
        let l = Library::from_folder("manga", 0, 4);
        assert_eq!(
            a.url(&l),
            "/l/manga?view=table&show=reading&sort=-added&page=2"
        );
        assert_eq!(Ask::default().url(&l), "/l/manga");
        assert!(Ask::parse(get("view=list")).is_none());
        assert!(Ask::parse(get("show=all")).is_none());
        assert!(Ask::parse(get("sort=colour")).is_none());
        assert!(Ask::parse(get("page=0")).is_none());
        let c = Ask {
            collection: Some("Saga & Co".into()),
            ..Ask::default()
        };
        assert_eq!(c.url(&l), "/l/manga?c=Saga%20%26%20Co");
        assert!(Ask::default().stacks() && !c.stacks());
    }

    #[test]
    fn sorts_keep_the_empty_last() {
        let mut e = vec![
            entry(1, "Ironbloom", Reading::Done),
            entry(2, "Moonforge", Reading::Unread { new: false }),
            entry(3, "Starfall", Reading::Unread { new: false }),
        ];
        e[0].read_at = 10;
        e[2].read_at = 20;
        let names = |e: &[Entry]| e.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
        Sort::parse("-read").unwrap().apply(&mut e);
        assert_eq!(names(&e), ["Starfall", "Ironbloom", "Moonforge"]);
        Sort::parse("read").unwrap().apply(&mut e);
        assert_eq!(names(&e), ["Ironbloom", "Starfall", "Moonforge"]);
        Sort::parse("-pages").unwrap().apply(&mut e);
        assert_eq!(names(&e), ["Starfall", "Moonforge", "Ironbloom"]);
    }

    fn render(ask: &Ask, tiles: &[Tile]) -> String {
        let me = viewer();
        let libraries = [
            Library::from_folder("manga", 0, 3),
            Library::from_folder("comics", 1, 1),
        ];
        shelf(&Shelf {
            me: &me,
            libraries: &libraries,
            library: &libraries[0],
            ask,
            tiles,
            total: tiles.len(),
            series: 3,
            ingest: &[Ingest {
                what: "Indexing",
                count: 3,
                library: "Comics".into(),
            }],
            notice: None,
        })
    }

    #[test]
    fn the_grid_has_tags_strips_and_the_controls() {
        let tiles = [
            Tile::Collection {
                name: "Saga".into(),
                series: 2,
                books: 5,
                cover: None,
            },
            Tile::Series(entry(1, "Ironbloom", Reading::Done)),
            Tile::Series(entry(
                2,
                "Moonforge",
                Reading::At {
                    percent: Some(57),
                    done: 0,
                },
            )),
            Tile::Series(entry(3, "Starfall <1>", Reading::Unread { new: true })),
        ];
        let p = render(&Ask::default(), &tiles);
        assert!(p.contains("href=\"/l/manga?c=Saga\""), "{p}");
        assert!(
            p.contains("<span class=\"tag quiet stack-count\">2 series</span>"),
            "{p}"
        );
        assert!(p.contains("class=\"cover done\""), "{p}");
        assert!(p.contains("<span class=\"tag quiet\">READ</span>"), "{p}");
        assert!(
            p.contains(
                "<span class=\"tag quiet\">57%</span><span class=\"strip\" style=\"--p:57\">"
            ),
            "{p}"
        );
        assert!(p.contains("<span class=\"tag\">NEW</span>"), "{p}");
        assert!(p.contains("<b>Starfall &lt;1&gt;</b>"), "{p}");
        // The pills, the sort and the switch.
        assert!(
            p.contains("<a class=\"pill\" href=\"/l/manga\" aria-current=\"true\">All</a>"),
            "{p}"
        );
        assert!(
            p.contains("href=\"/l/manga?show=reading\">Reading</a>"),
            "{p}"
        );
        assert!(
            p.contains("href=\"/l/manga?sort=-added\">Recently added</a>"),
            "{p}"
        );
        assert!(p.contains("href=\"/l/manga?view=table\">"), "{p}");
        // The ingest card, and the script that scrolls on.
        assert!(p.contains("Indexing <b>Comics</b> · 3 books"), "{p}");
        assert!(p.contains(assets::library_js_url()), "{p}");
        assert!(p.contains("data-scroll"), "{p}");
    }

    #[test]
    fn the_table_sorts_by_its_headings() {
        let mut e = entry(
            1,
            "Ironbloom",
            Reading::At {
                percent: Some(22),
                done: 0,
            },
        );
        e.collection = Some("Saga".into());
        e.authors = "Sela Marr".into();
        e.pages = 2341;
        let ask = Ask::parse(|k| (k == "view").then(|| "table".to_owned())).unwrap();
        let p = render(&ask, &[Tile::Series(e)]);
        assert!(
            p.contains(
                "aria-sort=\"ascending\"><a href=\"/l/manga?view=table&amp;sort=-title\">Title"
            ),
            "{p}"
        );
        assert!(
            p.contains("<a href=\"/l/manga?view=table&amp;sort=books\">Books</a>"),
            "{p}"
        );
        assert!(
            p.contains("<td class=\"opt\"><a href=\"/l/manga?c=Saga\">Saga</a></td>"),
            "{p}"
        );
        assert!(p.contains("<td class=\"num opt\">2,341</td>"), "{p}");
        assert!(
            p.contains("<span class=\"bar\" style=\"--p:22\"></span>22%"),
            "{p}"
        );
        assert!(!p.contains(assets::library_js_url()), "the table has pages");
    }

    #[test]
    fn nothing_to_show_says_why() {
        let ask = Ask {
            filter: Filter::Reading,
            ..Ask::default()
        };
        let p = render(&ask, &[]);
        assert!(p.contains("Nothing you’re reading here"), "{p}");
        assert!(p.contains("href=\"/l/manga\">Show all</a>"), "{p}");
    }

    #[test]
    fn numbers_and_days_read_well() {
        assert_eq!(thousands(2341), "2,341");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(12), "12");
        assert_eq!(day(1_768_348_800), "14 Jan 2026");
    }
}
