//! The shell every library page sits in (docs/UI/Afterglow.html,
//! themes/Picker.html): the sidebar, the top bar with search and the
//! account's menu, and the page. On a phone the sidebar is a drawer behind
//! the menu button; on a tablet and a desktop it stays.

use maud::{Markup, html};

use super::icons::{Icon, icon};
use super::page::{Doc, document};
use super::{Theme, assets};
use crate::accounts::Role;
use crate::auth::Viewer;
use crate::libraries::Library;

/// What the sidebar marks as where the page is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Here<'a> {
    /// Every library, or none in particular.
    Library,
    /// One library, by folder.
    In(&'a str),
    /// What was read and added lately.
    Recent,
    /// Collections.
    Collections,
    /// Adding files.
    Ingest,
    /// Search results: the search field is the page's own.
    Search,
    /// Somewhere the sidebar has no entry for.
    Elsewhere,
}

/// A page in the shell.
pub struct Shell<'a> {
    pub title: &'a str,
    pub me: &'a Viewer,
    /// The libraries the account sees, shared first.
    pub libraries: &'a [Library],
    pub here: Here<'a>,
    /// The search field's text.
    pub query: &'a str,
    /// This page's path and query: where the theme form comes back to
    /// without JavaScript.
    pub back: &'a str,
    /// The page's own stylesheets and scripts.
    pub head: Markup,
    /// Under the libraries in the sidebar: a list of its own (a library's
    /// collections).
    pub list: Option<Markup>,
    /// At the foot of the sidebar (the ingest card).
    pub side: Option<Markup>,
    pub main: Markup,
}

/// The account's initial, for its avatar.
fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

fn role_label(role: Role) -> &'static str {
    match role {
        Role::Admin => "Admin",
        Role::User => "User",
        Role::Guest => "Guest",
    }
}

/// The whole page.
pub fn page(s: Shell<'_>) -> Markup {
    let title = format!("{} · Koma-1", s.title);
    document(Doc {
        title: &title,
        theme: s.me.theme,
        follow: s.me.follow,
        head: html! {
            script type="module" src=(assets::shell_js_url()) {}
            script type="module" src=(assets::search_js_url()) {}
            (s.head)
        },
        body: html! {
            input type="checkbox" id="nav" class="nav-toggle" hidden;
            div class="shell" {
                (sidebar(&s))
                label for="nav" class="scrim" aria-hidden="true" {}
                div class="main" {
                    (top(&s))
                    main id="main" { (s.main) }
                }
            }
            (super::search::panel(s.libraries))
        },
    })
}

/// At the foot of the admin's sidebar: there is a newer Koma-1, until hidden.
fn update_card(s: &Shell<'_>) -> Option<Markup> {
    let u = s.me.update.as_ref().filter(|u| !u.hidden)?;
    Some(html! {
        div class="side-update" {
            (icon(Icon::Download))
            div class="grow" {
                b { "Update available" }
                span { "Version " (u.version) " of Koma-1" }
                div class="side-update-acts" {
                    a href="/updates" { "Update…" }
                    form method="post" action="/updates/hide" {
                        input type="hidden" name="version" value=(u.version);
                        input type="hidden" name="back" value=(s.back);
                        button type="submit" { "Hide" }
                    }
                }
            }
        }
    })
}

/// The icon and the name, linking to the library: the shell's and the pages'
/// before it.
pub(super) fn brand() -> Markup {
    html! { a class="brand" href="/" { (assets::mark()) "koma" span { "/" } "1" } }
}

fn sidebar(s: &Shell<'_>) -> Markup {
    let may_add = s.me.role != Role::Guest;
    html! {
        nav class="side" aria-label="Main" {
            (brand())
            div class="side-list" {
                // On a library's page, Library is where the account is too.
                a class="side-link" href="/" aria-current=[match s.here {
                    Here::Library => Some("page"),
                    Here::In(_) => Some("true"),
                    _ => None,
                }] {
                    (icon(Icon::Library)) "Library"
                }
                a class="side-link" href="/recent" aria-current=[(s.here == Here::Recent).then_some("page")] {
                    (icon(Icon::Clock)) "Recent"
                }
                a class="side-link" href=(collections_url(s)) aria-current=[(s.here == Here::Collections).then_some("page")] {
                    (icon(Icon::Layers)) "Collections"
                }
                @if may_add {
                    a class="side-link" href="/add" aria-current=[(s.here == Here::Ingest).then_some("page")] {
                        (icon(Icon::ArrowDownToLine)) "Ingest"
                    }
                }
            }
            @if !s.libraries.is_empty() {
                div class="side-list" {
                    p class="side-head" { "Libraries" }
                    @for l in s.libraries {
                        @let on = s.here == Here::In(&l.folder);
                        a class="side-lib" href=(l.url()) aria-current=[on.then_some("page")] {
                            span class="dot" style={ "--c:" (l.colour.1) } {}
                            span class="grow" { (l.name) }
                            span class="count" { (l.series) }
                        }
                    }
                }
            }
            @if let Some(list) = &s.list { (list) }
            @let update = update_card(s);
            @if s.side.is_some() || update.is_some() {
                div class="side-foot" {
                    @if let Some(update) = &update { (update) }
                    @if let Some(side) = &s.side { (side) }
                }
            }
        }
    }
}

