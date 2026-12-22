//! Settings (docs/UI/settings): one shell for the account's own pages and
//! the admin's. On a tablet and a desktop a menu stays on the left, in two
//! groups (You; Admin, or a user's own libraries) with counts; on a phone
//! the menu is a page of its own (`/settings`), and each page has a back
//! button and its title instead.
//!
//! This file has the shell and the account's own pages: the menu, Account
//! and devices, Appearance and Reading. The admin's are in
//! [`super::admin`].

use maud::{Markup, html};

use super::icons::{Icon, icon};
use super::library::{plural, tint};
use super::page::{Doc, document};
use super::reader::{Background, Fit, Mode};
use super::{Theme, assets};
use crate::accounts::{Account, Passkey, Role, SeriesSettings, Session};
use crate::auth::Viewer;
use crate::catalog::Cover;
use crate::libraries::Library;

/// Where in the settings a page is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Here {
    /// The menu itself (a phone's page; a list on a larger screen too).
    Menu,
    Account,
    Appearance,
    Reading,
    Libraries,
    Users,
    Jobs,
    /// The admin's: what takes the space, and what converting saved.
    Storage,
    Trash,
    Uploads,
    /// The admin's: the newer Koma-1 there is.
    Updates,
    /// Takeout: reached from Account and Libraries, not in the menu.
    Takeout,
}

impl Here {
    /// The page's title, and its menu entry's.
    pub fn title(self) -> &'static str {
        match self {
            Here::Menu => "Settings",
            Here::Account => "Account and devices",
            Here::Appearance => "Appearance",
            Here::Reading => "Reading",
            Here::Libraries => "Libraries",
            Here::Users => "Users and roles",
            Here::Jobs => "Jobs",
            Here::Storage => "Storage",
            Here::Trash => "Trash",
            Here::Uploads => "Upload log",
            Here::Updates => "Updates",
            Here::Takeout => "Takeout",
        }
    }

    /// The page's address.
    pub fn url(self) -> &'static str {
        match self {
            Here::Menu => "/settings",
            Here::Account => "/account",
            Here::Appearance => "/appearance",
            Here::Reading => "/reading",
            Here::Libraries => "/libraries",
            Here::Users => "/users",
            Here::Jobs => "/jobs",
            Here::Storage => "/storage",
            Here::Trash => "/trash",
            Here::Uploads => "/uploads",
            Here::Updates => "/updates",
            Here::Takeout => "/takeout",
        }
    }

    /// The name in the menu: shorter than some titles.
    pub fn label(self) -> &'static str {
        match self {
            Here::Uploads => "Uploads",
            h => h.title(),
        }
    }
}

/// The counts beside the menu's entries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Libraries the account may change.
    pub libraries: usize,
    /// Accounts (the admin's).
    pub accounts: usize,
    /// Jobs running, paused or waiting.
    pub jobs: usize,
    /// Things in the trash the account may act on.
    pub trash: usize,
}

/// The menu's groups for `role`: the account's own pages, then the
/// admin's (a user's: its own libraries, jobs, trash and uploads; a
/// guest's: none).
pub fn groups(role: Role) -> Vec<(&'static str, Vec<Here>)> {
    let you = ("You", vec![Here::Account, Here::Appearance, Here::Reading]);
    match role {
        Role::Admin => vec![
            you,
            (
                "Admin",
                vec![
                    Here::Libraries,
                    Here::Users,
                    Here::Jobs,
                    Here::Storage,
                    Here::Trash,
                    Here::Uploads,
                    Here::Updates,
                ],
            ),
        ],
        Role::User => vec![
            you,
            (
                "Your libraries",
                vec![Here::Libraries, Here::Jobs, Here::Trash, Here::Uploads],
            ),
        ],
        Role::Guest => vec![you],
    }
}

/// A count beside an entry on a larger screen, if any.
fn count(here: Here, c: &Counts) -> Option<usize> {
    match here {
        Here::Users => Some(c.accounts),
        Here::Jobs => Some(c.jobs),
        Here::Trash => Some(c.trash),
        _ => None,
    }
    .filter(|&n| n > 0)
}

/// A settings page.
pub struct Frame<'a> {
    pub me: &'a Viewer,
    pub here: Here,
    pub counts: &'a Counts,
    /// The libraries the account sees, for the quick search panel.
    pub libraries: &'a [Library],
    /// The page's own scripts.
    pub head: Markup,
    pub main: Markup,
}

