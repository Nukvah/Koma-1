//! The pages before the library (docs/UI/signin): sign in, first start, a
//! sign-in link, and the pages that say no. Covers as a tilted mosaic on
//! the left, the form on the right; on a phone, a strip of covers on top.
//!
//! The covers are coloured tiles, not the library's: nothing in a library
//! shows before signing in. The forms keep the prototype's fields and the
//! passkey script's hooks (`assets/ui/account.js`).

use maud::{Markup, html};

use super::Theme;
use super::icons::{Icon, icon};
use super::page::{Doc, document};
use super::parts::{State, Tone, state};
use crate::accounts::{Account, Role};

/// The mosaic's tiles, from the design: two rows of colours, repeated.
const TILES: [&str; 18] = [
    "#2E4A62", "#8C3B2E", "#C99A3B", "#3E5C4A", "#5B4B7A", "#24566E", "#9A6A55", "#2A2F38",
    "#B5523B", "#6B7F8E", "#7A4A2A", "#4F7A78", "#355876", "#3A2F4F", "#1B2A38", "#8C3B2E",
    "#3E5C4A", "#C99A3B",
];

/// A page outside the library: the mosaic and `main`.
fn gate(title: &str, script: bool, main: Markup) -> String {
    let title = format!("{title} · Koma-1");
    document(Doc {
        title: &title,
        theme: Theme::default(),
        follow: false,
        head: html! {
            @if script {
                script defer src=(crate::ui::assets::account_js_url()) {}
            }
        },
        body: html! {
            div class="gate" {
                div class="mosaic" aria-hidden="true" {
                    @for _ in 0..3 {
                        @for c in TILES { span style={ "--c:" (c) } {} }
                    }
                }
                main class="gate-main" {
                    div class="gate-box" {
                        (super::shell::brand())
                        (main)
                    }
                }
            }
        },
    })
    .into_string()
}

fn heading(title: &str, lead: Markup) -> Markup {
    html! {
        div class="gate-head" {
            h1 { (title) }
            p { (lead) }
        }
    }
}

fn alert(error: Option<&str>) -> Markup {
    html! {
        @if let Some(e) = error { p class="alert" role="alert" { (e) } }
    }
}

/// `/signin`: a passkey first (shown only where the browser can), then a
/// name and a password.
pub fn signin(error: Option<&str>, name: &str, next: &str) -> String {
    gate(
        "Sign in",
        true,
        html! {
            (heading("Welcome back", html! { "Sign in to read." }))
            div id="pk" class="gate-pk" hidden {
                button class="btn light wide" type="button" id="pk-signin" {
                    (icon(Icon::KeyRound)) "Sign in with a passkey"
                }
                p id="pk-msg" class="alert" role="alert" hidden {}
                div class="or" { "or with a password" }
            }
            form class="gate-form" method="post" action="/signin" data-kept {
                label class="field" {
                    "Name"
                    input name="name" value=(name) autocomplete="username webauthn" required
                        autofocus autocapitalize="none" spellcheck="false";
                }
                label class="field" {
                    "Password"
                    input name="password" type="password" autocomplete="current-password" required;
                }
                (alert(error))
                input type="hidden" name="next" value=(next);
                input type="hidden" name="kept" value="";
                label class="check" {
                    input type="checkbox" name="keep" value="1" checked;
                    "Keep me signed in on this device"
                }
                button class="btn primary wide" type="submit" { "Sign in" }
            }
            p class="dim small" { "Forgot it? Ask the admin for a new sign-in link." }
        },
    )
}

/// `/setup`: the first account, the admin; its first library is next.
/// `code`: the setup code, if the address had it (Koma-1's icon on Windows
/// opens the page so): then it is not asked for.
pub fn setup(error: Option<&str>, name: &str, code: &str) -> String {
    gate(
        "First start",
        false,
        html! {
            ol class="steps" {
                li aria-current="step" { span { "1" } "The admin account" }
                li { span { "2" } "Your first library" }
            }
            (heading("First start", html! {
                @if code.is_empty() {
                    "Claim the admin account with the code the server printed when it started ("
                    code { "docker logs koma" } ")."
                } @else {
                    "Make your account. It is the admin: it can add people and libraries."
                }
            }))
            form class="gate-form" method="post" action="/setup" {
                @if code.is_empty() {
                    label class="field" {
                        "Code from the server’s log"
                        input name="code" autocomplete="one-time-code" required autocapitalize="characters"
                            spellcheck="false" placeholder="From the log";
                    }
                } @else {
                    input type="hidden" name="code" value=(code);
                }
                label class="field" {
                    "Your name"
                    input name="name" value=(name) autocomplete="username" required
                        autocapitalize="none" spellcheck="false" placeholder="e.g. mirelle";
                    small { "Lower-case letters, digits, . _ -; or your email: the name is what comes before its @." }
                }
                label class="field" {
                    "Password"
                    input name="password" type="password" autocomplete="new-password" minlength="10" required;
                    small { "At least 10 characters." }
                }
                label class="field" {
                    "Password again"
                    input name="again" type="password" autocomplete="new-password" required;
                }
                (alert(error))
                button class="btn primary wide" type="submit" { "Claim and continue" }
            }
            p class="dim small" {
                "Next: your first library, private by default, or shared with everyone you add. "
                "You can add a passkey after."
            }
        },
    )
}

