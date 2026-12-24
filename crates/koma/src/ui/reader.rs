//! The reader of picture books (docs/UI/reader: Bars.html, Double.html,
//! Settings.html, Strip.html) and the end of a volume (End.html).
//!
//! A page of a book is the page alone on the stage, a floating top bar
//! (back, where it is, the page number to type, thumbnails, settings,
//! fullscreen) and a dock (previous and next, the scrubber with its
//! preview, the time left, the keys). The bars open with the page and stay
//! off it: the stage is the room between them. A turn by key, tap or swipe
//! hides them; a tap in the middle, `m` or Enter brings them back.
//!
//! Without a script it reads a page load at a time: the tap thirds and the
//! dock's buttons are links, the page number is a form. The script
//! (assets/ui/reader.js) turns pages in place, in one page, two or a
//! strip, and adds the scrubber, thumbnails, the settings sheet, zoom and
//! the first-open tap zones.

use maud::{Markup, html};

use super::Theme;
use super::assets;
use super::icons::{Icon, icon};
use super::library::{picture, plural, short_book, tint};
use super::page::{Frame, frame};
use crate::auth::Viewer;
use crate::catalog::{Cover, Page};
use crate::copies::{self, Kind};
use crate::libraries::Library;

/// The reader's bars are dark whatever the theme: a light theme keeps the
/// default's colours there (its accent would not read on the stage).
pub fn theme(me: &Viewer) -> Theme {
    match me.theme {
        Theme::Paper => Theme::Afterglow,
        t => t,
    }
}

/// How pages are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A strip when most pages are tall strips, else one page.
    Auto,
    Single,
    Double,
    Strip,
}

/// How a page fits the stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Page,
    Width,
    Height,
}

/// The stage's colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    Black,
    Dim,
    Paper,
}

macro_rules! named {
    ($t:ident { $($v:ident => $n:literal),* }) => {
        impl $t {
            pub const ALL: &[$t] = &[$($t::$v),*];

            /// How it is kept, and its `data-` value.
            pub fn name(self) -> &'static str {
                match self { $($t::$v => $n),* }
            }

            pub fn parse(s: &str) -> Option<$t> {
                Self::ALL.iter().copied().find(|x| x.name() == s)
            }
        }
    };
}

named!(Mode { Auto => "auto", Single => "single", Double => "double", Strip => "strip" });
named!(Fit { Page => "page", Width => "width", Height => "height" });
named!(Background { Black => "black", Dim => "dim", Paper => "paper" });

/// A series' reader settings, as the account keeps them
/// ([`crate::kept`]), else as they start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Right to left.
    pub rtl: bool,
    pub mode: Mode,
    pub fit: Fit,
    /// Double pages start one page later.
    pub shift: bool,
    pub background: Background,
}

impl Settings {
    /// From what the account keeps for `series`, else where every series
    /// starts on the account (Settings › Reading); the direction is `rtl`
    /// (the book's, else its library's) unless chosen.
    pub fn of(kept: &[(String, String)], series: i64, rtl: bool) -> Settings {
        let find = |key: &str| {
            kept.iter()
                .find(|(x, _)| *x == key)
                .map(|(_, v)| v.as_str())
        };
        let get = |k: &str| {
            find(&format!("{k}:{series}")).or_else(|| {
                crate::kept::DEFAULTS
                    .contains(&k)
                    .then(|| find(k))
                    .flatten()
            })
        };
        Settings {
            rtl: get("dir").map_or(rtl, |d| d == "rtl"),
            mode: get("mode").and_then(Mode::parse).unwrap_or(Mode::Auto),
            fit: get("fit").and_then(Fit::parse).unwrap_or(Fit::Page),
            shift: get("shift") == Some("1"),
            background: get("bg")
                .and_then(Background::parse)
                .unwrap_or(Background::Black),
        }
    }
}

/// One page of a book for the reader: its size as displayed, and its
/// copies (crate::copies): its screen copy's size, if it has one, and its
/// thumbnail's width.
pub struct PageImage {
    pub hash: blake3::Hash,
    pub format: String,
    pub width: u32,
    pub height: u32,
    /// Its screen copy, `(width, height)`: read in its place unless the
    /// browser wants more pixels (zoom, a 4K screen).
    pub screen: Option<(u32, u32)>,
    /// Its thumbnail's width, if it has one.
    pub thumb: Option<u32>,
    /// The [`copies::VERSION`] its copies were made with: a page keeps
    /// those of the version before until it is made again.
    pub version: i64,
}

