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

/// Series a grid chunk holds: whole rows at most column counts (2 to 6,
/// 10, 12).
pub const GRID_CHUNK: usize = 60;
/// Covers organise mode shows at once: everything, for most libraries.
pub const SELECT_PAGE: usize = 600;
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
    /// Its books' pages, and a photo set's videos among them.
    pub pages: i64,
    pub videos: i64,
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
    /// Organise mode (`?select`): every cover a checkbox; `Some(true)`
    /// with every one picked (`?select=all`).
    pub select: Option<bool>,
}

impl Default for Ask {
    fn default() -> Self {
        Ask {
            view: View::Grid,
            filter: Filter::All,
            sort: Sort::TITLE,
            collection: None,
            page: 1,
            select: None,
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
            select: get("select").map(|v| v == "all"),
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
        if self.select.is_some() {
            return SELECT_PAGE;
        }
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
        if self.select.is_some() {
            parts.push("select".into());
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
    /// What the account reads on in this library: the banner first, then
    /// "Also reading". Empty: neither shows.
    pub reading: &'a [ReadOn],
    /// The library's collections, for the sidebar.
    pub collections: &'a [String],
    /// One collection's card, over its series.
    pub head: Option<&'a Pile>,
    /// The account may organise the library: the Organise button.
    pub organise: bool,
    /// How a change made from the page went.
    pub note: Option<&'a super::series::Note>,
    /// A cosplay library's cosplayers, over its sets.
    pub people: &'a [Person],
}

/// A cosplayer as a cosplay library shows them: a card with their latest
/// sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub sets: i64,
    pub variants: i64,
    pub photos: i64,
    pub videos: i64,
    /// Their latest sets' covers (up to three), newest first.
    pub covers: Vec<(i64, Option<Cover>)>,
    /// Their newest set, and its variants.
    pub latest: (String, i64),
}

/// A collection as its card shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pile {
    pub name: String,
    /// Its library: name, folder and kind.
    pub library: Library,
    pub series: i64,
    pub books: i64,
    /// Bytes, on its own page.
    pub size: u64,
    /// Series begun and not finished, and series new.
    pub reading: i64,
    pub new: i64,
    /// Its first three series' covers, by series id.
    pub covers: Vec<(i64, Option<Cover>)>,
    /// Where it reads on, on its own page.
    pub read_on: Option<ReadOn>,
    /// Whoever may add files to its library.
    pub may_add: bool,
}

impl Pile {
    pub fn url(&self) -> String {
        format!("{}?c={}", self.library.url(), encode_path_part(&self.name))
    }