/// The whole page.
pub fn page(f: Frame<'_>) -> String {
    let title = format!("{} · Koma-1", f.here.title());
    let back = if f.here == Here::Menu {
        "/"
    } else {
        "/settings"
    };
    document(Doc {
        title: &title,
        theme: f.me.theme,
        follow: f.me.follow,
        head: html! {
            script type="module" src=(assets::shell_js_url()) {}
            script type="module" src=(assets::search_js_url()) {}
            script type="module" src=(assets::settings_js_url()) {}
            (f.head)
        },
        body: html! {
            div class="st" {
                nav class="st-side" aria-label="Settings" {
                    a class="st-back" href="/" { (icon(Icon::ChevronLeft)) "Back to library" }
                    a class="st-title" href="/settings" { "Settings" }
                    @for (group, items) in groups(f.me.role) {
                        div class="st-group" {
                            p class="side-head" { (group) }
                            @for h in items {
                                a class="st-link" href=(h.url()) aria-current=[(h == f.here).then_some("page")] {
                                    span class="grow" { (h.label()) }
                                    @if let Some(n) = count(h, f.counts) { span class="st-n" { (n) } }
                                    @if h == Here::Updates && let Some(u) = &f.me.update { span class="st-n" { (u.version) } }
                                }
                            }
                        }
                    }
                }
                div class="st-main" {
                    header class="st-top" {
                        a class="icon-btn" href=(back) aria-label=(if f.here == Here::Menu { "Back to library" } else { "Back to settings" }) {
                            (icon(Icon::ChevronLeft))
                        }
                        h1 { (f.here.title()) }
                    }
                    main id="main" { (f.main) }
                }
            }
            (super::search::panel(f.libraries))
        },
    })
    .into_string()
}

/// A page's heading on a larger screen: its title, a line under it, and
/// its actions on the right. On a phone the top bar has the title.
pub fn head(here: Here, lead: Markup, actions: Markup) -> Markup {
    html! {
        div class="st-head" {
            div class="grow" {
                h1 { (here.title()) }
                p class="lead" { (lead) }
            }
            div class="st-acts" { (actions) }
        }
    }
}

/// A note after a change (`ok`) or a refusal.
pub fn notes(done: Option<&str>, error: Option<&str>) -> Markup {
    html! {
        @if let Some(d) = done {
            div class="note" role="status" { (icon(Icon::Check)) span class="grow" { (d) } }
        }
        @if let Some(e) = error {
            div class="note danger" role="alert" { (icon(Icon::CircleAlert)) span class="grow" { (e) } }
        }
    }
}

/// The account's initial.
pub fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// An account's colour: the accent for the one signed in, else one of the
/// library colours by its id.
pub fn avatar_colour(id: i64, me: i64) -> &'static str {
    const COLOURS: [&str; 6] = [
        "#FF8A65", "#5DD39E", "#E58FE0", "#E8C468", "#6CC4E8", "#F2808A",
    ];
    if id == me {
        "var(--accent)"
    } else {
        COLOURS[id.rem_euclid(COLOURS.len() as i64) as usize]
    }
}