impl PageImage {
    /// A page whose header gave no size is taken as a usual 2:3 page.
    pub fn new(page: &Page, copies: &[(Kind, u32, u32)], version: i64) -> Self {
        let (width, height) = page.size.map_or((1440, 2160), |s| (s.width, s.height));
        let find = |k| copies.iter().find(|c| c.0 == k);
        Self {
            hash: page.hash,
            format: page.format.clone(),
            width,
            height,
            screen: find(Kind::Screen).map(|c| (c.1, c.2)),
            thumb: find(Kind::Thumb).map(|c| c.1),
            version,
        }
    }

    /// Whether a browser may load the page itself: always, but for a page
    /// browsers cannot show (JPEG XL, HEIC) with a copy, which stands in for it.
    fn shows_itself(&self) -> bool {
        copies::shown_by_browsers(&self.format) || self.screen.is_none()
    }

    fn own_url(&self) -> String {
        format!("/p/{}.{}", self.hash.to_hex(), self.format)
    }

    fn screen_url(&self, width: u32) -> String {
        copies::url(&self.hash, Kind::Screen, width, self.version, "jpg")
    }

    /// The picture's `src`: its screen copy, else the page itself.
    fn url(&self) -> String {
        match self.screen {
            Some((w, _)) => self.screen_url(w),
            None => self.own_url(),
        }
    }

    /// `srcset`: its screen copy and the page itself, so the browser takes
    /// the page only where it wants more pixels than the copy has. Empty
    /// for a page without a copy (`src` is the page).
    fn srcset(&self) -> String {
        match self.screen {
            Some((w, _)) if self.shows_itself() => format!(
                "{} {w}w, {} {}w",
                self.screen_url(w),
                self.own_url(),
                self.width
            ),
            _ => String::new(),
        }
    }

    /// The width the page is shown at: the whole page in the window.
    fn sizes(&self) -> String {
        format!(
            "min(100vw, {:.1}vh)",
            100.0 * f64::from(self.width) / f64::from(self.height)
        )
    }

    /// The page small, in a grid of photos (a cosplay set): its thumbnail,
    /// loaded when near the view; else its screen copy, else itself.
    pub fn thumb(&self, alt: &str) -> Markup {
        let src = match self.thumb {
            Some(w) => copies::Src::of(&self.hash, Kind::Thumb, w, self.version),
            None => copies::Src::only(self.url()),
        };
        html! {
            picture class="av" {
                (super::library::avif_source(&src))
                img src=(src.url) width=(self.width) height=(self.height) alt=(alt) loading="lazy";
            }
        }
    }

    /// The page as the reader first shows it.
    fn picture(&self, number: usize) -> Markup {
        let srcset = self.srcset();
        html! {
            @if srcset.is_empty() {
                img id="pg" src=(self.url())
                    width=(self.width) height=(self.height) alt={ "Page " (number) } fetchpriority="high";
            } @else {
                img id="pg" src=(self.url()) srcset=(srcset) sizes=(self.sizes())
                    width=(self.width) height=(self.height) alt={ "Page " (number) } fetchpriority="high";
            }
        }
    }
}

/// The book before or after this one in its series.
pub struct Neighbour {
    pub id: i64,
    /// "Volume 6", else its name.
    pub label: String,
    pub epub: bool,
}

impl Neighbour {
    fn url(&self) -> String {
        if self.epub {
            format!("/e/{}/1", self.id)
        } else {
            format!("/r/{}/1", self.id)
        }
    }
}

/// What the reader shows at a place: a page, or a photo set's video (M10).
#[derive(Clone, Copy)]
pub enum Shown<'a> {
    Page(&'a PageImage),
    Video(&'a crate::catalog::Video),
}

/// `m:ss` (or `h:mm:ss`), for a video's length.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A video on the stage: the browser's own controls until the script takes
/// over with the dock's.
fn video(v: &crate::catalog::Video, number: usize) -> Markup {
    // Its first key frame while it loads, once the worker made it: the
    // thumbnail's JPEG, which every browser shows.
    let poster = v
        .thumb
        .map(|(width, _, version)| copies::url(&v.hash, Kind::Thumb, width, version, "jpg"));
    html! {
        video id="vd" src={ "/v/" (v.hash.to_hex()) "." (v.format) } controls playsinline preload="metadata"
            poster=[poster]
            width=[v.size.map(|s| s.width)] height=[v.size.map(|s| s.height)] aria-label={ "Video " (number) ", " (v.name) } {}
    }
}

/// A page of a book, as the reader shows it.
pub struct Reader<'a> {
    pub me: &'a Viewer,
    pub series_id: i64,
    pub series: &'a str,
    pub book_id: i64,
    /// "Volume 7", else the book's name.
    pub label: &'a str,
    pub library: &'a Library,
    pub cover: Option<&'a Cover>,
    pub shown: Shown<'a>,
    /// 1-based, among pages and videos.
    pub number: usize,
    pub total: usize,
    pub settings: Settings,
    /// The books before and after it in the series (the strip's dock).
    pub prev: Option<&'a Neighbour>,
    pub next: Option<&'a Neighbour>,
    /// The tap zones were shown once already.
    pub seen: bool,
    /// What the account keeps for this book and series ([`crate::kept`]),
    /// a JSON object, for the script.
    pub kept: &'a str,
}