    /// "6 series · 61 books · reading 2 · 3 new".
    fn counts(&self, size: bool) -> String {
        let w = self.library.kind.words();
        let mut parts = vec![plural(self.series, w.series), plural(self.books, w.book)];
        if size && self.size > 0 {
            parts.push(crate::html::human_size(self.size));
        }
        if self.reading > 0 {
            parts.push(if size {
                format!("you’re reading {}", self.reading)
            } else {
                format!("reading {}", self.reading)
            });
        }
        if self.new > 0 {
            parts.push(format!("{} new", self.new));
        }
        parts.join(" · ")
    }
}

/// Three covers fanned out: the first in front, the next two behind it.
fn fan(covers: &[(i64, Option<Cover>)], class: &str) -> Markup {
    let at = |i: usize| covers.get(i).or(covers.first());
    html! {
        span class=(class) aria-hidden="true" {
            @for (i, side) in [(1, "fan-left"), (2, "fan-right"), (0, "fan-front")] {
                @if let Some((id, c)) = at(i) {
                    span class={ "cover " (side) } style={ "--c:" (tint(c.as_ref(), id + i as i64)) } {
                        @if let Some(c) = c { (picture(c)) }
                    }
                }
            }
        }
    }
}

/// The sidebar's list of the library's collections.
fn collection_list(s: &Shelf<'_>) -> Option<Markup> {
    if s.collections.is_empty() {
        return None;
    }
    let l = s.library;
    Some(html! {
        div class="side-list" {
            p class="side-head" { (capitalised(l.kind.words().collection.1)) " in " (l.name) }
            @for c in s.collections {
                a class="side-link side-sub" href={ (l.url()) "?c=" (encode_path_part(c)) }
                    aria-current=[(s.ask.collection.as_deref() == Some(c.as_str())).then_some("page")] { (c) }
            }
        }
    })
}

/// One collection's card, over its series.
fn pile_head(p: &Pile) -> Markup {
    let l = &p.library;
    html! {
        nav class="crumbs" aria-label="Breadcrumb" {
            a href=(l.url()) { (l.name) }
            span { "/" }
            a href={ "/collections?l=" (encode_path_part(&l.folder)) } { (capitalised(l.kind.words().collection.1)) }
            span { "/" }
            span class="here" { (super::parts::fit(&p.name)) }
        }
        section class="pile-head" {
            (fan(&p.covers, "fan big"))
            div class="grow" {
                h1 { (p.name) }
                p class="dim" { (p.counts(true)) }
            }
            div class="row" {
                @if let Some(r) = &p.read_on {
                    a class="btn light" href=(r.url()) data-read-on {
                        (icon(Icon::Play)) (super::parts::fit(&format!("Read on · {}", r.series)))
                    }
                }
                @if p.may_add && l.kind == crate::libraries::Kind::Cosplay {
                    a class="btn" href=(rename_url(l, &p.name, None)) { "Rename or merge…" }
                }
                @if p.may_add {
                    a class="btn" href={ "/add?l=" (encode_path_part(&l.folder)) } { (icon(Icon::Upload)) "Add files" }
                }
            }
        }
    }
}

/// The page renaming a collection (a cosplayer: or merging it), with a
/// new name already typed (`into`).
fn rename_url(l: &Library, name: &str, into: Option<&str>) -> String {
    let mut url = format!(
        "/many/move?l={}&c={}&rename=1",
        encode_path_part(&l.folder),
        encode_path_part(name)
    );
    if let Some(into) = into {
        url.push_str(&format!(
            "&to={}&how=into&into={}",
            encode_path_part(&l.folder),
            encode_path_part(into)
        ));
    }
    url
}

/// `A, B and C`.
fn and_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Cosplayers of a library whose names differ only in capitals: each
/// group's spellings, the one with the most sets first.
fn same_cosplayers(piles: &[Pile]) -> Vec<Vec<&Pile>> {
    let mut groups: Vec<Vec<&Pile>> = Vec::new();
    for p in piles {
        if p.library.kind != crate::libraries::Kind::Cosplay || !p.may_add {
            continue;
        }
        let key = p.name.to_lowercase();
        match groups
            .iter_mut()
            .find(|g| g[0].library.folder == p.library.folder && g[0].name.to_lowercase() == key)
        {
            Some(g) => g.push(p),
            None => groups.push(vec![p]),
        }
    }
    groups.retain(|g| g.len() > 1);
    for g in &mut groups {
        g.sort_by(|a, b| {
            (b.series, b.books)
                .cmp(&(a.series, a.books))
                .then(a.name.cmp(&b.name))
        });
    }
    groups
}

/// `/collections`: the collections of one library (`?l=`), or of all, as
/// fanned stacks.
pub fn collections_page(
    me: &Viewer,
    libraries: &[Library],
    current: Option<&Library>,
    with: &[&Library],
    piles: &[Pile],
) -> String {
    let words = current.map_or(crate::libraries::Kind::Manga.words(), |l| l.kind.words());
    let back = match current {
        Some(l) => format!("/collections?l={}", encode_path_part(&l.folder)),
        None => "/collections".to_owned(),
    };
    let main = html! {
        div class="lib-head" {
            div class="lib-title" {
                h1 { (capitalised(words.collection.1)) }
                span class="dim" {
                    @match current { Some(l) => { "in " (l.name) " · " } None => { "in every library · " } }
                    (piles.len())
                }
            }
            span class="grow" {}
            nav class="pills" aria-label="Library" {
                @for l in with {
                    a class="pill" href={ "/collections?l=" (encode_path_part(&l.folder)) }
                        aria-current=[(current.is_some_and(|c| c.folder == l.folder)).then_some("true")] { (l.name) }
                }
                a class="pill" href="/collections" aria-current=[current.is_none().then_some("true")] { "All libraries" }
            }
        }
        p class="dim intro" {
            "A folder that holds series folders is a collection. It shows as a stack and opens to its series; it also comes first on the library page."
        }
        @for g in same_cosplayers(piles) {
            @let names: Vec<&str> = g.iter().map(|p| p.name.as_str()).collect();
            div class="note info same-person" {
                (icon(Icon::Info))
                span class="grow" {
                    b { (and_list(&names)) } " differ only in capitals: they look like one cosplayer."
                }
                a href=(rename_url(&g[0].library, &g[g.len() - 1].name, Some(&g[0].name))) { "Merge them…" }
            }
        }
        @if piles.is_empty() {
            (state(State {
                tone: Tone::Nothing,
                place: "Collections · none yet",
                icon: Icon::Layers,
                title: "No collections here",
                text: html! { "Put series folders in a folder of their own, and it shows here as a stack." },
                next: html! { a class="btn" href="/" { "Back to the library" } },
            }))
        } @else {
            div class="piles" {
                @for p in piles {
                    a class="pile" href=(p.url()) {
                        (fan(&p.covers, "fan"))
                        span class="pile-text" {
                            b { (p.name) }
                            span class="dim" {
                                @if current.is_none() { (p.library.name) " · " }
                                (p.counts(false))
                            }
                        }
                    }
                }
            }
        }
    };
    page(Shell {
        title: "Collections",
        me,
        libraries,
        here: Here::Collections,
        query: "",
        back: &back,
        head: html! {},
        list: None,
        side: None,
        main,
    })
    .into_string()
}

/// A series the account is part way through, where it reads on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadOn {
    pub series_id: i64,
    pub series: String,
    /// Books the series has.
    pub books: i64,
    /// The book read last: what it is called ("Volume 7"), its id, how far
    /// (page, or chapter for an EPUB) and out of how many.
    pub book: String,
    pub book_id: i64,
    pub at: i64,
    pub of: i64,
    pub epub: bool,
    /// The book's cover.
    pub cover: Option<Cover>,
}