pub fn role_label(role: Role) -> &'static str {
    match role {
        Role::Admin => "Admin",
        Role::User => "User",
        Role::Guest => "Guest",
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `(year, month 1–12, day)` of a time.
fn ymd(t: i64) -> (i64, usize, u32) {
    let d = crate::html::date(t);
    let y = d[..4].parse().unwrap_or(1970);
    let m = d[5..7].parse().unwrap_or(1);
    let day = d[8..10].parse().unwrap_or(1);
    (y, m, day)
}

/// `March 2026`.
pub fn month_year(t: i64) -> String {
    let (y, m, _) = ymd(t);
    format!("{} {y}", MONTHS[m.clamp(1, 12) - 1])
}

/// `12 Mar 2026`, or `12 Mar` within the year of `now`.
pub fn short_date(t: i64, now: i64) -> String {
    let (y, m, d) = ymd(t);
    let month = &MONTHS[m.clamp(1, 12) - 1][..3];
    if y == ymd(now).0 {
        format!("{d} {month}")
    } else {
        format!("{d} {month} {y}")
    }
}

/// `5 minutes ago`, `yesterday`, `2026-09-02`.
pub fn ago(t: i64, now: i64) -> String {
    let d = (now - t).max(0);
    match d {
        0..60 => "now".into(),
        60..3600 => format!("{} min ago", d / 60),
        3600..86_400 => {
            let h = d / 3600;
            format!("{h} hour{} ago", if h == 1 { "" } else { "s" })
        }
        86_400..172_800 => "yesterday".into(),
        172_800..2_592_000 => format!("{} days ago", d / 86_400),
        _ => crate::html::date(t),
    }
}

/// What a guest is told about its private libraries, made a guest: who did
/// it and when, how many and how big, until when the trash keeps them, and
/// how to have them back. `None` once they are erased.
pub fn demotion_notice(d: &crate::accounts::Demotion, now: i64) -> Option<String> {
    let kept = match d.until {
        Some(t) if t <= now => return None,
        Some(t) => format!("until {}", crate::html::date(t)),
        None => "until the trash is emptied".to_owned(),
    };
    Some(format!(
        "{by} made you a guest on {on}: your {what} are in the trash {kept}, where nobody sees \
         them. Ask {by} to make you a user again before then to have them back, or \
         <a href=/takeout>take them out</a> meanwhile.",
        by = crate::html::escape(&d.by),
        on = crate::html::date(d.at),
        what = how_much(d.libraries, d.series, d.size),
    ))
}

/// "2 private libraries (34 series, 1.2 GB)".
fn how_much(libraries: usize, series: usize, size: u64) -> String {
    format!(
        "{libraries} private librar{} ({series} series, {})",
        if libraries == 1 { "y" } else { "ies" },
        crate::html::human_size(size)
    )
}

// The menu.

/// `/settings`: the account, then the menu's groups, each entry with what
/// it holds; Sign out last.
pub fn menu(me: &Viewer, counts: &Counts) -> Markup {
    let value = |h: Here| -> Option<String> {
        match h {
            Here::Appearance => Some(me.theme.label().to_owned()),
            Here::Libraries => Some(counts.libraries.to_string()),
            Here::Users => Some(counts.accounts.to_string()),
            Here::Jobs if counts.jobs > 0 => Some(format!("{} going", counts.jobs)),
            Here::Trash if counts.trash > 0 => Some(counts.trash.to_string()),
            Here::Updates => me.update.as_ref().map(|u| format!("{} is out", u.version)),
            _ => None,
        }
        .filter(|v| v != "0")
    };
    html! {
        div class="st-menu" {
            div class="st-card st-who" {
                span class="avatar big" aria-hidden="true" { (initial(&me.name)) }
                span class="grow" { b { (me.name) } span class="dim" { (role_label(me.role)) } }
            }
            @for (group, items) in groups(me.role) {
                p class="side-head" { (group) }
                div class="st-card st-list" {
                    @for h in items {
                        a class="st-item" href=(h.url()) {
                            span class="grow" { (h.label()) }
                            @if let Some(v) = value(h) { span class="dim" { (v) } }
                            (icon(Icon::ChevronRight))
                        }
                    }
                }
            }
            form class="st-card st-list" method="post" action="/signout" {
                button class="st-item danger" type="submit" { "Sign out" }
            }
            p class="dim small st-version" { "Koma-1 " (env!("CARGO_PKG_VERSION")) }
        }
    }
}

// Account and devices.

/// What `/account` shows.
pub struct AccountPage<'a> {
    pub account: &'a Account,
    pub sessions: &'a [Session],
    /// This request's session.
    pub current: Option<[u8; 32]>,
    pub passkeys: &'a [Passkey],
    /// Books begun, and finished.
    pub started: i64,
    pub finished: i64,
    /// Series with reader settings of their own.
    pub series_settings: i64,
    /// Whether it has something to take out.
    pub takeout: bool,
    /// What a guest made one is told (HTML).
    pub notice: Option<String>,
    pub done: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// How an account signs in: `a password and 2 passkeys`.
fn signs_in_with(password: bool, passkeys: usize) -> String {
    let keys = match passkeys {
        0 => None,
        1 => Some("a passkey".to_owned()),
        n => Some(format!("{n} passkeys")),
    };
    match (password, keys) {
        (true, Some(k)) => format!("signs in with a password and {k}"),
        (true, None) => "signs in with a password".to_owned(),
        (false, Some(k)) => format!("signs in with {k}"),
        (false, None) => "signs in through the proxy".to_owned(),
    }
}

/// Whether a session is on a phone or tablet, by its device's name.
fn handheld(agent: &str) -> bool {
    ["iPhone", "iPad", "Android"]
        .iter()
        .any(|s| agent.contains(s))
}

pub fn account(p: &AccountPage<'_>) -> Markup {
    let now = crate::accounts::now();
    let a = p.account;
    html! {
        (super::parts::warning(p.notice.as_deref()))
        (notes(p.done, p.error))
        section class="st-card st-who" {
            span class="avatar big" aria-hidden="true" { (initial(&a.name)) }
            span class="grow" {
                b class="st-name" { (a.name) }
                span class="dim" {
                    (role_label(a.role)) " · " (signs_in_with(a.password.is_some(), p.passkeys.len()))
                    " · account since " (month_year(a.created))
                }
            }
            span class="st-badge" { (role_label(a.role).to_uppercase()) }
        }
        div class="st-two" {
            @if a.password.is_some() {
                form class="st-card st-form" method="post" action="/account/password" {
                    h2 { "Password" }
                    p class="dim small" { "Changing it signs out your other devices." }
                    input type="hidden" name="name" autocomplete="username" value=(a.name);
                    label class="field" { "Current password"
                        input name="current" type="password" autocomplete="current-password" required;
                    }
                    label class="field" { "New password"
                        input name="password" type="password" autocomplete="new-password" minlength="10" required;
                    }
                    label class="field" { "New password again"
                        input name="again" type="password" autocomplete="new-password" required;
                    }
                    div { button class="btn primary" type="submit" { "Change password" } }
                }
            } @else {
                section class="st-card" {
                    h2 { "Password" }
                    p class="dim small" { "This account has no password: you sign in through the proxy, or with a passkey." }
                }
            }
            section class="st-card" {
                div class="st-card-head" {
                    h2 { "Passkeys" }
                    button class="btn" type="button" id="pk-add" hidden { (icon(Icon::Plus)) "Add a passkey" }
                }
                p id="pk-msg" class="alert" hidden {}
                @if p.passkeys.is_empty() {
                    p class="dim small" { "None yet. A passkey signs you in with this device's screen lock or a security key; the site needs HTTPS (or localhost)." }
                } @else {
                    div class="st-rows" {
                        @for k in p.passkeys {
                            div class="st-row" {
                                span class="st-ico" { (icon(Icon::KeyRound)) }
                                span class="grow" {
                                    b { (k.name) }
                                    span class="dim" {
                                        "Added " (short_date(k.added, now)) " · "
                                        @match k.used { Some(t) => { "used " (ago(t, now)) }, None => "never used" }
                                    }
                                }
                                form method="post" action="/account/passkey" {
                                    input type="hidden" name="id" value=(crate::b64::encode(&k.id));
                                    button class="btn" type="submit" name="do" value="remove" aria-label={ "Remove the passkey " (k.name) } { "Remove" }
                                }
                            }
                        }
                    }
                }
            }
        }
        section class="st-card" {
            div class="st-card-head" {
                h2 { "Signed in" }
                @if p.sessions.len() > 1 {
                    form method="post" action="/account/signout" {
                        input type="hidden" name="s" value="others";
                        button class="btn" type="submit" { "Sign out everywhere else" }
                    }
                }
            }
            div class="st-rows" {
                @for s in p.sessions {
                    @let this = p.current == Some(s.hash);
                    div class="st-row" {
                        span class="st-ico" { (icon(if handheld(&s.agent) { Icon::Smartphone } else { Icon::Laptop })) }
                        span class="grow" {
                            b { (s.agent) }
                            span class="dim" {
                                @if this || now - s.seen < 120 { "Active now" } @else { "Last active " (ago(s.seen, now)) }
                                @if !s.addr.is_empty() { " · " (s.addr) }
                            }
                        }
                        @if this {
                            span class="st-tag ok" { "This device" }
                        } @else {
                            form method="post" action="/account/signout" {
                                input type="hidden" name="s" value=(&blake3::Hash::from(s.hash).to_hex()[..16]);
                                button class="btn" type="submit" { "Sign out" }
                            }
                        }
                    }
                }
            }
            p class="dim small" { "A device not seen for 90 days is signed out by itself; without “keep me signed in”, when its browser closes or after a day unused." }
        }
        section class="st-card st-line" {
            div class="grow" {
                h2 { "Your reading" }
                p class="dim small" {
                    "Progress and reader settings are kept with your account, so every device picks up where you left off. "
                    (plural(p.started, ("book", "books"))) " started, " (p.finished) " finished"
                    @if p.series_settings > 0 { "; " (plural(p.series_settings, ("series", "series"))) " with settings of their own" }
                    "."
                }
            }
            @if p.takeout {
                a class="btn" href="/takeout" { "Take out my libraries…" }
            }
        }
    }
}

// Appearance.

/// A theme's kind under its name.
fn theme_kind(t: Theme) -> &'static str {
    match t {
        Theme::Afterglow => "dark · default",
        Theme::Ink => "dark · OLED",
        Theme::Paper => "light",
        _ => "dark",
    }
}