impl Reader<'_> {
    fn at(&self, n: usize) -> String {
        format!("/r/{}/{n}", self.book_id)
    }

    fn back(&self) -> String {
        format!("/s/{}", self.series_id)
    }

    /// Where the page before goes: the series before the first.
    fn prev_url(&self) -> String {
        if self.number > 1 {
            self.at(self.number - 1)
        } else {
            self.back()
        }
    }

    /// Where the page after goes: the end of the volume after the last.
    fn next_url(&self) -> String {
        if self.number < self.total {
            self.at(self.number + 1)
        } else {
            format!("/r/{}/end", self.book_id)
        }
    }

    /// The left and right of the page: forward is left in a right-to-left
    /// book. `(href, label, forward)`.
    fn sides(&self) -> [(String, &'static str, bool); 2] {
        let next = (self.next_url(), "Next page", true);
        let prev = (self.prev_url(), "Previous page", false);
        if self.settings.rtl {
            [next, prev]
        } else {
            [prev, next]
        }
    }
}

/// Keys to show, in the dock.
fn keys(rtl: bool) -> Markup {
    let (next, back) = if rtl { ("←", "→") } else { ("→", "←") };
    html! {
        p class="rd-keys" {
            span { kbd { (next) } " next" }
            span { kbd { (back) } " back" }
            span { kbd { "g" } " page" }
            span { kbd { "t" } " thumbnails" }
            span { kbd { "o" } " settings" }
            span { kbd { "z" } " zoom" }
            span { kbd { "f" } " fullscreen" }
            span { kbd { "m" } " hide bars" }
            span class="vk" { kbd { "space" } " play · pause" }
            span class="vk" { kbd { "j" } " " kbd { "l" } " 5 s back · on" }
            span class="vk" { kbd { "v" } " sound" }
        }
    }
}

/// A video's controls in the dock (M10), in place of the scrubber while a
/// video is shown: play, the time, its own scrubber, sound and loop.
fn player() -> Markup {
    html! {
        div class="rd-player" {
            button class="rd-play" type="button" data-play aria-label="Play" title="Play or pause (space)" {
                span class="when-paused" { (icon(Icon::Play)) }
                span class="when-playing" { (icon(Icon::Pause)) }
            }
            span class="dim rd-time" data-now { "0:00" }
            span class="rd-track" {
                span class="rd-loaded" {}
                input class="rd-seek" type="range" min="0" max="1000" value="0" step="1"
                    aria-label="Time in the video" style="--p:0%";
            }
            span class="dim rd-time" data-dur { "0:00" }
            button class="rd-btn" type="button" data-sound aria-label="Sound" aria-pressed="true" title="Sound (v)" {
                span class="when-on" { (icon(Icon::Volume)) }
                span class="when-off" { (icon(Icon::VolumeOff)) }
            }
            button class="rd-btn" type="button" data-loop aria-label="Loop" aria-pressed="false" title="Play again at the end" { (icon(Icon::Repeat)) }
        }
    }
}

/// Over a video on the stage (placed on it by the script): the big play
/// sign while it is paused, a pause sign flashed as it starts, and the
/// fullscreen button in its corner (touch screens; a double click on a
/// computer).
fn video_box() -> Markup {
    html! {
        div class="rd-vbox" hidden {
            span class="rd-vstate" aria-hidden="true" {
                span class="when-paused" { (icon(Icon::Play)) }
                span class="when-playing" { (icon(Icon::Pause)) }
            }
            button class="rd-vfull" type="button" data-vfull aria-label="Fullscreen" aria-pressed="false" {
                span class="when-out" { (icon(Icon::Maximize2)) }
                span class="when-in" { (icon(Icon::Minimize2)) }
            }
        }
    }
}