impl ReadOn {
    /// Where it is read on.
    pub fn url(&self) -> String {
        if self.epub {
            format!("/e/{}/{}", self.book_id, self.at.max(1))
        } else {
            format!("/r/{}/{}", self.book_id, self.at.max(1))
        }
    }

    fn percent(&self) -> i64 {
        (self.at * 100 / self.of.max(1)).clamp(0, 100)
    }

    /// "Volume 7 · page 112 of 196 · 84 pages left".
    fn whereabouts(&self) -> String {
        if self.epub {
            format!("{} · chapter {} of {}", self.book, self.at, self.of)
        } else {
            let left = (self.of - self.at).max(0);
            format!(
                "{} · page {} of {} · {}",
                self.book,
                thousands(self.at),
                thousands(self.of),
                plural(left, ("page left", "pages left"))
            )
        }
    }
}

/// What a book is called where it is read on: "Volume 7", "Chapter 12",
/// else its name.
pub fn book_label(name: &str, number: Option<f64>, kind: Option<&str>) -> String {
    let n = number.map(|n| {
        if n.fract() == 0.0 {
            format!("{}", n as i64)
        } else {
            format!("{n}")
        }
    });
    match (kind, n) {
        (Some("volume"), Some(n)) => format!("Volume {n}"),
        (Some("chapter"), Some(n)) => format!("Chapter {n}"),
        (None, Some(n)) => format!("Volume {n}"),
        _ => name.to_owned(),
    }
}

/// A cover's colour: the worker's, else a shade by `id`.
pub(crate) fn tint(cover: Option<&Cover>, id: i64) -> String {
    cover
        .and_then(|c| c.colour.clone())
        .unwrap_or_else(|| shade(id).to_owned())
}

/// The banner: the series read last, tinted by its cover, with Read on.
fn hero(r: &ReadOn, library: &Library) -> Markup {
    let w = library.kind.words();
    html! {
        section class="hero" style={ "--tint:" (tint(r.cover.as_ref(), r.series_id)) } {
            a class="hero-cover cover" href=(r.url()) tabindex="-1" aria-hidden="true"
                style={ "--c:" (tint(r.cover.as_ref(), r.series_id)) } {
                @if let Some(c) = &r.cover { (picture(c)) }
            }
            div class="hero-text" {
                p class="eyebrow" { "Continue · " (library.name) }
                h2 { (r.series) }
                p class="hero-where" { (r.whereabouts()) }
                span class="hero-bar" style={ "--p:" (r.percent()) } {}
                div class="hero-actions" {
                    a class="btn light" href=(r.url()) data-read-on {
                        (icon(Icon::Play)) "Read on " kbd { "R" }
                    }
                    a class="btn glass" href={ "/s/" (r.series_id) } {
                        "All " (plural(r.books, w.book))
                    }
                }
            }
        }
    }
}

