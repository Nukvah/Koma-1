//! The EPUB reader (docs/UI/reader: Epub.html, EpubText.html,
//! EpubPhone.html): one chapter as a column of text, a floating top bar
//! (back, Contents, where it is, text settings, fullscreen) and a dock (the
//! chapters before and after, a bar with a segment per chapter sized by its
//! length, how far and how long is left).
//!
//! The text's settings are the account's, for every EPUB: written into the
//! page as `data-` values, so the text is drawn in them from the start.
//! Without a script it reads by links: the chapters around it, the
//! contents (`#contents`). The script (assets/ui/epub.js) adds the text
//! settings sheet, how far and the time left, the bars hiding as the text
//! scrolls, and the position kept with the account.
//!
//! The page's security policy allows no inline style or script (the
//! chapter is the book's): sizes are classes and `data-` values, and what
//! must be measured (each chapter's share of the bar) the script sets.

use maud::{Markup, PreEscaped, html};

use super::assets;
use super::icons::{Icon, icon};
use super::library::plural;
use super::page::{Frame, frame};
use crate::auth::Viewer;
use crate::catalog::TocRow;

/// The text sizes, in px.
pub const SIZES: [u8; 8] = [16, 17, 18, 19, 20, 22, 24, 26];

/// Words a minute, for the time left.
const WORDS_A_MINUTE: u64 = 230;

/// About how many bytes of a cleaned chapter are a word (its text, a
/// space, and its share of the markup).
const BYTES_A_WORD: u64 = 7;

macro_rules! named {
    ($t:ident { $($v:ident => $n:literal / $label:literal),* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $t { $($v),* }

        impl $t {
            pub const ALL: &[$t] = &[$($t::$v),*];

            /// How it is kept, and its `data-` value.
            pub fn name(self) -> &'static str {
                match self { $($t::$v => $n),* }
            }

            pub fn label(self) -> &'static str {
                match self { $($t::$v => $label),* }
            }

            pub fn parse(s: &str) -> Option<$t> {
                Self::ALL.iter().copied().find(|x| x.name() == s)
            }
        }
    };
}

named!(Typeface { Serif => "serif" / "Serif", Sans => "sans" / "Sans", Classic => "classic" / "Classic" });
named!(Width { Narrow => "narrow" / "Narrow", Medium => "medium" / "Medium", Wide => "wide" / "Wide" });
named!(Spacing { Tight => "tight" / "Tight", Normal => "normal" / "Normal", Loose => "loose" / "Loose" });
named!(Paper { Night => "night" / "Night", Dim => "dim" / "Dim", Sepia => "sepia" / "Sepia", Paper => "paper" / "Paper" });

/// The text's settings, for every EPUB of the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text {
    /// px, one of [`SIZES`].
    pub size: u8,
    pub font: Typeface,
    pub width: Width,
    pub spacing: Spacing,
    pub page: Paper,
    /// Justified, with hyphenation.
    pub justify: bool,
}

impl Default for Text {
    fn default() -> Self {
        Text {
            size: 19,
            font: Typeface::Serif,
            width: Width::Medium,
            spacing: Spacing::Normal,
            page: Paper::Night,
            justify: false,
        }
    }
}

impl Text {
    /// From what the account keeps; a size from before the steps is
    /// taken to the nearest one.
    pub fn of(kept: &[(String, String)]) -> Text {
        let get = |k: &str| kept.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
        let d = Text::default();
        let size = get("esize")
            .and_then(|s| s.parse::<i32>().ok())
            .map_or(d.size, |s| {
                *SIZES
                    .iter()
                    .min_by_key(|&&x| (i32::from(x) - s).abs())
                    .unwrap_or(&d.size)
            });
        Text {
            size,
            font: get("efont").and_then(Typeface::parse).unwrap_or(d.font),
            width: get("ewidth").and_then(Width::parse).unwrap_or(d.width),
            spacing: get("espace").and_then(Spacing::parse).unwrap_or(d.spacing),
            page: get("epage").and_then(Paper::parse).unwrap_or(d.page),
            justify: get("ejustify") == Some("1"),
        }
    }
}

/// About how many minutes a chapter of `bytes` (cleaned) takes to read.
pub fn minutes(bytes: u64) -> u64 {
    (bytes / BYTES_A_WORD / WORDS_A_MINUTE).max(1)
}

/// `9 min`, `2 h 40 min`.
fn duration(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// A chapter of an EPUB.
pub struct Chapter<'a> {
    pub me: &'a Viewer,
    pub series_id: i64,
    pub series: &'a str,
    pub book_id: i64,
    /// "Volume 3", else the book's name.
    pub label: &'a str,
    /// 1-based.
    pub number: usize,
    pub total: usize,
    /// The chapter, cleaned at ingest (see [`crate::epub::clean`]): written
    /// into the page as it is.
    pub html: &'a str,
    pub toc: &'a [TocRow],
    /// Each chapter's length, in bytes of its cleaned text, in reading order.
    pub lengths: &'a [u64],
    /// The book's language, `""` if unknown.
    pub language: &'a str,
    pub text: Text,
    /// What the account keeps for this book ([`crate::kept`]), JSON.
    pub kept: &'a str,
}

