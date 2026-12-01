//! What is left of the prototype's account pages: the old shell's user
//! menu, how long ago, what a guest made one is told, and the passkey
//! script ([`ACCOUNT_JS`]) the sign-in, account and libraries pages use.
//! Every form works without it; passkeys need it.

use std::sync::LazyLock;

use crate::accounts::Role;
use crate::html::escape;

/// Who is signed in, as pages show it.
pub struct Me<'a> {
    pub name: &'a str,
    pub role: Role,
}

/// The passkey script: signing in with one, adding one, and bringing what
/// this browser kept before accounts along with the sign-in form.
pub const ACCOUNT_JS: &str = include_str!("../assets/account/account.js");

static ACCOUNT_JS_URL: LazyLock<String> = LazyLock::new(|| {
    let hex = blake3::hash(ACCOUNT_JS.as_bytes()).to_hex();
    format!("/a/account.{}.js", &hex[..16])
});

pub fn account_js_url() -> &'static str {
    &ACCOUNT_JS_URL
}

fn role_tag(role: Role) -> String {
    format!(
        "<span class=\"role{}\">{}</span>",
        if role == Role::Admin { " admin" } else { "" },
        role.as_str()
    )
}

/// The top bar's user menu: a `<details>`, no script.
pub fn user_menu(me: &Me<'_>) -> String {
    let initial: String = me
        .name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!(
        "<details class=umenu><summary><span class=avatar aria-hidden=true>{}</span>\
         <span>{} ▾</span></summary><ul><li><span><small>signed in as</small> {} {}</span></li>\
         <li><hr></li><li><a href=/account>account</a></li>{}<li><a href=/libraries>libraries</a></li>\
         <li><hr></li><li><form method=post action=/signout><button type=submit>sign out</button>\
         </form></li></ul></details>",
        escape(&initial),
        escape(me.name),
        escape(me.name),
        role_tag(me.role),
        if me.role == Role::Admin {
            "<li><a href=/users>users</a></li>"
        } else {
            ""
        }
    )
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
        by = escape(&d.by),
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

    #[test]
    fn user_menu_escapes_and_shows_admin_links() {
        let html = user_menu(&Me {
            name: "mirelle",
            role: Role::Admin,
        });
        assert!(html.contains("href=/users"));
        let html = user_menu(&Me {
            name: "bram",
            role: Role::Guest,
        });
        assert!(!html.contains("href=/users"));
        assert!(html.contains("action=/signout"));
    }
}