/// "Also reading": the next few, as small cards.
fn also(rs: &[ReadOn]) -> Markup {
    html! {
        @if !rs.is_empty() {
            h2 class="also-head" { "Also reading" }
            div class="also" {
                @for r in rs {
                    a class="also-card" href=(r.url()) {
                        span class="mini" style={ "--c:" (tint(r.cover.as_ref(), r.series_id)) } {
                            @if let Some(c) = &r.cover { (picture(c)) }
                        }
                        span class="grow" {
                            b { (r.series) }
                            span class="dim" { (short_book(&r.book)) " · " (r.percent()) "%" }
                            span class="bar" style={ "--p:" (r.percent()) } {}
                        }
                    }
                }
            }
        }
    }
}

/// "Vol 4" for "Volume 4", in the small cards.
pub(crate) fn short_book(b: &str) -> String {
    match b.strip_prefix("Volume ") {
        Some(n) => format!("Vol {n}"),
        None => match b.strip_prefix("Chapter ") {
            Some(n) => format!("Ch {n}"),
            None => b.to_owned(),
        },
    }
}

/// A cover's colour while it loads, or if it has no picture.
pub(crate) fn shade(id: i64) -> &'static str {
    const SHADES: [&str; 8] = [
        "#1E3A6E", "#2F5E4C", "#6B3426", "#4E3A6B", "#6E5A22", "#1F5468", "#704622", "#3F4C5C",
    ];
    SHADES[id.rem_euclid(SHADES.len() as i64) as usize]
}

/// A cover's picture: its cover copy, else the page itself
/// ([`crate::copies::cover_src`]). In a `<picture>`, as the cards' styles
/// expect. Neither lazy nor decoded asynchronously: with both, Chrome at
/// times left a decoded cover unpainted in its card (rounded, clipped,
/// moved on hover) until the pointer went over it, the card showing only
/// its colour.
pub(crate) fn picture(c: &Cover) -> Markup {
    picture_with(c, false)
}

/// Covers of a chunk fetched first: about the first screen of it.
pub(crate) const EAGER_COVERS: usize = 18;

/// A grid's cover: never lazy. A grid comes in chunks the script appends
/// well before they are in view, and a lazy picture is fetched only about
/// a screen before it is, too late to be in when it scrolls in: the card
/// showed only its colour. `first` (the first screen of a chunk) is
/// fetched before the rest.
pub(crate) fn picture_with(c: &Cover, first: bool) -> Markup {
    let src = crate::copies::cover_src(c);
    html! {
        picture {
            (avif_source(&src))
            img src=(src.url) alt="" fetchpriority=[first.then_some("high")];
        }
    }
}

/// A `<source>` for a picture's AVIF, if it has one: inside a `<picture>`,
/// before its `<img>`, which browsers without AVIF show.
pub(crate) fn avif_source(src: &crate::copies::Src) -> Markup {
    html! {
        @if let Some(a) = &src.avif { source type="image/avif" srcset=(a); }
    }
}