/// The tap zones: thirds of the stage, links that turn. The first time a
/// reader opens they are shown, with what each does.
fn zones(r: &Reader<'_>) -> Markup {
    let [left, right] = r.sides();
    let keys = |forward: bool| -> &'static str {
        match (forward, r.settings.rtl) {
            (true, true) => "tap · ← · swipe right",
            (false, true) => "tap · → · swipe left",
            (true, false) => "tap · → · swipe left",
            (false, false) => "tap · ← · swipe right",
        }
    };
    let zone = |(href, label, forward): &(String, &'static str, bool), i: Icon| {
        html! {
            a class={ "rd-zone" @if *forward { " fwd" } } href=(href) data-turn=(if *forward { "1" } else { "-1" }) {
                span class="rd-zone-card" {
                    (icon(i)) b { (label) } span class="dim" { (keys(*forward)) }
                }
            }
        }
    };
    html! {
        nav class="rd-zones" aria-label="Pages" {
            (zone(&left, Icon::ChevronLeft))
            a class="rd-zone mid" href="#" data-bars {
                span class="rd-zone-card" {
                    (icon(Icon::Menu)) b { "Show controls" } span class="dim" { "tap · m · double-tap to zoom" }
                }
            }
            (zone(&right, Icon::ChevronRight))
        }
    }
}

/// The top bar: back, where it is, the page number, the tools.
fn top_bar(r: &Reader<'_>) -> Markup {
    html! {
        header class="rd-top rd-bar" {
            a class="rd-btn back" href=(r.back()) aria-label={ "Back to " (r.series) } { (icon(Icon::ChevronLeft)) }
            span class="cover rd-cover" style={ "--c:" (tint(r.cover, r.series_id)) } {
                @if let Some(c) = r.cover { (picture(c)) }
            }
            span class="rd-title" {
                b { (r.series) }
                span class="dim" { (r.label) " · " (r.library.name) }
            }
            form class="rd-at" action={ "/r/" (r.book_id) } method="get" {
                input name="n" type="text" inputmode="numeric" pattern="[0-9]*" autocomplete="off"
                    value=(r.number) aria-label={ "Page, of " (r.total) } size="4";
                span class="dim" { span data-also {} " / " (r.total) }
            }
            button class="rd-btn rd-thumbs-top" type="button" data-thumbs aria-label="Thumbnails" aria-pressed="false" title="Thumbnails (t)" { (icon(Icon::LayoutGrid)) }
            button class="rd-btn" type="button" data-settings aria-label="Reading settings" aria-expanded="false" aria-controls="rd-settings" { (icon(Icon::SlidersHorizontal)) }
            button class="rd-btn rd-full" type="button" data-full aria-label="Fullscreen" aria-pressed="false" title="Fullscreen (f)" {
                span class="when-out" { (icon(Icon::Maximize)) }
                span class="when-in" { (icon(Icon::Minimize2)) }
            }
        }
    }
}

/// The dock: previous and next, the scrubber, the time left, the keys;
/// in the strip, how far down and the books around it.
fn dock(r: &Reader<'_>) -> Markup {
    let [left, right] = r.sides();
    let dir = if r.settings.rtl { "rtl" } else { "ltr" };
    let p = if r.total > 1 {
        100.0 * (r.number - 1) as f64 / (r.total - 1) as f64
    } else {
        100.0
    };
    let turn = |(href, label, forward): &(String, &'static str, bool), i: Icon, after: bool| {
        let word = if *forward { "Next" } else { "Previous" };
        html! {
            a class="rd-turn" href=(href) aria-label=(label) data-step=(if *forward { "1" } else { "-1" }) {
                @if !after { (icon(i)) }
                span class="rd-turn-word" { (word) }
                @if after { (icon(i)) }
            }
        }
    };
    html! {
        div class="rd-dock rd-bar" {
            div class="rd-thumbs" hidden {}
            div class="rd-thumbs-track" hidden { span {} }
            div class="rd-row" {
                // On a phone, Thumbnails is here, by the scrubber: the top
                // bar has Fullscreen instead.
                button class="rd-btn rd-thumbs-dock" type="button" data-thumbs aria-label="Thumbnails" aria-pressed="false" { (icon(Icon::LayoutGrid)) }
                (turn(&left, Icon::ChevronLeft, false))
                div class="rd-scrub" dir=(dir) {
                    span class="dim" { "1" }
                    span class="rd-track" {
                        input class="rd-range" type="range" min="1" max=(r.total) value=(r.number)
                            aria-label="Page" style={ "--p:" (format!("{p:.2}")) "%" };
                        span class="rd-peek" aria-hidden="true" {}
                    }
                    span class="dim" { (r.total) }
                }
                (player())
                (turn(&right, Icon::ChevronRight, true))
            }
            div class="rd-strip-row" {
                div class="rd-progress" {
                    span class="dim" data-percent { "0%" }
                    span class="bar" style="--p:0" {}
                    span class="dim" data-left-strip {}
                }
                div class="rd-books" {
                    @if let Some(p) = r.prev {
                        a class="rd-book" href=(p.url()) { (icon(Icon::ChevronLeft)) (short_book(&p.label)) }
                    } @else {
                        span class="rd-book off" {}
                    }
                    a class="rd-book rd-episodes" href=(r.back()) { (icon(Icon::List)) "Episodes" }
                    @if let Some(n) = r.next {
                        a class="rd-book" href=(n.url()) { (short_book(&n.label)) (icon(Icon::ChevronRight)) }
                    } @else {
                        span class="rd-book off" {}
                    }
                }
            }
            div class="rd-foot" {
                span class="dim" data-left {
                    (plural((r.total - r.number) as i64, ("page", "pages"))) " left"
                }
                (keys(r.settings.rtl))
            }
        }
    }
}