/// `/libraries/new` before any library: the first start's second step
/// (`setup`), or, for one with no library to organise (each deleted), the
/// same form on its own. The kind follows the name as it is typed (the
/// passkey script's page code), until it is chosen.
pub fn first_library(role: Role, error: Option<&str>, setup: bool) -> String {
    gate(
        if setup {
            "First library"
        } else {
            "New library"
        },
        true,
        html! {
            @if setup {
                ol class="steps" {
                    li { span { (icon(Icon::Check)) } "The admin account" }
                    li aria-current="step" { span { "2" } "Your first library" }
                }
                (heading("Your first library", html! {
                    "A library is a shelf of its own: manga, comics, books or cosplay. You can make more later."
                }))
            } @else {
                (heading("Make a library first", html! {
                    "Files go into a library, and there is none you can add to. A library is a shelf of its own: manga, comics, books or cosplay."
                }))
            }
            form class="gate-form" method="post" action="/libraries/new" {
                label class="field" {
                    "Name"
                    input name="name" maxlength="64" required placeholder="Manga" autofocus;
                }
                label class="field" {
                    "Type"
                    select name="kind" data-kind {
                        option value="" selected { "From its name" }
                        @for k in crate::libraries::Kind::ALL { option { (k.as_str()) } }
                    }
                    small { "How file names are read, and the reading direction: right to left for manga. Books keep their own names." }
                }
                @if role == Role::Admin {
                    label class="check" {
                        input type="checkbox" name="shared" value="1";
                        "Shared with every account you add"
                    }
                    p class="dim small" { "Unticked, it is yours alone: no one else sees it." }
                } @else {
                    p class="dim small" { "It is yours alone: no one else sees it, the admin included." }
                }
                input type="hidden" name="first" value="1";
                (alert(error))
                button class="btn primary wide" type="submit" { "Make the library" }
            }
        },
    )
}

fn role_line(role: Role) -> &'static str {
    match role {
        Role::Guest => "Guest · reads and downloads the shared libraries",
        Role::User => "User · reads the shared libraries and keeps their own",
        Role::Admin => "Admin · the shared libraries and the accounts",
    }
}

/// `/join/<token>`: a sign-in link, for a new account or a lost password.
pub fn join(account: &Account, error: Option<&str>) -> String {
    let new = account.password.is_none();
    let initial: String = account
        .name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    gate(
        if new {
            "Welcome"
        } else {
            "Choose a new password"
        },
        false,
        html! {
            @if new {
                (heading(&format!("Hi {}", account.name), html! {
                    "The admin made you an account. This link works once: choose a password to sign in."
                }))
            } @else {
                (heading(&format!("Choose a new password, {}", account.name), html! {
                    "This link works once: it then stops working, and so does your old password."
                }))
            }
            div class="who" {
                span class="avatar" aria-hidden="true" { (initial) }
                span class="grow" {
                    b { (account.name) }
                    span class="dim" { (role_line(account.role)) }
                }
            }
            form class="gate-form" method="post" {
                input type="hidden" name="name" value=(account.name) autocomplete="username";
                label class="field" {
                    "Password"
                    input name="password" type="password" autocomplete="new-password" minlength="10"
                        required autofocus;
                    small { "At least 10 characters." }
                }
                label class="field" {
                    "Again"
                    input name="again" type="password" autocomplete="new-password" required;
                }
                (alert(error))
                button class="btn primary wide" type="submit" { "Start reading" }
            }
            p class="dim small" { "You can add a passkey afterwards, in your account." }
        },
    )
}