pub(crate) fn plural(n: i64, (one, many): (&str, &str)) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// `2,341`.
pub(crate) fn thousands(n: i64) -> String {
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

fn series_tile(e: &Entry, words: crate::libraries::Words, flat: bool, eager: bool) -> Markup {
    let done = e.reading == Reading::Done;
    html! {
        a class="tile" href={ "/s/" (e.id) } {
            span class=(if done { "cover done" } else { "cover" }) style={ "--c:" (tint(e.cover.as_ref(), e.id)) } {
                span class="cover-name" aria-hidden="true" { (e.name) }
                @if let Some(c) = &e.cover { (picture_with(c, eager)) }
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

/// A cosplay set: a portrait cover with its variants and photos on it.
fn set_tile(e: &Entry, words: crate::libraries::Words, flat: bool, eager: bool) -> Markup {
    let done = e.reading == Reading::Done;
    html! {
        a class="tile" href={ "/s/" (e.id) } {
            span class=(if done { "cover done" } else { "cover" }) style={ "--c:" (tint(e.cover.as_ref(), e.id)) } {
                span class="cover-name" aria-hidden="true" { (e.name) }
                @if let Some(c) = &e.cover { (picture_with(c, eager)) }
                @if matches!(e.reading, Reading::Unread { new: true }) { span class="set-new" aria-label="New" {} }
                span class="set-count" {
                    @if e.books > 1 { (plural(e.books, words.book)) " · " }
                    (thousands(e.pages))
                }
            }
            span class="tile-text" {
                b { (e.name) }
                span class="dim" {
                    @if flat { @if let Some(c) = &e.collection { (c) } @else { (holds(e.pages - e.videos, e.videos)) } }
                    @else { (holds(e.pages - e.videos, e.videos)) }
                }
            }
        }
    }
}

/// What sets hold, in words: "52 photos · 1 video", "2 videos".
pub(crate) fn holds(photos: i64, videos: i64) -> String {
    match (photos, videos) {
        (p, 0) => plural(p, ("photo", "photos")),
        (0, v) => plural(v, ("video", "videos")),
        (p, v) => format!(
            "{} · {}",
            plural(p, ("photo", "photos")),
            plural(v, ("video", "videos"))
        ),
    }
}

/// A cosplay library's cosplayers: a card each, with their latest sets.
fn people(s: &Shelf<'_>) -> Markup {
    let l = s.library;
    html! {
        section class="people" aria-label="Cosplayers" {
            @for p in s.people {
                a class="person" href={ (l.url()) "?c=" (encode_path_part(&p.name)) } {
                    span class="faces" aria-hidden="true" {
                        @for i in 0..3 {
                            @let at = p.covers.get(i).or(p.covers.first());
                            @if let Some((id, c)) = at {
                                span class="cover" style={ "--c:" (tint(c.as_ref(), id + i as i64)) } {
                                    @if let Some(c) = c { (picture(c)) }
                                }
                            }
                        }
                    }
                    b { (p.name) }
                    span class="dim" { (plural(p.sets, ("set", "sets"))) " · " (holds(p.photos, p.videos)) }
                    span class="small" {
                        "Latest: " b { (p.latest.0) }
                        @if p.latest.1 > 1 { " · " (plural(p.latest.1, ("variant", "variants"))) }
                    }
                }
            }
        }
    }
}

/// Organise mode's heading: what it is for, Select all, none, Done.
fn select_head(s: &Shelf<'_>) -> Markup {
    let l = s.library;
    let a = s.ask;
    let w = l.kind.words();
    let title = a.collection.as_deref().unwrap_or(&l.name);
    html! {
        header class="select-head" {
            span class="grow" {
                b { "Organise " (title) }
                span class="dim" {
                    "Pick " (w.collection.1) " and " (w.series.1) ", then one action for all of them. A "
                    (w.collection.0) " is picked whole, with every " (w.series.0) " in it."
                }
            }
            a class="btn" href=(a.with(|x| x.select = Some(true)).url(l)) data-pick="all" { "Select all" }
            a class="btn" href=(a.with(|x| x.select = Some(false)).url(l)) data-pick="none" { "Select none" }
            a class="btn light" href=(a.with(|x| x.select = None).url(l)) { "Done" }
        }
    }
}

/// Organise mode: every cover a checkbox in one form, and the bar.
fn picking(s: &Shelf<'_>) -> Markup {
    let l = s.library;
    let w = l.kind.words();
    let all = s.ask.select == Some(true);
    html! {
        form class="picking" method="post" action="/many"
            data-many=(format!("{}|{}|{}|{}|{}|{}", w.collection.0, w.collection.1, w.series.0, w.series.1, w.book.0, w.book.1)) {
            input type="hidden" name="l" value=(l.folder);
            div class="covers" {
                @for t in s.tiles {
                    @match t {
                        Tile::Series(e) => {
                            label class="tile pick" {
                                span class="pick-cover" {
                                    span class="cover" style={ "--c:" (tint(e.cover.as_ref(), e.id)) } {
                                        span class="cover-name" aria-hidden="true" { (e.name) }
                                        @if let Some(c) = &e.cover { (picture(c)) }
                                    }
                                    input type="checkbox" name="s" value=(e.id) checked[all] aria-label=(e.name) data-books=(e.books);
                                }
                                span class="tile-text" {
                                    b { (e.name) }
                                    span class="dim" {
                                        (plural(e.books, w.book))
                                        @if let Some(c) = &e.collection { " · in " (c) }
                                    }
                                }
                            }
                        }
                        Tile::Collection { name, series, books, cover } => {
                            @let id = name.bytes().map(i64::from).sum::<i64>();
                            label class="tile pick" {
                                span class="pick-cover stack" {
                                    span class="stack-back" style={ "--c:" (shade(id + 2)) } {}
                                    span class="stack-mid" style={ "--c:" (shade(id + 1)) } {}
                                    span class="cover" style={ "--c:" (tint(cover.as_ref(), id)) } {
                                        span class="cover-name" aria-hidden="true" { (name) }
                                        @if let Some(c) = cover { (picture(c)) }
                                    }
                                    input type="checkbox" name="c" value=(name) checked[all] aria-label=(name) data-books=(books) data-series=(series);
                                }
                                span class="tile-text" {
                                    b { (name) }
                                    span class="dim" { (capitalised(w.collection.0)) " · " (plural(*series, w.series)) " · " (plural(*books, w.book)) }
                                }
                            }
                        }
                    }
                }
            }
            div class="actions" role="toolbar" aria-label="Picked" {
                b data-count {
                    span data-n { "Pick " (w.collection.1) " or " (w.series.1) ", then" }
                    span class="dim" data-sum {}
                }
                button class="btn" type="submit" name="do" value="read" { "Mark read" }
                button class="btn" type="submit" name="do" value="naming" { "Naming standard" }
                button class="btn" type="submit" name="do" value="rename" data-one { "Rename…" }
                button class="btn icon danger-btn" type="submit" name="do" value="trash" aria-label="Trash picked" { (icon(Icon::Trash)) }
                button class="btn primary" type="submit" name="do" value="move" { "Move to…" }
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
    eager: bool,
) -> Markup {
    let w = library.kind.words();
    let url = format!("{}?c={}", library.url(), encode_path_part(name));
    let id = name.bytes().map(i64::from).sum::<i64>();
    html! {
        a class="tile" href=(url) {
            span class="stack" {
                span class="stack-back" style={ "--c:" (shade(id + 2)) } {}
                span class="stack-mid" style={ "--c:" (shade(id + 1)) } {}
                span class="cover" style={ "--c:" (tint(cover, id)) } {
                    span class="cover-name" aria-hidden="true" { (name) }
                    @if let Some(c) = cover { (picture_with(c, eager)) }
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

pub(crate) fn capitalised(s: &str) -> String {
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
                @if s.head.is_some() {
                    h2 { (capitalised(w.series.1)) }
                    span class="dim" { (s.series) }
                } @else {
                    @if a.collection.is_some() {
                        a class="crumb" href=(l.url()) { (l.name) " /" }
                    }
                    h1 { (title) }
                    span class="dim" { (plural(s.series as i64, w.series)) }
                }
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
            @if s.organise {
                a class="pill" href=(a.with(|x| { x.select = Some(false); x.view = View::Grid; }).url(l)) aria-keyshortcuts="e" data-organise {
                    (icon(Icon::FolderInput)) "Organise"
                }
                a class="pill" href={
                    "/convert?l=" (crate::libraries::encode_path_part(&l.folder))
                    @if let Some(c) = &a.collection { "&c=" (crate::libraries::encode_path_part(c)) }
                } { "✨Optimize…" }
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
        next: html! {
            @if s.ask.filter != Filter::All {
                a class="btn" href=(s.ask.with(|x| x.filter = Filter::All).url(l)) { "Show all" }
            } @else if s.organise {
                a class="btn primary" href=(add_url(s)) { (icon(Icon::Upload)) "Add files" }
            }
        },
    })
}

/// The page that adds files here: to the library, or to the collection open.
fn add_url(s: &Shelf<'_>) -> String {
    let mut url = format!("/add?l={}", encode_path_part(&s.library.folder));
    if let Some(c) = &s.ask.collection {
        url.push_str("&c=");
        url.push_str(&encode_path_part(c));
    }
    url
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
    let cosplay = s.library.kind == crate::libraries::Kind::Cosplay;
    let flat = (!s.ask.stacks() || cosplay) && s.ask.collection.is_none();
    html! {
        div class=(if cosplay { "covers sets" } else { "covers" }) data-scroll {
            @for (i, t) in s.tiles.iter().enumerate() {
                @let eager = i < EAGER_COVERS;
                @match t {
                    Tile::Series(e) if cosplay => { (set_tile(e, w, flat, eager)) }
                    Tile::Series(e) => { (series_tile(e, w, flat, eager)) }
                    Tile::Collection { name, series, books, cover } => {
                        (collection_tile(s.library, name, *series, *books, cover.as_ref(), eager))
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
                                        span class="mini" style={ "--c:" (tint(e.cover.as_ref(), e.id)) } {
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
    if s.ask.select.is_some() {
        let main = html! {
            (select_head(s))
            @if s.tiles.is_empty() { (nothing(s)) } @else { (picking(s)) (pager(s)) }
        };
        return page(Shell {
            title: &format!("Organise {title}"),
            me: s.me,
            libraries: s.libraries,
            here: Here::In(&l.folder),
            query: "",
            back: &back,
            head: html! { script type="module" src=(assets::library_js_url()) {} },
            list: collection_list(s),
            side: None,
            main,
        })
        .into_string();
    }
    let main = html! {
        (library_pills(s))
        @if let Some(n) = s.notice {
            div class="note warn" role="status" { (icon(Icon::TriangleAlert)) span class="grow" { (PreEscaped(n)) } }
        }
        @if let Some(n) = s.note { (super::series::note(n)) }
        @if let Some(p) = s.head { (pile_head(p)) }
        @if let Some((first, rest)) = s.reading.split_first() {
            (hero(first, l))
            (also(rest))
        }
        @if !s.people.is_empty() {
            (people(s))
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
            @if s.ask.view == View::Grid || !s.reading.is_empty() || s.head.is_some() {
                script type="module" src=(assets::library_js_url()) {}
            }
        },
        list: collection_list(s),
        side: ingest_card(s.ingest),
        main,
    })
    .into_string()
}

/// `/recent`: what the account read lately, then what came in lately, in
/// every library it sees, newest first.
pub fn recent(me: &Viewer, libraries: &[Library], read: &[Entry], added: &[Entry]) -> String {
    let words = crate::libraries::Kind::Manga.words();
    let section = |title: &str, entries: &[Entry], empty: &str| {
        html! {
            section class="recent" {
                h2 { (title) }
                @if entries.is_empty() {
                    p class="dim" { (empty) }
                } @else {
                    div class="covers" {
                        @for (i, e) in entries.iter().enumerate() { (series_tile(e, words, true, i < EAGER_COVERS)) }
                    }
                }
            }
        }
    };
    page(Shell {
        title: "Recent",
        me,
        libraries,
        here: Here::Recent,
        query: "",
        back: "/recent",
        head: html! {},
        list: None,
        side: None,
        main: html! {
            div class="lib-head" { div class="lib-title" { h1 { "Recent" } } }
            (section("Read lately", read, "Nothing read yet: a series shows here once you open one of its books."))
            (section("Added lately", added, "Nothing has come in yet."))
        },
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
        list: None,
        side: None,
        main: state(State {
            tone: Tone::Nothing,
            place: "Library · nothing yet",
            icon: Icon::Library,
            title: "Nothing here yet",
            text: html! {
                @if me.role != crate::accounts::Role::Guest {
                    "Books go into a library: make one first (manga, comics, books or cosplay), then add files to it, by upload or by an import of a folder on the server ("
                    code { "koma import" } ")."
                } @else {
                    "There is no library you can read yet: the admin shares one with you."
                }
            },
            next: html! {
                @if me.role != crate::accounts::Role::Guest {
                    a class="btn primary" href="/libraries/new" { (icon(Icon::Plus)) "Make a library" }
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
            videos: 0,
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
            reading: &[],
            collections: &[],
            head: None,
            organise: false,
            note: None,
            people: &[],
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
    fn the_first_screen_of_covers_loads_at_once() {
        let tiles: Vec<Tile> = (1..=EAGER_COVERS as i64 + 4)
            .map(|id| {
                let mut e = entry(id, "Starfall", Reading::Unread { new: false });
                e.cover = Some(Cover {
                    hash: blake3::hash(&id.to_le_bytes()),
                    format: "webp".into(),
                    copy: Some(crate::copies::CopyRef::New {
                        kind: crate::copies::Kind::Cover,
                        width: 600,
                        version: crate::copies::VERSION,
                    }),
                    colour: None,
                });
                Tile::Series(e)
            })
            .collect();
        let p = render(&Ask::default(), &tiles);
        // Each offers its AVIF, then its JPEG.
        assert_eq!(
            p.matches("<source type=\"image/avif\"").count(),
            tiles.len(),
            "{p}"
        );
        assert_eq!(
            p.matches("fetchpriority=\"high\"").count(),
            EAGER_COVERS,
            "{p}"
        );
        // None lazy; the first screen first.
        assert!(!p.contains("loading=\"lazy\""), "{p}");
        let last_high = p.rfind("fetchpriority").unwrap();
        assert_eq!(p[last_high..].matches("<img ").count(), 4, "{p}");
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
    fn an_empty_library_offers_add_files() {
        let me = viewer();
        let libraries = [Library::from_folder("manga", 0, 0)];
        let at = |organise: bool| {
            shelf(&Shelf {
                me: &me,
                libraries: &libraries,
                library: &libraries[0],
                ask: &Ask::default(),
                tiles: &[],
                total: 0,
                series: 0,
                ingest: &[],
                notice: None,
                reading: &[],
                collections: &[],
                head: None,
                organise,
                note: None,
                people: &[],
            })
        };
        let p = at(true);
        assert!(p.contains("Nothing here yet"), "{p}");
        assert!(p.contains("href=\"/add?l=manga\""), "{p}");
        assert!(!p.contains(">Show all</a>"), "{p}");
        // Whoever may not add sees no button.
        assert!(!at(false).contains("href=\"/add?l=manga\""));
    }

    fn read_on(id: i64, series: &str, at: i64, epub: bool) -> ReadOn {
        ReadOn {
            series_id: id,
            series: series.into(),
            books: 12,
            book: "Volume 7".into(),
            book_id: 70 + id,
            at,
            of: 196,
            epub,
            cover: None,
        }
    }

    #[test]
    fn the_banner_reads_on_and_the_rest_are_also_read() {
        let me = viewer();
        let libraries = [Library::from_folder("manga", 0, 3)];
        let reading = [
            read_on(1, "Harbor of Lanterns", 112, false),
            read_on(2, "Blue Hour Courier", 3, true),
        ];
        let p = shelf(&Shelf {
            me: &me,
            libraries: &libraries,
            library: &libraries[0],
            ask: &Ask::default(),
            tiles: &[],
            total: 0,
            series: 3,
            ingest: &[],
            notice: None,
            reading: &reading,
            collections: &["Moonforge".into()],
            head: None,
            organise: false,
            note: None,
            people: &[],
        });
        assert!(p.contains("<h2>Harbor of Lanterns</h2>"), "{p}");
        assert!(
            p.contains("Volume 7 · page 112 of 196 · 84 pages left"),
            "{p}"
        );
        assert!(p.contains("href=\"/r/71/112\" data-read-on"), "{p}");
        assert!(p.contains("href=\"/e/72/3\""), "{p}");
        assert!(p.contains(assets::library_js_url()), "R reads on");
        assert!(p.contains(
            "<a class=\"side-link side-sub\" href=\"/l/manga?c=Moonforge\">Moonforge</a>"
        ));
    }

    #[test]
    fn a_collection_has_its_card() {
        let me = viewer();
        let libraries = [Library::from_folder("manga", 0, 3)];
        let pile = Pile {
            name: "Moonforge".into(),
            library: libraries[0].clone(),
            series: 6,
            books: 61,
            size: 0,
            reading: 2,
            new: 0,
            covers: vec![(1, None), (2, None)],
            read_on: Some(read_on(1, "Harbor of Lanterns", 9, false)),
            may_add: true,
        };
        assert_eq!(pile.url(), "/l/manga?c=Moonforge");
        assert_eq!(pile.counts(false), "6 series · 61 books · reading 2");
        let ask = Ask {
            collection: Some("Moonforge".into()),
            ..Ask::default()
        };
        let p = shelf(&Shelf {
            me: &me,
            libraries: &libraries,
            library: &libraries[0],
            ask: &ask,
            tiles: &[],
            total: 0,
            series: 6,
            ingest: &[],
            notice: None,
            reading: &[],
            collections: &["Moonforge".into()],
            head: Some(&pile),
            organise: false,
            note: None,
            people: &[],
        });
        assert!(p.contains("<section class=\"pile-head\">"), "{p}");
        assert!(p.contains("Read on · Harbor of Lanterns"), "{p}");
        assert!(p.contains("href=\"/add?l=manga\""), "{p}");
        assert_eq!(
            p.matches("class=\"cover fan-").count(),
            3,
            "the first again for the third"
        );
        let all = collections_page(&me, &libraries, None, &[&libraries[0]], &[pile]);
        assert!(
            all.contains("<a class=\"pile\" href=\"/l/manga?c=Moonforge\">"),
            "{all}"
        );
        assert!(all.contains("Manga · 6 series"), "{all}");
        let none = collections_page(&me, &libraries, Some(&libraries[0]), &[], &[]);
        assert!(none.contains("No collections here"), "{none}");
    }

    #[test]
    fn books_are_called_by_number() {
        assert_eq!(book_label("v07.cbz", Some(7.0), Some("volume")), "Volume 7");
        assert_eq!(
            book_label("c12", Some(12.5), Some("chapter")),
            "Chapter 12.5"
        );
        assert_eq!(book_label("Extras", None, None), "Extras");
        assert_eq!(book_label("v03", Some(3.0), None), "Volume 3");
    }

    #[test]
    fn numbers_and_days_read_well() {
        assert_eq!(thousands(2341), "2,341");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(12), "12");
        assert_eq!(day(1_768_348_800), "14 Jan 2026");
    }
}