/// The collections of the library open, else of every library.
fn collections_url(s: &Shell<'_>) -> String {
    match s.here {
        Here::In(folder) if !folder.is_empty() => format!(
            "/collections?l={}",
            crate::libraries::encode_path_part(folder)
        ),
        _ => "/collections".to_owned(),
    }
}

fn top(s: &Shell<'_>) -> Markup {
    if s.here == Here::Search {
        return html! {
            header class="top searching" {
                form class="search big" role="search" action="/search" {
                    (icon(Icon::Search))
                    input id="q" name="q" type="search" value=(s.query) autocomplete="off"
                        aria-label="Search all libraries" placeholder="Search titles, authors, tags"
                        autofocus[s.query.is_empty()];
                    @if !s.query.is_empty() {
                        a class="clear" href="/search" aria-label="Clear search" { (icon(Icon::X)) }
                    }
                }
                a class="cancel" href="/" data-cancel { "Cancel" }
                span class="grow" {}
                (account_menu(s))
            }
        };
    }
    html! {
        header class="top" {
            label for="nav" class="icon-btn nav-btn" aria-label="Menu" { (icon(Icon::Menu)) }
            span class="top-brand" { (brand()) }
            form class="search" role="search" action="/search" data-quick {
                (icon(Icon::Search))
                input id="q" name="q" type="search" value=(s.query) autocomplete="off"
                    aria-label="Search all libraries" placeholder="Search titles, authors, tags";
                kbd { "/" }
            }
            a class="icon-btn search-btn" href="/search" aria-label="Search" data-quick { (icon(Icon::Search)) }
            span class="grow" {}
            (account_menu(s))
        }
    }
}

fn account_menu(s: &Shell<'_>) -> Markup {
    let me = s.me;
    html! {
        button class="avatar" popovertarget="account" aria-label="Account menu" { (initial(&me.name)) }
        div id="account" class="menu" popover {
            div class="menu-who" {
                span class="avatar" aria-hidden="true" { (initial(&me.name)) }
                span class="grow" {
                    b { (me.name) }
                    span class="dim" { (role_label(me.role)) }
                }
            }
            hr;
            (theme_picker(me.theme, me.follow, s.back))
            hr;
            // The settings menu's own groups and entries, so the two
            // never disagree.
            @for (group, pages) in super::settings::groups(me.role) {
                span class="menu-group" { (group) }
                @for h in pages {
                    a class="menu-item" href=(h.url()) { (h.label()) }
                }
            }
            hr;
            form method="post" action="/signout" {
                button class="menu-item dim" type="submit" { "Sign out" }
            }
        }
    }
}

