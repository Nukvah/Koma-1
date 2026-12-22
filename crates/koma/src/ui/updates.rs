//! `/updates`, the admin's: the newer Koma-1 there is, how to get it, and
//! whether it is looked for. In plain words: on Windows this is read by
//! people who have never set up a server.

use maud::{Markup, html};

use super::icons::{Icon, icon};
use super::settings::{Here, ago, head, notes};
use crate::update::{Now, RELEASES, Step, percent};

pub struct Page<'a> {
    pub current: &'a str,
    /// `--update-check` allows it.
    pub allowed: bool,
    /// Installed by the Windows installer, which can update it.
    pub installs: bool,
    pub now: &'a Now,
    pub done: Option<&'a str>,
}

pub fn page(p: &Page<'_>) -> Markup {
    let on = p.allowed && !p.now.off;
    html! {
        (head(Here::Updates, html! { "You have version " (p.current) ". Only you, the admin, see this page and the notes about updates." }, html! {}))
        (notes(p.done, None))
        @match &p.now.newer {
            Some((u, _)) => (newer(p, &u.version.to_string())),
            None => section class="st-card st-line" {
                div class="grow" {
                    h2 {
                        @if !on { "Not looking for updates" }
                        @else if p.now.looked.is_some() { "You have the newest version" }
                        @else { "Not looked yet" }
                    }
                    p class="dim small" {
                        @if let Some(why) = p.now.failed.as_ref().filter(|_| on) { "The last look came to nothing: " (why) "." }
                        @else if let Some(t) = p.now.looked { "Last looked: " (ago(t, crate::accounts::now())) "." }
                        @else if on { "Koma-1 looks a moment after it starts." }
                        @else { "Newer versions are on " a href=(RELEASES) rel="noreferrer" target="_blank" { "GitHub" } "." }
                    }
                }
                @if on {
                    form method="post" action="/updates/look" { button class="btn" type="submit" { "Look now" } }
                }
            }
        }
        section class="st-card st-line" {
            div class="grow" {
                h2 { "Look for updates" }
                p class="dim small" {
                    @if p.allowed {
                        "Once a day Koma-1 asks GitHub whether there is a newer version. GitHub sees this server's internet address, as with any visit; nothing about you or your library is sent. Nothing is installed by itself."
                    } @else {
                        "Turned off where Koma-1 is started (" code { "--update-check" } " or " code { "KOMA_UPDATE_CHECK" } ")."
                    }
                }
            }
            @if p.allowed {
                div class="st-seg" {
                    @for (name, label, pressed) in [("on", "Once a day", on), ("off", "Never", !on)] {
                        form method="post" action={ "/updates/" (name) } {
                            button type="submit" aria-pressed=(if pressed { "true" } else { "false" }) { (label) }
                        }
                    }
                }
            }
        }
    }
}

/// The newer version, and how to get it.
fn newer(p: &Page<'_>, version: &str) -> Markup {
    let news = html! {
        a href={ (RELEASES) "/tag/v" (version) } class="btn small" rel="noreferrer" target="_blank" { "What’s new" }
    };
    html! {
        section class="st-card st-update" data-update[p.installs] data-version=(p.current) data-step=(p.now.step.name()) {
            div class="st-card-head" { h2 { "Version " (version) " is out" } (news) }
            @if p.installs { (install(p.now)) } @else { (by_hand()) }
        }
    }
}

/// On Windows: a button, then what to do at the computer.
fn install(now: &Now) -> Markup {
    let button = |label: &str| {
        html! {
            form method="post" action="/updates/install" {
                button class="btn primary" type="submit" { (icon(Icon::Download)) (label) }
            }
        }
    };
    html! {
        @match &now.step {
            Step::None => {
                p { "Koma-1 downloads the update, then asks on the computer it runs on before it installs anything. Your books, accounts and reading places stay as they are." }
                (button("Update"))
            }
            Step::Downloading(_) => {
                @let percent = percent(now);
                p role="status" { "Downloading… " span data-percent { (percent) "%" } }
                span class="bar" style={ "--p:" (percent) } {}
            }
            Step::Ready => {
                p role="status" { b { "Now go to the computer Koma-1 runs on." } " A window there asks whether to install the update." }
                ol {
                    li { "Choose " b { "Yes" } "." }
                    li { "Windows asks whether to allow an app from an unknown publisher. That is Koma-1's installer, and Koma-1 has checked that it is genuine: choose " b { "Yes" } "." }
                }
                p class="dim small" { "No window? Open Koma-1 from the Start menu, or right-click its icon by the clock and choose “Install the update”. Koma-1 stops for about a minute, and this page goes on by itself." }
            }
            Step::Failed(why) => {
                div class="note danger" role="alert" { (icon(Icon::CircleAlert)) span class="grow" { "The update was not downloaded: " (why) ". Nothing has changed." } }
                (button("Try again"))
            }
        }
    }
}

/// Everywhere else: the admin gets it the way Koma-1 was set up.
fn by_hand() -> Markup {
    html! {
        p { "Get the new image and start Koma-1 again with it. Your library is in the data folder or volume and stays as it is; before a new version changes a database, it keeps a copy." }
        p { "With Docker Compose, in the folder with your " code { "compose.yaml" } ":" }
        pre { code { "docker compose pull\ndocker compose up -d" } }
        p { "With " code { "docker run" } ", get the image, remove the container, then start it with the command you used the first time:" }
        pre { code { "docker pull ghcr.io/nukvah/koma-1\ndocker rm -f koma" } }
        p class="dim small" { a href="https://nukvah.github.io/koma1/docs/maintenance/#upgrading" rel="noreferrer" target="_blank" { "More about upgrading" } }
    }
}