/// A segmented switch in the sheet.
fn choice<T: Copy + PartialEq>(
    label: &str,
    key: &str,
    all: &[T],
    current: T,
    name: impl Fn(T) -> &'static str,
    text: impl Fn(T) -> &'static str,
) -> Markup {
    html! {
        div class="rd-field" {
            p class="eyebrow" { (label) }
            div class="rd-seg" role="group" aria-label=(label) {
                @for &x in all {
                    button type="button" data-set=(key) value=(name(x)) aria-pressed=(if x == current { "true" } else { "false" }) { (text(x)) }
                }
            }
        }
    }
}

/// The settings sheet: page mode, fit, direction, shift, background.
fn settings_sheet(r: &Reader<'_>) -> Markup {
    let s = r.settings;
    let mode_shape = |m: Mode| -> Markup {
        html! {
            span class={ "rd-mode-shape m-" (m.name()) } aria-hidden="true" { span {} span {} }
        }
    };
    html! {
        aside class="rd-sheet" id="rd-settings" aria-label="Reading settings" hidden {
            div class="rd-sheet-head" {
                h2 { "Reading" }
                button class="rd-btn quiet" type="button" data-close aria-label="Close settings" { (icon(Icon::X)) }
            }
            div class="rd-field" {
                p class="eyebrow" { "Page mode" }
                div class="rd-modes" role="group" aria-label="Page mode" {
                    @for &m in Mode::ALL {
                        button type="button" data-set="mode" value=(m.name()) aria-pressed=(if m == s.mode { "true" } else { "false" }) {
                            (mode_shape(m))
                            (super::library::capitalised(m.name()))
                        }
                    }
                }
            }
            (choice("Fit", "fit", Fit::ALL, s.fit, Fit::name, |f| match f {
                Fit::Page => "Page",
                Fit::Width => "Width",
                Fit::Height => "Height",
            }))
            div class="rd-field" {
                p class="eyebrow" { "Direction" }
                div class="rd-seg strong" role="group" aria-label="Direction" {
                    button type="button" data-set="dir" value="rtl" aria-pressed=(if s.rtl { "true" } else { "false" }) { "← Right to left" }
                    button type="button" data-set="dir" value="ltr" aria-pressed=(if s.rtl { "false" } else { "true" }) { "Left to right →" }
                }
            }
            label class="rd-check" {
                span {
                    b { "Shift by one page" }
                    span class="dim" { "For spreads that start on the wrong side · " kbd { "s" } }
                }
                input type="checkbox" data-set="shift" checked[s.shift];
            }
            div class="rd-field" {
                p class="eyebrow" { "Background" }
                div class="rd-bgs" role="group" aria-label="Background" {
                    @for &b in Background::ALL {
                        button type="button" class={ "bg-" (b.name()) } data-set="bg" value=(b.name()) aria-pressed=(if b == s.background { "true" } else { "false" }) {
                            (super::library::capitalised(b.name()))
                        }
                    }
                }
            }
            // Where a page cannot go fullscreen (an iPhone's Safari), how to
            // read without the browser's bars; shown by the script.
            div class="rd-field rd-full-how" hidden {
                p class="eyebrow" { "Fullscreen" }
                p class="dim" {
                    "Safari on an iPhone can't hide its bars for a page. Add Koma-1 to the Home Screen (Share, then "
                    b { "Add to Home Screen" } "): opened from there, it reads without them."
                }
            }
            p class="rd-saved" { "Saved for " b { (r.series) } " on every device." }
        }
    }
}