/// `/appearance`: the six themes as large tiles, Follow the system, and
/// what a theme leaves alone. The same form as the account menu's picker
/// (the shell's script applies a choice at once).
pub fn appearance(me: &Viewer) -> Markup {
    html! {
        (head(Here::Appearance, html! { "Kept with your account, on every device. The same picker is in the account menu." }, html! {}))
        form class="st-card" method="post" action="/theme" data-themes {
            input type="hidden" name="back" value="/appearance";
            div class="st-card-head" {
                h2 { "Theme" }
                label class="check" {
                    input type="checkbox" name="follow" value="1" checked[me.follow];
                    "Follow the system's light and dark"
                }
            }
            div class="st-themes" {
                @for t in Theme::ALL {
                    button class="st-theme" type="submit" name="theme" value=(t.name())
                        aria-pressed=(if t == me.theme { "true" } else { "false" }) {
                        span class="st-mini" data-theme=(t.name()) aria-hidden="true" {
                            span class="m-side" {}
                            span class="m-body" {
                                span class="m-bar" {}
                                span class="m-cards" { span {} span {} span {} }
                                span class="m-accent" {}
                            }
                        }
                        span class="st-tname" { b { (t.label()) } span class="dim" { (theme_kind(t)) } }
                    }
                }
            }
            p class="st-follow" { "Following the system: " b { "Paper" } " when it is light, the theme picked here when it is dark." }
        }
        section class="st-card st-line" {
            div class="grow" {
                h2 { "What a theme leaves alone" }
                p class="dim small" { "Library colours, cover colours, the reader's page background and the EPUB page colours stay as they are. Those are set in Reading." }
            }
            a class="btn" href="/reading" { "Reading settings" }
        }
    }
}