/// A sign-in link that no longer works.
pub fn dead_link() -> String {
    gate(
        "Sign-in link",
        false,
        state(State {
            tone: Tone::Retry,
            place: "Sign-in link",
            icon: Icon::KeyRound,
            title: "This link no longer works",
            text: html! { "Each sign-in link works once, for 24 hours. Ask the admin for a new one." },
            next: html! { a class="btn" href="/signin" { "Sign in" } },
        }),
    )
}

/// A page that went wrong (not found, not ready, failed): what happened,
/// and the way back home.
pub fn problem(title: &str, text: &str, sign: Icon, tone: Tone) -> String {
    gate(
        title,
        false,
        state(State {
            tone,
            place: title,
            icon: sign,
            title,
            text: html! { (text) },
            next: html! { a class="btn" href="/" { (icon(Icon::ArrowLeft)) "Back to the library" } },
        }),
    )
}

/// A refusal (403): what was asked, and why not.
pub fn refusal(why: &str) -> String {
    gate(
        "Not allowed",
        false,
        state(State {
            tone: Tone::Wrong,
            place: "Not allowed",
            icon: Icon::Lock,
            title: "Not allowed",
            text: html! { (why) },
            next: html! { a class="btn" href="/" { (icon(Icon::ArrowLeft)) "Back to the library" } },
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(password: Option<&str>, role: Role) -> Account {
        Account {
            id: 2,
            name: "bram".into(),
            role,
            password: password.map(Into::into),
            created: 0,
            seen: None,
            theme: Theme::default(),
            follow: false,
        }
    }

    #[test]
    fn sign_in_keeps_the_fields_and_the_passkey_hooks() {
        let p = signin(
            Some("That name and password don't match."),
            "mir<elle",
            "/s/4",
        );
        for hook in [
            "id=\"pk\"",
            "id=\"pk-signin\"",
            "id=\"pk-msg\"",
            "data-kept",
            "name=\"kept\"",
            "name=\"keep\" value=\"1\" checked",
            "name=\"next\" value=\"/s/4\"",
            "value=\"mir&lt;elle\"",
            "role=\"alert\">That name and password don",
        ] {
            assert!(p.contains(hook), "{hook}: {p}");
        }
        assert!(p.contains(crate::ui::assets::account_js_url()));
        assert!(!signin(None, "", "/").contains("role=\"alert\">T"));
    }

    #[test]
    fn setup_is_step_one_of_two() {
        let p = setup(None, "", "");
        assert!(
            p.contains("<li aria-current=\"step\"><span>1</span>The admin account</li>"),
            "{p}"
        );
        for field in [
            "name=\"code\"",
            "name=\"name\"",
            "name=\"password\"",
            "name=\"again\"",
        ] {
            assert!(p.contains(field), "{field}");
        }
    }

    #[test]
    fn setup_does_not_ask_for_a_code_it_was_given() {
        let p = setup(None, "", "ABCD-\"EFG");
        assert!(
            p.contains("<input type=\"hidden\" name=\"code\" value=\"ABCD-&quot;EFG\">"),
            "{p}"
        );
        assert!(!p.contains("docker"), "{p}");
    }

    #[test]
    fn the_first_library_is_step_two() {
        let p = first_library(Role::Admin, Some("A library needs a name."), true);
        assert!(
            p.contains("<li aria-current=\"step\"><span>2</span>Your first library</li>"),
            "{p}"
        );
        assert!(p.contains("action=\"/libraries/new\""), "{p}");
        assert!(p.contains("name=\"first\" value=\"1\""), "{p}");
        assert!(p.contains("name=\"kind\" data-kind"), "{p}");
        assert!(p.contains("name=\"shared\""), "{p}");
        assert!(p.contains("A library needs a name."), "{p}");
        assert!(!first_library(Role::User, None, true).contains("name=\"shared\""));
    }

    #[test]
    fn a_link_greets_a_new_account_or_resets_a_password() {
        let p = join(&account(None, Role::Guest), None);
        assert!(p.contains("<h1>Hi bram</h1>"), "{p}");
        assert!(
            p.contains("Guest · reads and downloads the shared libraries"),
            "{p}"
        );
        let p = join(
            &account(Some("x"), Role::User),
            Some("Those two passwords differ."),
        );
        assert!(p.contains("<h1>Choose a new password, bram</h1>"), "{p}");
        assert!(p.contains("Those two passwords differ."), "{p}");
    }

    #[test]
    fn no_pages_say_why() {
        assert!(dead_link().contains("This link no longer works"));
        let p = refusal("Only the admin <adds> accounts.");
        assert!(p.contains("<section class=\"state danger\">"), "{p}");
        assert!(p.contains("Only the admin &lt;adds&gt; accounts."), "{p}");
    }
}