/// A page of a book.
pub fn reader(r: &Reader<'_>) -> String {
    let s = r.settings;
    let title = format!(
        "{} · {} · {}/{} · Koma-1",
        r.series, r.label, r.number, r.total
    );
    let direction_note = if r.settings.rtl {
        "reads right to left"
    } else {
        "reads left to right"
    };
    let body = html! {
        body class={ "rd open" @if !r.seen { " hint" } }
            data-book=(r.book_id) data-series=(r.series_id) data-n=(r.number) data-total=(r.total)
            data-dir=(if s.rtl { "rtl" } else { "ltr" }) data-mode=(s.mode.name()) data-fit=(s.fit.name())
            data-bg=(s.background.name()) data-shift[s.shift] style={ "--lib:" (r.library.colour.1) } {
            main class="rd-stage" {
                @match r.shown {
                    Shown::Page(p) => (p.picture(r.number)),
                    Shown::Video(v) => (video(v, r.number)),
                }
            }
            (zones(r))
            (video_box())
            @if !r.seen {
                p class="rd-dirnote" {
                    span class="dot" style={ "--c:" (r.library.colour.1) } {}
                    (r.library.name) " " (direction_note) " · shown once"
                }
            }
            (top_bar(r))
            (dock(r))
            (settings_sheet(r))
            span class="rd-vline" aria-hidden="true" { span {} }
            p class="rd-pill" aria-hidden="true" {}
        }
    };
    let mut head = html! {
        script type="module" src=(assets::reader_js_url()) {}
    };
    if r.number < r.total {
        head = html! { (head) link rel="next" href=(r.next_url()); };
    }
    if r.number > 1 {
        head = html! { (head) link rel="prev" href=(r.prev_url()); };
    }
    frame(
        Frame {
            title: &title,
            theme: theme(r.me),
            follow: false,
            head,
            kept: Some(r.kept),
            edge: true,
            prefetch: true,
        },
        body,
    )
    .into_string()
}

/// The book after the one finished.
pub struct UpNext<'a> {
    pub id: i64,
    /// "Volume 8", else its name.
    pub label: &'a str,
    /// Pages, or chapters for an EPUB.
    pub length: i64,
    pub epub: bool,
    pub cover: Option<&'a Cover>,
    /// Where the account is in it, if it began it.
    pub at: Option<i64>,
    /// Said instead of the series when it is in another one: the next set
    /// of a cosplay library ("Next set · Mirelle").
    pub elsewhere: Option<&'a str>,
}

impl UpNext<'_> {
    fn url(&self) -> String {
        let at = self.at.unwrap_or(1).max(1);
        if self.epub {
            format!("/e/{}/{at}", self.id)
        } else {
            format!("/r/{}/{at}", self.id)
        }
    }
}

/// Another series the account is reading: `(url, series, "Vol 4", percent,
/// cover, series id)`.
pub struct Other<'a> {
    pub url: String,
    pub series: &'a str,
    pub series_id: i64,
    pub book: String,
    pub percent: i64,
    pub cover: Option<&'a Cover>,
}

/// The end of a volume.
pub struct Finished<'a> {
    pub me: &'a Viewer,
    pub series_id: i64,
    pub series: &'a str,
    pub book_id: i64,
    /// "Volume 7", else its name.
    pub label: &'a str,
    pub epub: bool,
    /// Pages, or chapters for an EPUB: its last one, to go back to.
    pub length: i64,
    pub cover: Option<&'a Cover>,
    pub next: Option<UpNext<'a>>,
    /// Every book of the series in reading order: finished or not (this
    /// one counts as finished).
    pub done: &'a [bool],
    /// This one's place in `done`.
    pub index: usize,
    /// What the series' books are called ("volume", "volumes").
    pub words: (&'a str, &'a str),
    pub others: &'a [Other<'a>],
    pub rtl: bool,
}

/// A book's label inside a sentence: "volume 8", else its name.
fn in_text(label: &str) -> String {
    if label.starts_with("Volume ") || label.starts_with("Chapter ") {
        label.to_lowercase()
    } else {
        label.to_owned()
    }
}