// Reading.

/// A series with settings of its own, and its name and cover if the
/// account still sees it.
pub type OwnSettings = (SeriesSettings, Option<(String, Option<Cover>)>);

/// What `/reading` shows.
pub struct ReadingPage<'a> {
    /// Where a series starts: the account's, else the reader's own.
    pub mode: Mode,
    pub fit: Fit,
    pub background: Background,
    /// The EPUB text settings, and whether any is the account's own.
    pub text: super::epub::Text,
    pub text_kept: bool,
    /// The series with their own settings: id, name, cover, settings.
    pub series: &'a [OwnSettings],
    pub done: Option<&'a str>,
}

fn mode_label(m: Mode) -> &'static str {
    match m {
        Mode::Auto => "Auto",
        Mode::Single => "Single",
        Mode::Double => "Double",
        Mode::Strip => "Strip",
    }
}

fn fit_label(f: Fit) -> &'static str {
    match f {
        Fit::Page => "Page",
        Fit::Width => "Width",
        Fit::Height => "Height",
    }
}

fn background_label(b: Background) -> &'static str {
    match b {
        Background::Black => "Black",
        Background::Dim => "Dim",
        Background::Paper => "Paper",
    }
}

/// A series' own settings in words: `Double · shifted by one page`.
pub fn settings_words(settings: &[(String, String)]) -> String {
    let words: Vec<String> = settings
        .iter()
        .filter_map(|(k, v)| match k.as_str() {
            "dir" => Some(
                if v == "rtl" {
                    "right to left"
                } else {
                    "left to right"
                }
                .to_owned(),
            ),
            "mode" => Mode::parse(v).map(|m| mode_label(m).to_owned()),
            "fit" => Fit::parse(v).map(|f| format!("fit {}", fit_label(f).to_lowercase())),
            "shift" if v == "1" => Some("shifted by one page".to_owned()),
            "bg" => Background::parse(v)
                .map(|b| format!("{} background", background_label(b).to_lowercase())),
            _ => None,
        })
        .collect();
    let s = words.join(" · ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "As they start".to_owned(),
    }
}