impl Chapter<'_> {
    /// Chapter `n`'s title (1-based): its first entry in the contents.
    fn title(&self, n: usize) -> Option<&str> {
        let i = n as i64 - 1;
        self.toc
            .iter()
            .find(|t| t.chapter == i && t.anchor.is_none())
            .or_else(|| self.toc.iter().find(|t| t.chapter == i))
            .map(|t| t.title.as_str())
    }

    fn length(&self, n: usize) -> u64 {
        self.lengths.get(n.wrapping_sub(1)).copied().unwrap_or(0)
    }

    fn back(&self) -> String {
        format!("/s/{}", self.series_id)
    }
}

/// The contents: every entry, with each chapter's length; those before
/// this one read, this one marked.
fn contents(c: &Chapter<'_>) -> Markup {
    let all: u64 = c.lengths.iter().map(|&l| minutes(l)).sum();
    // Entries with no chapter of their own in the contents: one row per
    // chapter, by its number, so every chapter can be reached.
    let rows: Vec<(usize, String, Option<String>, u32)> = if c.toc.is_empty() {
        (1..=c.total)
            .map(|n| (n, format!("Chapter {n}"), None, 1))
            .collect()
    } else {
        c.toc
            .iter()
            .map(|t| {
                let n = usize::try_from(t.chapter + 1).unwrap_or(0);
                (n, t.title.clone(), t.anchor.clone(), t.level.clamp(1, 3))
            })
            .collect()
    };
    let mut shown = std::collections::HashSet::new();
    html! {
        aside class="ep-contents" id="contents" aria-label="Contents" {
            span class="ep-grip" aria-hidden="true" {}
            div class="rd-sheet-head" {
                h2 { "Contents" }
                span class="dim small" { (plural(c.total as i64, ("chapter", "chapters"))) " · " (duration(all)) }
                a class="rd-btn quiet" href="#" data-close aria-label="Close contents" { (icon(Icon::X)) }
            }
            nav class="ep-rows" {
                @for (n, title, anchor, level) in &rows {
                    @let first = anchor.is_none() && shown.insert(*n);
                    @let here = *n == c.number && first;
                    a class={ "ep-row l" (level) @if *n < c.number { " read" } }
                        href={ (n) @if let Some(a) = anchor { "#e-" (a) } }
                        aria-current=[here.then_some("page")] {
                        span class="ep-n" { @if first { (n) } }
                        span class="ep-name" { (title) }
                        span class="ep-len" {
                            @if first {
                                @if *n < c.number { (icon(Icon::Check)) "read" }
                                @else if here { span data-left-toc { (duration(minutes(c.length(*n)))) " left" } }
                                @else { (duration(minutes(c.length(*n)))) }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A segmented switch of the text sheet.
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

/// The text settings sheet.
fn text_sheet(t: Text) -> Markup {
    let step = SIZES.iter().position(|&s| s == t.size).unwrap_or(3);
    html! {
        aside class="rd-sheet ep-sheet" id="ep-text" aria-label="Text settings" hidden {
            div class="rd-sheet-head" {
                h2 { "Text" }
                button class="rd-btn quiet" type="button" data-close aria-label="Close" { (icon(Icon::X)) }
            }
            div class="rd-field" {
                p class="eyebrow" { "Size" }
                div class="ep-size" {
                    button class="ep-a small" type="button" data-size="-1" aria-label="Smaller text" { "A" }
                    span class="ep-steps" aria-hidden="true" {
                        @for i in 0..SIZES.len() { span class=[(i <= step).then_some("on")] {} }
                    }
                    button class="ep-a big" type="button" data-size="1" aria-label="Larger text" { "A" }
                    span class="ep-px" data-px { (t.size) "px" }
                }
            }
            div class="rd-field" {
                p class="eyebrow" { "Font" }
                div class="ep-fonts" role="group" aria-label="Font" {
                    @for &f in Typeface::ALL {
                        button type="button" class={ "ff-" (f.name()) } data-set="efont" value=(f.name()) aria-pressed=(if f == t.font { "true" } else { "false" }) {
                            span class="ep-aa" { "Aa" }
                            span class="dim" { (f.label()) }
                        }
                    }
                }
            }
            (choice("Column width", "ewidth", Width::ALL, t.width, Width::name, Width::label))
            (choice("Line spacing", "espace", Spacing::ALL, t.spacing, Spacing::name, Spacing::label))
            div class="rd-field" {
                p class="eyebrow" { "Page" }
                div class="ep-pages" role="group" aria-label="Page" {
                    @for &p in Paper::ALL {
                        button type="button" class={ "pg-" (p.name()) } data-set="epage" value=(p.name()) aria-pressed=(if p == t.page { "true" } else { "false" }) { (p.label()) }
                    }
                }
            }
            label class="rd-check" {
                span {
                    b { "Justify text" }
                    span class="dim" { "With hyphenation" }
                }
                input type="checkbox" data-set="ejustify" checked[t.justify];
            }
            p class="rd-saved" { "Kept for every EPUB on this account. " button type="button" data-reset { "Reset" } }
        }
    }
}

/// A chapter of an EPUB, 1-based.
pub fn chapter(c: &Chapter<'_>) -> String {
    let (n, total) = (c.number, c.total);
    let t = c.text;
    let here = c.title(n).map(str::to_owned);
    let lang: String = c
        .language
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .take(35)
        .collect();
    let end = format!("/r/{}/end", c.book_id);
    let body = html! {
        body class="ep open" data-book=(c.book_id) data-n=(n) data-total=(total)
            data-size=(t.size) data-font=(t.font.name()) data-width=(t.width.name())
            data-space=(t.spacing.name()) data-page=(t.page.name()) data-justify[t.justify]
            data-minutes=(minutes(c.length(n))) {
            header class="rd-top rd-bar ep-top" {
                a class="rd-btn back" href=(c.back()) aria-label={ "Back to " (c.series) } { (icon(Icon::ChevronLeft)) }
                a class="rd-btn wide ep-toc-btn" href="#contents" data-contents aria-label="Contents" {
                    (icon(Icon::List)) span class="ep-word" { "Contents" }
                }
                span class="rd-title ep-title" {
                    b { (c.series) " · " (c.label) }
                    span class="dim" {
                        "Chapter " (n)
                        @if let Some(h) = &here { " · " (h) }
                        span class="ep-phone-pct" { " · " span data-pct { "0%" } }
                    }
                }
                button class="rd-btn wide ep-aa-btn" type="button" data-text aria-label="Text settings" aria-expanded="false" aria-controls="ep-text" { "Aa" }
                button class="rd-btn" type="button" data-full aria-label="Fullscreen" title="Fullscreen (f)" { (icon(Icon::Maximize)) }
            }
            main class="ep-text" lang=[(!lang.is_empty()).then_some(lang.as_str())] {
                p class="ep-eyebrow" { "Chapter " (n) " of " (total) }
                (PreEscaped(c.html))
            }
            nav class="rd-dock rd-bar ep-dock" aria-label="Chapters" {
                @if n > 1 {
                    a class="rd-turn" rel="prev" href=(n - 1) title=[c.title(n - 1)] { (icon(Icon::ChevronLeft)) "Ch " (n - 1) }
                } @else {
                    a class="rd-turn" href=(c.back()) aria-label={ "Back to " (c.series) } { (icon(Icon::ChevronLeft)) span class="ep-word" { "Series" } }
                }
                div class="ep-mid" {
                    div class="ep-segs" role="img" aria-label={ "Chapter " (n) " of " (total) } {
                        @for i in 1..=total {
                            span class=[if i < n { Some("done") } else if i == n { Some("now") } else { None }] data-len=(c.length(i)) {}
                        }
                    }
                    div class="ep-facts" {
                        span { "Chapter " (n) " of " (total) " · " span data-pct { "0%" } }
                        span data-left { (duration(minutes(c.length(n)))) " left in chapter" }
                    }
                }
                @if n < total {
                    a class="rd-turn" rel="next" href=(n + 1) title=[c.title(n + 1)] { "Ch " (n + 1) (icon(Icon::ChevronRight)) }
                } @else {
                    a class="rd-turn" rel="next" href=(end) { "Finish" (icon(Icon::ChevronRight)) }
                }
            }
            (contents(c))
            (text_sheet(t))
        }
    };
    let title = match &here {
        Some(h) => format!("{h} · {} · Koma-1", c.label),
        None => format!("{} · {n}/{total} · Koma-1", c.label),
    };
    let mut head = html! {
        script type="module" src=(assets::epub_js_url()) {}
    };
    if n < total {
        head = html! { (head) link rel="next" href=(n + 1); link rel="prefetch" href=(n + 1); };
    } else {
        head = html! { (head) link rel="next" href=(end); };
    }
    if n > 1 {
        head = html! { (head) link rel="prev" href=(n - 1); };
    }
    frame(
        Frame {
            title: &title,
            theme: super::reader::theme(c.me),
            follow: false,
            head,
            kept: Some(c.kept),
            edge: false,
            prefetch: false,
        },
        body,
    )
    .into_string()
}