/// The end of a volume (docs/UI/reader/End.html): the next one with where
/// the series is, back to the series, other series being read, and this
/// one again. Forward (the arrow of the book's direction, space, Enter)
/// starts the next one; back goes to the last page again.
pub fn finished(f: &Finished<'_>) -> String {
    let read = f.done.iter().filter(|d| **d).count();
    let all = f.done.len();
    let next_at = f.next.as_ref().map(|_| f.index + 1);
    let up = format!("/s/{}", f.series_id);
    let again = if f.epub {
        format!("/e/{}/1", f.book_id)
    } else {
        format!("/r/{}/1", f.book_id)
    };
    let last = if f.epub {
        format!("/e/{}/{}", f.book_id, f.length.max(1))
    } else {
        format!("/r/{}/{}", f.book_id, f.length.max(1))
    };
    let forward_key = if f.rtl { "←" } else { "→" };
    let tint_of = match &f.next {
        Some(n) => tint(n.cover, f.series_id),
        None => tint(f.cover, f.series_id),
    };
    let body = html! {
        body class="rd-end" style={ "--tint:" (tint_of) }
            data-dir=(if f.rtl { "rtl" } else { "ltr" }) data-up=(up) data-back=(last)
            data-forward=(f.next.as_ref().map_or(up.clone(), UpNext::url)) {
            a class="rd-end-back" href=(up) aria-label={ "Back to " (f.series) } {
                (icon(Icon::ChevronLeft)) span { (f.series) }
            }
            main class="rd-end-main" {
                section class="rd-end-card" {
                    @match &f.next {
                        Some(n) => {
                            span class="rd-end-covers" {
                                span class="cover behind" style={ "--c:" (tint(f.cover, f.series_id)) } {
                                    @if let Some(c) = f.cover { (picture(c)) }
                                }
                                span class="cover" style={ "--c:" (tint(n.cover, f.series_id)) } {
                                    @if let Some(c) = n.cover { (picture(c)) }
                                    span class="tag" { "UP NEXT" }
                                }
                            }
                        }
                        None => {
                            span class="rd-end-covers" {
                                span class="cover" style={ "--c:" (tint(f.cover, f.series_id)) } {
                                    @if let Some(c) = f.cover { (picture(c)) }
                                    span class="tag" { "READ" }
                                }
                            }
                        }
                    }
                    div class="rd-end-text" {
                        p class="rd-end-done" { (icon(Icon::Check)) (f.label) " finished" }
                        @match &f.next {
                            Some(n) => {
                                h1 { (n.label) }
                                p class="rd-end-facts" {
                                    (n.elsewhere.unwrap_or(f.series)) " · "
                                    @if n.epub { (plural(n.length, ("chapter", "chapters"))) } @else { (plural(n.length, ("page", "pages"))) }
                                    @if let Some(at) = n.at { " · at " @if n.epub { "chapter " } @else { "page " } (at) }
                                }
                            }
                            None => {
                                h1 { (f.series) }
                                p class="rd-end-facts" {
                                    @if read == all { "Every " (f.words.0) " read." } @else { "The last " (f.words.0) " of the series." }
                                }
                            }
                        }
                        @if all > 1 {
                            @if all <= 60 {
                                div class="rd-end-segs" role="img" aria-label={ (read) " of " (all) " " (f.words.1) " read" } {
                                    @for (i, d) in f.done.iter().enumerate() {
                                        span class={ @if *d { "done" } @else if Some(i) == next_at { "next" } } {}
                                    }
                                }
                            } @else {
                                span class="bar rd-end-bar" style={ "--p:" (read * 100 / all) } {}
                            }
                            p class="dim small" {
                                (read) " of " (plural(all as i64, f.words)) " read"
                                @if read < all { " · " (all - read) " to go" }
                            }
                        }
                        div class="rd-end-actions" {
                            @match &f.next {
                                Some(n) => {
                                    a class="btn light big" href=(n.url()) data-start {
                                        (icon(Icon::Play))
                                        @if n.at.is_some() { "Read on " } @else { "Start " }
                                        (in_text(n.label)) " "
                                        kbd { (forward_key) }
                                    }
                                    a class="btn big glass" href=(up) { "Back to series" }
                                }
                                None => {
                                    a class="btn light big" href=(up) data-start { "Back to series " kbd { (forward_key) } }
                                }
                            }
                        }
                    }
                }
                div class="rd-end-more" {
                    @for o in f.others {
                        a class="rd-end-other" href=(o.url) {
                            span class="cover" style={ "--c:" (tint(o.cover, o.series_id)) } {
                                @if let Some(c) = o.cover { (picture(c)) }
                            }
                            span {
                                b { (o.series) }
                                span class="dim" { "Continue " (short_book(&o.book)) " · " (o.percent) "%" }
                            }
                        }
                    }
                    a class="rd-end-other" href=(again) {
                        span class="rd-end-again" { (icon(Icon::RotateCcw)) }
                        span {
                            b { "Read " (in_text(f.label)) " again" }
                            span class="dim" { "From " @if f.epub { "the first chapter" } @else { "page 1" } }
                        }
                    }
                }
            }
        }
    };
    let title = format!("{} finished · {} · Koma-1", f.label, f.series);
    frame(
        Frame {
            title: &title,
            theme: theme(f.me),
            follow: false,
            head: html! {
                script type="module" src=(assets::end_js_url()) {}
                @if let Some(n) = &f.next { link rel="prefetch" href=(n.url()); }
            },
            kept: None,
            edge: false,
            prefetch: true,
        },
        body,
    )
    .into_string()
}