/// The theme picker: "Follow system" and the six themes as tiles, each a
/// small picture of the interface in that theme. A form that works without
/// JavaScript; the shell's script applies a choice at once and saves it in
/// the background.
pub fn theme_picker(current: Theme, follow: bool, back: &str) -> Markup {
    html! {
        form class="themes" method="post" action="/theme" data-themes {
            input type="hidden" name="back" value=(back);
            div class="themes-head" {
                b { "Theme" }
                label class="check" {
                    input type="checkbox" name="follow" value="1" checked[follow];
                    "Follow system"
                }
            }
            div class="themes-grid" {
                @for t in Theme::ALL {
                    button class="theme-tile" type="submit" name="theme" value=(t.name())
                        aria-pressed=(if t == current { "true" } else { "false" }) {
                        span class="theme-mini" data-theme=(t.name()) aria-hidden="true" {
                            span class="m-side" {}
                            span class="m-body" {
                                span class="m-bar" {}
                                span class="m-cards" { span {} span {} }
                                span class="m-accent" {}
                            }
                        }
                        span { (t.label()) }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::Library;

    fn viewer(role: Role) -> Viewer {
        Viewer {
            id: 1,
            name: "mirelle".into(),
            role,
            session: None,
            owners: Default::default(),
            theme: Theme::Moss,
            follow: true,
            update: None,
        }
    }

    fn render(me: &Viewer, here: Here<'_>, libraries: &[Library]) -> String {
        page(Shell {
            title: "Starfall",
            me,
            libraries,
            here,
            query: "lan\"tern",
            back: "/l/manga?page=2",
            head: html! {},
            list: None,
            side: None,
            main: html! { p { "Moonforge" } },
        })
        .into_string()
    }

    #[test]
    fn the_shell_has_the_libraries_and_marks_where_it_is() {
        let libs = [
            Library::from_folder("manga", 0, 214),
            Library::from_folder("comics", 1, 58),
        ];
        let me = viewer(Role::Admin);
        let p = render(&me, Here::In("comics"), &libs);
        assert!(p.contains("data-theme=\"moss\" data-follow"), "{p}");
        assert!(p.contains("<title>Starfall · Koma-1</title>"), "{p}");
        assert!(p.contains("href=\"/l/manga\"><span class=\"dot\""), "{p}");
        assert!(
            p.contains("href=\"/l/comics\" aria-current=\"page\""),
            "{p}"
        );
        assert!(p.contains("<span class=\"count\">214</span>"), "{p}");
        assert!(p.contains("value=\"lan&quot;tern\""), "{p}");
        assert!(p.contains("<p>Moonforge</p>"), "{p}");
        assert!(p.contains("href=\"/users\""), "{p}");
        assert!(p.contains("href=\"/add\""), "{p}");
    }

    #[test]
    fn a_guest_sees_no_ingest_and_no_admin() {
        let me = viewer(Role::Guest);
        let p = render(&me, Here::Library, &[]);
        assert!(!p.contains("href=\"/add\""), "{p}");
        assert!(!p.contains("href=\"/users\"") && !p.contains("href=\"/libraries\""));
        assert!(p.contains("href=\"/\" aria-current=\"page\""), "{p}");
        assert!(!p.contains("side-head"), "no libraries, no heading");
    }

    #[test]
    fn the_sidebar_tells_of_an_update_until_hidden() {
        let mut me = viewer(Role::Admin);
        assert!(!render(&me, Here::Recent, &[]).contains("Update available"));
        let mut told = |hidden| {
            me.update = Some(crate::update::Notice {
                version: "1.1.0".into(),
                hidden,
            });
            let p = render(&me, Here::Recent, &[]);
            let side = p.split("</nav>").next().unwrap().to_owned();
            side.contains("Update available") && side.contains("Version 1.1.0")
        };
        assert!(told(false));
        assert!(!told(true));
    }

    #[test]
    fn the_account_menu_lists_the_settings_pages() {
        for (role, has, hasnt) in [
            (
                Role::Admin,
                vec!["/libraries", "/users", "/jobs", "/trash", "/uploads"],
                vec![],
            ),
            (
                Role::User,
                vec!["/libraries", "/jobs", "/trash"],
                vec!["/users"],
            ),
            (
                Role::Guest,
                vec!["/account", "/appearance", "/reading"],
                vec!["/libraries", "/users"],
            ),
        ] {
            let me = viewer(role);
            let m = account_menu(&Shell {
                title: "Starfall",
                me: &me,
                libraries: &[],
                here: Here::Library,
                query: "",
                back: "/",
                head: html! {},
                list: None,
                side: None,
                main: html! {},
            })
            .into_string();
            for href in has {
                assert!(
                    m.contains(&format!("href=\"{href}\"")),
                    "{role:?} {href}: {m}"
                );
            }
            for href in hasnt {
                assert!(
                    !m.contains(&format!("href=\"{href}\"")),
                    "{role:?} {href}: {m}"
                );
            }
            assert!(!m.contains("Users and libraries"), "{m}");
        }
    }

    #[test]
    fn the_picker_marks_the_theme_and_comes_back() {
        let p = theme_picker(Theme::Paper, false, "/s/4").into_string();
        assert_eq!(p.matches("class=\"theme-tile\"").count(), 6);
        assert_eq!(p.matches("aria-pressed=\"true\"").count(), 1);
        assert!(p.contains("value=\"paper\" aria-pressed=\"true\""), "{p}");
        assert!(p.contains("name=\"back\" value=\"/s/4\""), "{p}");
        assert!(!p.contains("checked"), "{p}");
        assert!(
            theme_picker(Theme::Paper, true, "/")
                .into_string()
                .contains("checked")
        );
    }
}