/// A row of radio buttons drawn as a segmented switch.
fn segment<T: Copy + PartialEq>(
    legend: &str,
    name: &str,
    all: &[T],
    current: T,
    value: impl Fn(T) -> &'static str,
    label: impl Fn(T) -> &'static str,
) -> Markup {
    html! {
        fieldset class="st-field" {
            legend { (legend) }
            div class="st-seg" {
                @for &x in all {
                    label {
                        input type="radio" name=(name) value=(value(x)) checked[x == current];
                        span { (label(x)) }
                    }
                }
            }
        }
    }
}

pub fn reading(p: &ReadingPage<'_>) -> Markup {
    let t = &p.text;
    html! {
        (head(Here::Reading, html! { "Where a series starts. Whatever you change in the reader is kept for that series, on every device." }, html! {}))
        (notes(p.done, None))
        div class="st-two" {
            form class="st-card st-form" method="post" action="/reading" data-auto {
                h2 { "Comics and manga" }
                (segment("Page mode", "mode", Mode::ALL, p.mode, Mode::name, mode_label))
                p class="dim small" { "Auto shows two pages side by side on a wide screen, and one scroll for tall webtoon strips." }
                (segment("Fit", "fit", Fit::ALL, p.fit, Fit::name, fit_label))
                fieldset class="st-field" {
                    legend { "Background" }
                    div class="st-bgs" {
                        @for &b in Background::ALL {
                            label class={ "bg-" (b.name()) } {
                                input type="radio" name="bg" value=(b.name()) checked[b == p.background];
                                span { (background_label(b)) }
                            }
                        }
                    }
                }
                p class="dim small" { "The reading direction comes from the library (manga right to left, the others left to right) unless you change it for a series." }
                div class="st-save" { button class="btn primary" type="submit" { "Save" } }
            }
            section class="st-card st-form" {
                h2 { "EPUB" }
                div class="st-aa" {
                    span class={ "aa ff-" (t.font.name()) } aria-hidden="true" { "Aa" }
                    p {
                        (t.font.label()) " · " (t.size) " px · " (t.width.label()) " column · " (t.spacing.label()) " spacing" br;
                        (t.page.label()) " page · " (if t.justify { "justified" } else { "not justified" })
                    }
                }
                p class="dim small" { "One setting for every EPUB, changed from " b { "Aa" } " in the reader." }
                @if p.text_kept {
                    form method="post" action="/reading/reset" {
                        input type="hidden" name="s" value="epub";
                        button class="btn" type="submit" { "Reset to the defaults" }
                    }
                }
            }
        }
        section class="st-card" {
            div class="st-card-head" {
                h2 { "Series with their own settings" }
                @if p.series.len() > 1 {
                    form method="post" action="/reading/reset" {
                        input type="hidden" name="s" value="all";
                        button class="btn" type="submit" { "Reset all " (p.series.len()) }
                    }
                }
            }
            @if p.series.is_empty() {
                p class="dim small" { "None yet: a series gets its own settings when you change one in the reader." }
            } @else {
                div class="st-rows" {
                    @for (s, about) in p.series {
                        div class="st-row" {
                            @let (name, cover) = match about { Some((n, c)) => (n.as_str(), c.as_ref()), None => ("A series no longer here", None) };
                            span class="st-swatch" style={ "--c:" (tint(cover, s.series)) } {}
                            span class="grow" {
                                @if about.is_some() { a href={ "/s/" (s.series) } { b { (name) } } } @else { b { (name) } }
                                span class="dim" { (settings_words(&s.settings)) }
                            }
                            form method="post" action="/reading/reset" {
                                input type="hidden" name="s" value=(s.series);
                                button class="btn" type="submit" aria-label={ "Reset " (name) } { "Reset" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_ago() {
        assert_eq!(ago(1000, 1010), "now");
        assert_eq!(ago(1000, 1000 + 300), "5 min ago");
        assert_eq!(ago(0, 3 * 3600), "3 hours ago");
        assert_eq!(ago(0, 90_000), "yesterday");
        assert_eq!(ago(0, 5 * 86_400), "5 days ago");
    }

    fn viewer(role: Role) -> Viewer {
        Viewer {
            id: 1,
            name: "mirelle".into(),
            role,
            session: None,
            owners: Default::default(),
            theme: Theme::Moss,
            follow: false,
            update: None,
        }
    }

    fn render(me: &Viewer, here: Here, counts: &Counts) -> String {
        page(Frame {
            me,
            here,
            counts,
            libraries: &[],
            head: html! {},
            main: html! { p { "Moonforge" } },
        })
    }

    #[test]
    fn the_menu_has_what_the_role_may_see() {
        let counts = Counts {
            libraries: 5,
            accounts: 4,
            jobs: 1,
            trash: 23,
        };
        let p = render(&viewer(Role::Admin), Here::Jobs, &counts);
        assert!(p.contains("<title>Jobs · Koma-1</title>"), "{p}");
        assert!(
            p.contains("href=\"/jobs\" aria-current=\"page\"><span class=\"grow\">Jobs</span><span class=\"st-n\">1</span>"),
            "{p}"
        );
        assert!(p.contains("<span class=\"st-n\">23</span>"), "{p}");
        assert!(p.contains("href=\"/users\""), "{p}");
        assert!(
            p.contains("href=\"/settings\" aria-label=\"Back to settings\""),
            "{p}"
        );
        let p = render(&viewer(Role::User), Here::Account, &counts);
        assert!(
            p.contains(">Your libraries<") && !p.contains("href=\"/users\""),
            "{p}"
        );
        let p = render(&viewer(Role::Guest), Here::Menu, &Counts::default());
        assert!(
            !p.contains("href=\"/libraries\"") && !p.contains("href=\"/jobs\""),
            "{p}"
        );
        assert!(
            p.contains("href=\"/\" aria-label=\"Back to library\""),
            "{p}"
        );
    }

    #[test]
    fn the_phone_menu_says_what_each_holds() {
        let counts = Counts {
            libraries: 5,
            accounts: 4,
            jobs: 1,
            trash: 0,
        };
        let m = menu(&viewer(Role::Admin), &counts).into_string();
        assert!(
            m.contains("Appearance</span><span class=\"dim\">Moss</span>"),
            "{m}"
        );
        assert!(
            m.contains("Jobs</span><span class=\"dim\">1 going</span>"),
            "{m}"
        );
        assert!(
            m.contains("Trash</span><svg"),
            "no count for an empty trash: {m}"
        );
        assert!(m.contains("action=\"/signout\""), "{m}");
    }

    #[test]
    fn dates_and_settings_in_words() {
        // 2026-03-12.
        let t = 1_773_273_600;
        assert_eq!(month_year(t), "March 2026");
        assert_eq!(short_date(t, t), "12 Mar");
        assert_eq!(short_date(t, t + 400 * 86_400), "12 Mar 2026");
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        assert_eq!(
            settings_words(&[kv("mode", "double"), kv("shift", "1")]),
            "Double · shifted by one page"
        );
        assert_eq!(
            settings_words(&[kv("dir", "rtl"), kv("fit", "width")]),
            "Right to left · fit width"
        );
        assert_eq!(settings_words(&[kv("bg", "dim")]), "Dim background");
        assert_eq!(
            signs_in_with(true, 2),
            "signs in with a password and 2 passkeys"
        );
        assert_eq!(signs_in_with(false, 0), "signs in through the proxy");
    }

    #[test]
    fn appearance_marks_the_theme_and_comes_back_here() {
        let p = appearance(&viewer(Role::Guest)).into_string();
        assert_eq!(p.matches("class=\"st-theme\"").count(), 6);
        assert!(p.contains("value=\"moss\" aria-pressed=\"true\""), "{p}");
        assert!(p.contains("name=\"back\" value=\"/appearance\""), "{p}");
        assert!(p.contains("data-themes"), "{p}");
    }
}