/// The book's pages for the reader's script: `{"p": [{"h", "f", "w", "ht",
/// "s": [screen copy width, height] or null, "t": thumbnail width or null,
/// "c": the copies' version}],
/// "vid": [{"h", "f", "at", "n", "d", "w", "ht", "t", "c"}]}`: a video's
/// "t" and "c" are its thumbnail's, as a page's, once it has one.
pub fn pages_json(pages: &[PageImage], videos: &[crate::catalog::Video]) -> String {
    let p: Vec<serde_json::Value> = pages
        .iter()
        .map(|p| {
            serde_json::json!({
                "h": p.hash.to_hex().to_string(),
                "f": p.format,
                "w": p.width,
                "ht": p.height,
                "s": p.screen,
                "t": p.thumb,
                "c": p.version,
            })
        })
        .collect();
    // A photo set's videos (M10): `at` photos come before each; served at
    // `/v/<h>.<f>`; `d` its length in milliseconds, if known.
    let vids: Vec<serde_json::Value> = videos
        .iter()
        .map(|v| {
            serde_json::json!({
                "h": v.hash.to_hex().to_string(),
                "f": v.format,
                "at": v.at,
                "n": v.name,
                "d": v.duration_ms,
                "w": v.size.map(|s| s.width),
                "ht": v.size.map(|s| s.height),
                "t": v.thumb.map(|t| t.0),
                "c": v.thumb.map(|t| t.2),
            })
        })
        .collect();
    serde_json::json!({ "p": p, "vid": vids }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_itself_unless_a_copy_stands_in() {
        let page = |format: &str, screen| PageImage {
            hash: blake3::hash(b"Starfall"),
            format: format.into(),
            width: 6000,
            height: 4000,
            screen,
            thumb: Some(540),
            version: 2,
        };
        let h = blake3::hash(b"Starfall").to_hex();
        // A big photo: its screen copy, the page itself where the browser
        // wants more pixels.
        let big = page("jpg", Some((2560, 1707)));
        assert_eq!(big.url(), format!("/p/{h}.screen.2560.c2.jpg"));
        assert_eq!(
            big.srcset(),
            format!("/p/{h}.screen.2560.c2.jpg 2560w, /p/{h}.jpg 6000w")
        );
        // Most browsers cannot show JPEG XL: its copy alone.
        let jxl = page("jxl", Some((2560, 1707)));
        assert_eq!(jxl.url(), format!("/p/{h}.screen.2560.c2.jpg"));
        assert!(jxl.srcset().is_empty());
        // No copy: the page itself.
        let small = page("png", None);
        assert_eq!(small.url(), format!("/p/{h}.png"));
        assert!(small.srcset().is_empty());
        assert!(
            small
                .thumb("")
                .into_string()
                .contains(&format!(
                    "<source type=\"image/avif\" srcset=\"/p/{h}.thumb.540.c2.avif\"><img src=\"/p/{h}.thumb.540.c2.jpg\""
                ))
        );
    }

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    #[test]
    fn a_series_starts_where_the_account_says_unless_it_has_its_own() {
        let s = Settings::of(&[], 4, true);
        assert_eq!(
            (s.mode, s.fit, s.background),
            (Mode::Auto, Fit::Page, Background::Black)
        );
        assert!(s.rtl);
        let kept = [
            kv("mode", "double"),
            kv("bg", "dim"),
            kv("fit", "width"),
            kv("fit:4", "height"),
            kv("dir:4", "ltr"),
            // A direction for every series is not a thing: it is the library's.
            kv("dir", "ltr"),
        ];
        let s = Settings::of(&kept, 4, true);
        assert_eq!(
            (s.mode, s.fit, s.background),
            (Mode::Double, Fit::Height, Background::Dim)
        );
        assert!(!s.rtl);
        let s = Settings::of(&kept, 5, true);
        assert_eq!(s.fit, Fit::Width);
        assert!(s.rtl);
    }
}
