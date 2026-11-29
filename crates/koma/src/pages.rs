//! Account pages (docs/prototype/design: signin, setup, join, account, users,
//! settings): server-rendered like the library, in the same shell, with
//! one small script for passkeys ([`ACCOUNT_JS`]). Every form works without
//! it; passkeys need it.

use std::fmt::Write;
use std::sync::LazyLock;

use crate::accounts::{Account, Passkey, Role, Session};
use crate::html::{Here, css_url, escape, shell};
use crate::libraries::{COLOURS, Direction, Kind, Library, WIDTH_CHOICES};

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
         <li><hr></li><li><a href=/account>account</a></li>{}<li><a href=/settings>libraries</a></li>\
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

/// A page outside the shell: the brand and one box in the middle.
fn gate(title: &str, body: &str, script: bool) -> String {
    format!(
        "<!doctype html>\n<html lang=en><head><meta charset=utf-8>\
         <meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <title>{} · Koma-1</title><link rel=stylesheet href=\"{}\">{}</head><body>\
         <header class=top><a class=brand href=/>KOMA-1</a></header><main class=gate>{body}</main>\
         </body></html>\n",
        escape(title),
        css_url(),
        if script {
            format!("<script defer src=\"{}\"></script>", account_js_url())
        } else {
            String::new()
        }
    )
}

fn error_note(error: Option<&str>) -> String {
    error.map_or_else(String::new, |e| {
        format!("<p class=\"note err\" role=alert>{}</p>", escape(e))
    })
}

/// `/signin`.
pub fn signin(error: Option<&str>, name: &str, next: &str) -> String {
    let body = format!(
        "<form class=\"box form\" method=post action=/signin data-kept><strong>Sign in</strong>{}\
         <label>name or email<input name=name value=\"{}\" autocomplete=\"username webauthn\" required autofocus \
         autocapitalize=none></label>\
         <label>password<input name=password type=password autocomplete=current-password required></label>\
         <input type=hidden name=next value=\"{}\"><input type=hidden name=kept value=\"\">\
         <div class=row><button class=\"btn primary\" type=submit>sign in</button>\
         <label class=check><input type=checkbox name=keep value=1 checked> keep me signed in on this device</label></div>\
         <div id=pk hidden><p class=or>or</p><button class=btn type=button id=pk-signin>sign in with a passkey</button></div>\
         <p id=pk-msg class=\"note err\" hidden></p>\
         <small>Forgot your password? Ask the admin for a new sign-in link.</small></form>",
        error_note(error),
        escape(name),
        escape(next)
    );
    gate("Sign in", &body, true)
}

/// `/setup`: the first account.
pub fn setup(error: Option<&str>, name: &str) -> String {
    let body = format!(
        "<form class=\"box form\" method=post action=/setup><span class=label>first start · 1 of 2</span>\
         <strong>Create the admin account</strong>{}\
         <p class=hint>No account exists yet. The first one is the admin: it adds and removes the \
         others and keeps the shared libraries. Next, its first library.</p>\
         <label>setup code<input name=code autocomplete=one-time-code required autocapitalize=characters>\
         <small>Printed in the log when <code>koma serve</code> starts (<code>docker logs koma</code>), \
         so only whoever runs the server can claim it.</small></label>\
         <label>name or email<input name=name value=\"{}\" autocomplete=username required autocapitalize=none>\
         <small>Lower-case letters, digits, . _ -; or your email: the name is what comes before its @.</small></label>\
         <label>password<input name=password type=password autocomplete=new-password minlength=10 required>\
         <small>At least 10 characters.</small></label>\
         <label>password again<input name=again type=password autocomplete=new-password required></label>\
         <button class=\"btn primary\" type=submit>create and sign in</button></form>",
        error_note(error),
        escape(name)
    );
    gate("First start", &body, false)
}

/// `/join/<token>`: a sign-in link.
pub fn join(account: &Account, error: Option<&str>) -> String {
    let what = match account.role {
        Role::Guest => "a <b>guest</b>: you can read and download the shared libraries",
        Role::User => "a <b>user</b>: you can read the shared libraries and keep your own",
        Role::Admin => "the <b>admin</b>",
    };
    let (title, lead) = if account.password.is_some() {
        (
            "Choose a new password",
            "Choose a new password to sign in; this link then stops working.".to_owned(),
        )
    } else {
        (
            "Welcome",
            format!(
                "Your account is {what}. Choose a password to finish; this link then stops working."
            ),
        )
    };
    let body = format!(
        "<form class=\"box form\" method=post><span class=label>sign-in link</span>\
         <strong>{title}, {}</strong>{}<p class=hint>{lead}</p>\
         <input type=hidden name=name value=\"{}\" autocomplete=username>\
         <label>password<input name=password type=password autocomplete=new-password minlength=10 required>\
         <small>At least 10 characters.</small></label>\
         <label>password again<input name=again type=password autocomplete=new-password required></label>\
         <button class=\"btn primary\" type=submit>set password and sign in</button>\
         <small>You can add a passkey afterwards, in your account.</small></form>",
        escape(&account.name),
        error_note(error),
        escape(&account.name),
    );
    gate(title, &body, false)
}

pub fn dead_link() -> String {
    gate(
        "Sign-in link",
        "<div class=\"box form\"><span class=label>link</span><strong>This sign-in link no longer works</strong>\
         <p class=hint>Each link works once, for 24 hours. Ask the admin for a new one.</p>\
         <a class=btn href=/signin>sign in</a></div>",
        false,
    )
}

/// A refusal (403): what was asked, and why not.
pub fn refusal(text: &str) -> String {
    gate(
        "Not allowed",
        &format!(
            "<div class=\"box form\"><span class=label>403</span><strong>Not allowed</strong>\
             <p class=hint>{}</p><a class=btn href=/>back to the library</a></div>",
            escape(text)
        ),
        false,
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

fn settings_tabs(m: &mut String, current: &str, me: &Me<'_>) {
    let _ = write!(
        m,
        "<div class=toolbar><h1>settings · <b>{current}</b></h1><nav class=seg aria-label=Settings>"
    );
    for (name, href) in [
        ("libraries", "/settings"),
        ("users", "/users"),
        ("account", "/account"),
        ("takeout", "/takeout"),
    ] {
        if name == "users" && me.role != Role::Admin {
            continue;
        }
        let _ = write!(
            m,
            "<a href={href}{}>{name}</a>",
            if name == current {
                " aria-current=page"
            } else {
                ""
            }
        );
    }
    m.push_str("</nav></div>");
}

fn here<'a>(me: &'a Me<'a>) -> Here<'a> {
    Here {
        library: None,
        collections: &[],
        collection: None,
        go: "settings",
        query: "",
        scroll: false,
        me,
    }
}

/// What `/account` shows.
pub struct AccountView<'a> {
    pub account: &'a Account,
    pub sessions: &'a [Session],
    /// This request's session.
    pub current: Option<[u8; 32]>,
    pub passkeys: &'a [Passkey],
    /// Books with a reading position kept, and series with reader settings.
    pub positions: i64,
    pub series_settings: i64,
    /// Libraries and series in the account's own folder.
    pub own: (usize, i64),
    pub note: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// `/account`.
pub fn account(me: &Me<'_>, libraries: &[Library], v: &AccountView<'_>) -> String {
    let now = crate::accounts::now();
    let mut m = String::new();
    settings_tabs(&mut m, "account", me);
    if let Some(n) = v.note {
        let _ = write!(m, "<p class=note role=status>{}</p>", escape(n));
    }
    m.push_str(&error_note(v.error));
    let a = v.account;
    let _ = write!(
        m,
        "<div class=pair><section class=box><h2>you</h2><div class=status><p><b>{}</b> {}</p>\
         <p>Your folder: <code>/library/~{}</code>, {} {}, {} series. Only you see it; nobody else, \
         the admin included.</p><p>Reading positions: {} books. Reader settings: {} series. They follow \
         you to every device you sign in on.</p></div></section>",
        escape(&a.name),
        role_tag(a.role),
        escape(&a.name),
        v.own.0,
        if v.own.0 == 1 { "library" } else { "libraries" },
        v.own.1,
        v.positions,
        v.series_settings
    );
    if a.password.is_some() {
        let _ = write!(
            m,
            "<form class=\"box form\" method=post action=/account/password><h2>password</h2>\
             <input type=hidden name=name autocomplete=username value=\"{}\">\
             <label>current password<input name=current type=password autocomplete=current-password required></label>\
             <label>new password<input name=password type=password autocomplete=new-password minlength=10 required></label>\
             <label>new password again<input name=again type=password autocomplete=new-password required></label>\
             <div class=row><button class=btn type=submit>change password</button>\
             <small>Signs out your other devices.</small></div></form></div>",
            escape(&a.name)
        );
    } else {
        m.push_str(
            "<section class=box><h2>password</h2><p class=hint>You sign in through the proxy, \
             or with a passkey; this account has no password.</p></section></div>",
        );
    }
    m.push_str("<section class=box><h2>passkeys</h2>");
    if v.passkeys.is_empty() {
        m.push_str("<p class=hint>None yet.</p>");
    } else {
        m.push_str(
            "<table class=tbl><thead><tr><th scope=col>name<th scope=col class=opt>added\
             <th scope=col>last used<th scope=col class=r><span class=hint>actions</span></thead><tbody>",
        );
        for p in v.passkeys {
            let id = crate::b64::encode(&p.id);
            let _ = write!(
                m,
                "<tr><td>{}<td class=opt>{}<td>{}<td><form method=post action=/account/passkey class=acts>\
                 <input type=hidden name=id value=\"{id}\"><input name=name aria-label=\"new name\" \
                 value=\"{}\" size=10><button type=submit name=do value=rename>rename</button>\
                 <button type=submit name=do value=remove>remove</button></form>",
                escape(&p.name),
                crate::html::date(p.added),
                p.used.map_or_else(|| "never".to_owned(), |t| ago(t, now)),
                escape(&p.name)
            );
        }
        m.push_str("</tbody></table>");
    }
    m.push_str(
        "<div class=\"row form\"><button class=btn type=button id=pk-add hidden>add a passkey</button>\
         <small>Uses this device's screen lock or a security key. Needs the site on HTTPS \
         (or localhost).</small></div><p id=pk-msg class=\"note err\" hidden></p></section>",
    );
    m.push_str(
        "<section class=box><h2>signed in</h2><table class=tbl><thead><tr><th scope=col>device\
         <th scope=col class=opt>from<th scope=col>last seen<th scope=col class=r>\
         <span class=hint>actions</span></thead><tbody>",
    );
    for s in v.sessions {
        let this = v.current == Some(s.hash);
        let _ = write!(
            m,
            "<tr><td>{}{}<td class=opt>{}<td>{}<td>",
            escape(&s.agent),
            if this {
                " <span class=pending>· this one</span>"
            } else {
                ""
            },
            escape(&s.addr),
            ago(s.seen, now)
        );
        if !this {
            let _ = write!(
                m,
                "<form method=post action=/account/signout class=acts><input type=hidden name=s value={}>\
                 <button type=submit>sign out</button></form>",
                &blake3::Hash::from(s.hash).to_hex()[..16]
            );
        }
    }
    m.push_str(
        "</tbody></table><form method=post action=/account/signout><input type=hidden name=s value=others>\
         <button class=btn type=submit>sign out everywhere else</button></form>\
         <small class=hint>A device not seen for 90 days is signed out by itself; without “keep me \
         signed in”, when the browser closes or after a day unused.</small></section>",
    );
    let mut page = shell("Account", libraries, &here(me), &m);
    // The passkey script, only here and on the sign-in page.
    page = page.replacen(
        "</head>",
        &format!(
            "<script defer src=\"{}\"></script></head>",
            account_js_url()
        ),
        1,
    );
    page
}

/// One row of `/users`.
pub struct UserRow {
    pub account: Account,
    pub passkeys: usize,
    pub link: bool,
    pub series: i64,
}

/// What the admin is asked to confirm on `/users`: a change that sends an
/// account's private libraries to the trash. How many and how big, never
/// what is in them.
pub enum Ask {
    /// Making a user a guest.
    Guest {
        name: String,
        libraries: usize,
        series: usize,
        size: u64,
        /// The trash's keep time; 0: until emptied.
        days: i64,
    },
    /// Removing an account.
    Remove {
        name: String,
        libraries: usize,
        series: usize,
        size: u64,
        days: i64,
    },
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

/// "for 30 days" or "until the trash is emptied".
fn kept_for(days: i64) -> String {
    match days {
        0 => "until the trash is emptied".to_owned(),
        1 => "for a day".to_owned(),
        d => format!("for {d} days"),
    }
}

fn ask_box(m: &mut String, ask: &Ask) {
    let (title, what, after, action, button, hidden) = match ask {
        Ask::Guest {
            name,
            libraries,
            series,
            size,
            days,
        } => (
            format!("Make {} a guest?", escape(name)),
            format!(
                "{} keeps {}. A guest keeps none: they go to the trash {}, where nobody sees them, \
                 you included.",
                escape(name),
                how_much(*libraries, *series, *size),
                kept_for(*days)
            ),
            format!(
                "{} is told the next time they sign in. Make them a user again before then and the \
                 libraries come back.",
                escape(name)
            ),
            "/users/role",
            format!("make {} a guest", escape(name)),
            "<input type=hidden name=role value=guest>".to_owned(),
        ),
        Ask::Remove {
            name,
            libraries,
            series,
            size,
            days,
        } => (
            format!("Remove {}?", escape(name)),
            format!(
                "{} keeps {}. They go to the trash {}, where nobody sees them, you included, and \
                 are then erased.",
                escape(name),
                how_much(*libraries, *series, *size),
                kept_for(*days)
            ),
            format!(
                "The account is removed at once: it can no longer sign in. To keep them, {} can \
                 take them out first (settings, takeout), before you remove it.",
                escape(name)
            ),
            "/users/remove",
            format!("remove {}", escape(name)),
            String::new(),
        ),
    };
    let name = match ask {
        Ask::Guest { name, .. } | Ask::Remove { name, .. } => escape(name),
    };
    let _ = write!(
        m,
        "<section class=box role=alert><h2>{title}</h2><p class=\"note err\">{what}</p><p>{after}</p>\
         <form method=post action={action} class=row><input type=hidden name=name value=\"{name}\">{hidden}\
         <input type=hidden name=confirm value=yes>\
         <button class=\"btn danger\" type=submit>{button}</button> <a class=btn href=/users>cancel</a></form></section>"
    );
}

/// `/users` (the admin's). `ask`: a change to confirm first.
pub fn users(
    me: &Me<'_>,
    libraries: &[Library],
    rows: &[UserRow],
    made: Option<(&str, &str)>,
    error: Option<&str>,
    proxy: &crate::auth::Config,
    ask: Option<&Ask>,
) -> String {
    let now = crate::accounts::now();
    let mut m = String::new();
    settings_tabs(&mut m, "users", me);
    if let Some(ask) = ask {
        ask_box(&mut m, ask);
    }
    if let Some((name, url)) = made {
        let _ = write!(
            m,
            "<p class=note role=status>A sign-in link for <b>{}</b>. Give it to them; it works once, \
             for 24 hours, and lets them choose a password:<br><code>{}</code></p>",
            escape(name),
            escape(url)
        );
    }
    m.push_str(&error_note(error));
    m.push_str(
        "<div class=scroll><table class=tbl><thead><tr><th scope=col>name<th scope=col>role\
         <th scope=col class=opt>own folder<th scope=col class=opt>signs in with\
         <th scope=col class=opt>last seen<th scope=col class=r><span class=hint>actions</span></thead><tbody>",
    );
    for r in rows {
        let a = &r.account;
        let name = escape(&a.name);
        let role = if a.role == Role::Admin {
            role_tag(a.role)
        } else {
            let mut sel = format!(
                "<form method=post action=/users/role class=row><input type=hidden name=name value=\"{name}\">\
                 <select name=role aria-label=\"role of {name}\">"
            );
            for role in [Role::Guest, Role::User] {
                let _ = write!(
                    sel,
                    "<option{}>{}</option>",
                    if role == a.role { " selected" } else { "" },
                    role.as_str()
                );
            }
            sel.push_str("</select><button type=submit class=hint>set</button></form>");
            sel
        };
        let mut with = Vec::new();
        if a.password.is_some() {
            with.push("password".to_owned());
        }
        if r.passkeys > 0 {
            with.push(format!(
                "{} passkey{}",
                r.passkeys,
                if r.passkeys == 1 { "" } else { "s" }
            ));
        }
        let with = if !with.is_empty() {
            with.join(", ")
        } else if r.link {
            "<span class=pending>link not used yet</span>".to_owned()
        } else if proxy.header.is_some() {
            format!(
                "proxy ({})",
                escape(proxy.header.as_deref().unwrap_or_default())
            )
        } else {
            "nothing yet".to_owned()
        };
        let _ = write!(
            m,
            "<tr><td>{name}<td>{role}<td class=opt>~{name} · {}<td class=opt>{with}<td class=opt>{}<td>",
            if r.series == 0 {
                "none yet".to_owned()
            } else {
                format!("{} series", r.series)
            },
            a.seen.map_or_else(|| "never".to_owned(), |t| ago(t, now))
        );
        if a.role != Role::Admin {
            let _ = write!(
                m,
                "<form method=post class=acts><input type=hidden name=name value=\"{name}\">\
                 <button type=submit formaction=/users/link>new sign-in link</button>\
                 <button type=submit formaction=/users/remove>remove</button></form>"
            );
        }
    }
    m.push_str("</tbody></table></div><div class=pair>");
    m.push_str(
        "<form class=\"box form\" method=post action=/users/add><h2>add an account</h2>\
         <label>name or email<input name=name required autocapitalize=none>\
         <small>Lower-case letters, digits, . _ -; or an email: the name is what comes before its @.</small></label>\
         <p class=hint>It starts as a guest; make it a user in the table to let it keep libraries.</p>\
         <button class=\"btn primary\" type=submit>add and make a sign-in link</button></form>",
    );
    let others: Vec<&UserRow> = rows
        .iter()
        .filter(|r| r.account.role != Role::Admin)
        .collect();
    if !others.is_empty() {
        m.push_str(
            "<form class=\"box form\" method=post action=/users/handover><h2>hand over the admin role</h2>\
             <p class=hint>There is one admin. The account you choose, a guest too, becomes it, \
             and you become a user.</p>\
             <label>new admin<select name=to>",
        );
        for r in others {
            let _ = write!(m, "<option>{}</option>", escape(&r.account.name));
        }
        m.push_str(
            "</select></label><label>your password<input name=password type=password \
             autocomplete=current-password required></label>\
             <button class=\"btn danger\" type=submit>hand over</button></form>",
        );
    }
    m.push_str("</div><section class=box><h2>roles</h2><div class=status>\
        <p><span class=role>guest</span> reads and downloads the shared libraries, keeps its own \
        progress and reader settings. Every new account starts as one.</p>\
        <p><span class=role>user</span> also keeps private libraries of its own and does anything in \
        them: uploads, moves, trash, details, renames.</p>\
        <p><span class=\"role admin\">admin</span> keeps the shared libraries (uploads, organising, \
        settings) and the accounts: adds and removes them, makes guests users and users guests.</p>\
        <p>A private library is in the account's folder, <code>~name</code> in the library, and is \
        seen by that account alone. Making a user a guest, or removing an account, sends its private \
        libraries to the trash for the keep time, where nobody sees them; you are told how many and \
        how big first. A guest made a user again in time has them back.</p>");
    match (&proxy.header, proxy.proxies.is_empty()) {
        (Some(h), false) => {
            let _ = write!(
                m,
                "<p>Sign-in through a proxy: <b>on</b>, header <code>{}</code>, believed only from the \
                 proxy's addresses (<code>--trust-header</code>, <code>--trust-proxy</code>). A name \
                 the proxy sends that has no account gets one, as a guest.</p>",
                escape(h)
            );
        }
        _ => m.push_str(
            "<p>Sign-in through a proxy: off (<code>--trust-header</code> and \
             <code>--trust-proxy</code> turn it on).</p>",
        ),
    }
    m.push_str("</div></section>");
    shell("Users", libraries, &here(me), &m)
}

/// `/settings`: the libraries the account sees, editable where it may
/// (`editable`): the admin the shared ones, each account its own.
pub fn settings(
    me: &Me<'_>,
    libraries: &[Library],
    editable: &dyn Fn(&Library) -> bool,
    queued: &[String],
    error: Option<&str>,
) -> String {
    let mut m = String::new();
    settings_tabs(&mut m, "libraries", me);
    for folder in queued {
        let name = libraries
            .iter()
            .find(|l| &l.folder == folder)
            .map_or(folder.as_str(), |l| l.name.as_str());
        let _ = write!(
            m,
            "<p class=note role=status><b>{}</b>: changed. <span class=pending>Queued</span>; the \
             worker applies it within a minute, then every page shows it.</p>",
            escape(name)
        );
    }
    m.push_str(&error_note(error));
    let (shared, own): (Vec<&Library>, Vec<&Library>) =
        libraries.iter().partition(|l| l.owner().is_none());
    for (i, list) in [shared, own].into_iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        if i == 1 {
            m.push_str("<h2 class=section-h>only yours</h2>");
        }
        m.push_str(
            "<div class=scroll><table class=tbl><thead><tr><th scope=col>library<th scope=col class=opt>folder\
             <th scope=col>type<th scope=col class=opt>direction<th scope=col class=opt>colour\
             <th scope=col class=opt>page copies\
             <th scope=col class=r>series<th scope=col class=r><span class=hint>actions</span></thead><tbody>",
        );
        for l in list {
            library_row(&mut m, l, editable(l), queued.contains(&l.folder));
        }
        m.push_str("</tbody></table></div>");
    }
    if me.role >= Role::User {
        m.push_str(&new_library_form(me, false, None));
    }
    m.push_str(
        "<h2 class=section-h>how libraries work</h2><div class=status>\
         <p>A library is shared, seen by every account and kept by the admin, or private, seen by its \
         owner alone. Books come into one by upload, or, for the admin, by an import. An empty library \
         can be removed.</p><p>The libraries found in /library at the very first start were named after \
         their folders: name capitalised; type comics if it says “comic”, cosplay if it says “cosplay”, \
         else manga; direction right to left for manga, left to right otherwise; colour the next in a \
         fixed list. A book's own metadata still wins over the direction.</p><p>Page copies: the widths of the \
         smaller copies the worker keeps of every large page, for the reader. Fewer take less disk; \
         the reader then loads the next larger copy, or the page itself. A change is made in the \
         background: copies no longer wanted are removed, new ones made from the pages.</p><p>Changes are kept in the catalogue: \
         no file is renamed. <code>koma serve</code> queues them and the worker writes them, so the \
         worker stays the catalogue's only writer.</p></div>",
    );
    let page = shell("Settings", libraries, &here(me), &m);
    // The new library's type follows its name (the account script).
    if me.role >= Role::User {
        return page.replacen(
            "</head>",
            &format!(
                "<script defer src=\"{}\"></script></head>",
                account_js_url()
            ),
            1,
        );
    }
    page
}

/// A library's variant widths as the settings show them.
fn widths_label(widths: u8) -> &'static str {
    WIDTH_CHOICES
        .iter()
        .find(|c| c.0 == widths)
        .map_or("custom", |c| c.1)
}

fn library_row(m: &mut String, l: &Library, editable: bool, queued: bool) {
    let folder = if l.folder.is_empty() {
        "/library".to_owned()
    } else {
        format!("/library/{}", l.folder)
    };
    if !editable {
        let _ = write!(
            m,
            "<tr><td><a href=\"{}\">{}</a><td class=opt>{}<td>{}<td class=opt>{}\
             <td class=opt><span class=swatch style=\"--c:{}\"></span> {}<td class=opt>{}<td class=r>{}<td>",
            l.url(),
            escape(&l.name),
            escape(&folder),
            l.kind.as_str(),
            l.direction.as_str(),
            l.colour.1,
            l.colour.0,
            widths_label(l.widths),
            l.series
        );
        return;
    }
    let form = format!(
        "f-{}",
        blake3::hash(l.folder.as_bytes())
            .to_hex()
            .get(..8)
            .unwrap_or_default()
    );
    let label = escape(&l.name);
    let _ = write!(
        m,
        "<tr><td><input form={form} name=name value=\"{label}\" size=12 maxlength=64 required \
         aria-label=\"name of {label}\"><td class=opt>{}<td><select form={form} name=kind aria-label=\"type of {label}\">",
        escape(&folder)
    );
    for k in Kind::ALL {
        let _ = write!(
            m,
            "<option{}>{}</option>",
            if k == l.kind { " selected" } else { "" },
            k.as_str()
        );
    }
    let _ = write!(
        m,
        "</select><td class=opt><select form={form} name=dir aria-label=\"direction of {label}\">"
    );
    for d in [Direction::RightToLeft, Direction::LeftToRight] {
        let _ = write!(
            m,
            "<option value={}{}>{}</option>",
            d.code(),
            if d == l.direction { " selected" } else { "" },
            d.as_str()
        );
    }
    let _ = write!(
        m,
        "</select><td class=opt><span class=swatch style=\"--c:{}\"></span> \
         <select form={form} name=colour aria-label=\"colour of {label}\">",
        l.colour.1
    );
    for (name, _) in COLOURS {
        let _ = write!(
            m,
            "<option{}>{name}</option>",
            if name == l.colour.0 { " selected" } else { "" }
        );
    }
    let _ = write!(
        m,
        "</select><td class=opt><select form={form} name=widths aria-label=\"page copies of {label}\">"
    );
    for (bits, text) in WIDTH_CHOICES {
        let _ = write!(
            m,
            "<option value={bits}{}>{text}</option>",
            if bits == l.widths { " selected" } else { "" }
        );
    }
    let _ = write!(
        m,
        "</select><td class=r>{}<td><form id={form} method=post action=/settings class=acts>\
         <input type=hidden name=folder value=\"{}\">{}</form>",
        l.series,
        escape(&l.folder),
        if queued {
            "<span class=pending>queued</span>"
        } else {
            "<button type=submit>save</button>"
        }
    );
    // An empty library can go: there is nothing in it to lose.
    if l.series == 0 && !l.folder.is_empty() {
        let _ = write!(
            m,
            "<form method=post action=/libraries/remove class=acts>\
             <input type=hidden name=folder value=\"{}\">\
             <button type=submit aria-label=\"remove {label}\">remove</button></form>",
            escape(&l.folder)
        );
    }
}

/// The form that makes a library: its name and kind, and for the admin
/// whether it is shared. `first`: setup's second step, before any library.
pub fn new_library_form(me: &Me<'_>, first: bool, error: Option<&str>) -> String {
    // "From its name" unless chosen: the server reads the name as the
    // script does (Kind::from_name).
    let mut kinds = String::from("<option value=\"\" selected>from its name</option>");
    for k in Kind::ALL {
        let _ = write!(kinds, "<option>{}</option>", k.as_str());
    }
    let shared = if me.role == Role::Admin {
        "<label class=check><input type=checkbox name=shared value=1> shared\
         <small>Seen by every account, kept by you. Unticked, it is yours alone: \
         no one else sees it.</small></label>"
    } else {
        "<p class=hint>It is yours alone: no one else sees it, the admin included.</p>"
    };
    format!(
        "<form class=\"box form\" method=post action=/libraries/new{}>\
         <span class=label>{}</span><strong>{}</strong>{}\
         <label>name<input name=name maxlength=64 required placeholder=Manga></label>\
         <label>type<select name=kind data-kind>{kinds}</select>\
         <small>How file names are read, and the reading direction: right to left for manga. \
         Books keep their own names.</small></label>\
         {shared}<input type=hidden name=first value={}>\
         <button class=\"btn primary\" type=submit>make the library</button></form>",
        if first { "" } else { " id=new" },
        if first {
            "first start · 2 of 2"
        } else {
            "new library"
        },
        if first {
            "Make your first library"
        } else {
            "Make a library"
        },
        error_note(error),
        u8::from(first)
    )
}

/// `/libraries/new` before any library: setup's second step.
pub fn first_library(me: &Me<'_>, error: Option<&str>) -> String {
    gate("First library", &new_library_form(me, true, error), true)
}

/// What `/takeout` shows.
pub struct TakeoutView<'a> {
    /// The viewer's takeouts: id, title, made, expires, its chunks' sizes,
    /// books and their bytes, and what was left out.
    pub takeouts: &'a [TakeoutRow],
    /// What the viewer may take out: `(value, label)`; a library's folder,
    /// or `trash` for a guest's libraries kept in the trash.
    pub choices: &'a [(String, String)],
    pub note: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// One takeout as `/takeout` lists it.
pub struct TakeoutRow {
    pub id: i64,
    pub title: String,
    pub made: i64,
    pub expires: i64,
    pub chunks: Vec<u64>,
    pub books: usize,
    pub bytes: u64,
    pub left_out: Vec<(String, String)>,
}

/// `/takeout`: the viewer's takeouts, and the form that makes one.
pub fn takeouts(me: &Me<'_>, libraries: &[Library], v: &TakeoutView<'_>) -> String {
    let mut m = String::new();
    settings_tabs(&mut m, "takeout", me);
    if let Some(n) = v.note {
        let _ = write!(m, "<p class=note role=status>{}</p>", escape(n));
    }
    m.push_str(&error_note(v.error));
    if v.choices.is_empty() {
        m.push_str(
            "<div class=status><p>There is nothing for you to take out: a takeout is of your own \
             libraries (the admin's: any).</p></div>",
        );
    } else {
        m.push_str(
            "<form class=\"box form\" method=post action=/takeout><span class=label>new takeout</span>\
             <strong>Take out libraries</strong><p class=hint>Each library as plain files, in ZIP files \
             of under 4 GB that any tool opens: the folders, every book as it is, its details beside \
             it (<code>metadata.json</code>), and your reading progress. Nothing is copied on the \
             server: each ZIP is made while you download it, and resumes if cut off. It can be \
             downloaded for 7 days.</p>",
        );
        for (value, label) in v.choices {
            let _ = write!(
                m,
                "<label class=check><input type=checkbox name=l value=\"{}\" checked> {}</label>",
                escape(value),
                escape(label)
            );
        }
        m.push_str("<button class=\"btn primary\" type=submit>make the takeout</button></form>");
    }
    if !v.takeouts.is_empty() {
        m.push_str("<h2 class=section-h>your takeouts</h2>");
    }
    for t in v.takeouts {
        let _ = write!(
            m,
            "<div class=status><p><b>{}</b>: {} book{}, {}; made {}, downloadable until {}.</p><ul>",
            escape(&t.title),
            t.books,
            if t.books == 1 { "" } else { "s" },
            crate::html::human_size(t.bytes),
            crate::html::date(t.made),
            crate::html::date(t.expires),
        );
        let n = t.chunks.len();
        for (i, size) in t.chunks.iter().enumerate() {
            let _ = write!(
                m,
                "<li><a href=\"/takeout/{}/{}\" download>part {} of {n}</a> · {}</li>",
                t.id,
                i + 1,
                i + 1,
                crate::html::human_size(*size)
            );
        }
        m.push_str("</ul>");
        for (name, why) in &t.left_out {
            let _ = write!(
                m,
                "<p class=hint>Left out: {}: {}.</p>",
                escape(name),
                escape(why)
            );
        }
        let _ = write!(
            m,
            "<form method=post action=/takeout/remove class=acts><input type=hidden name=id value={}>\
             <button type=submit>remove</button></form></div>",
            t.id
        );
    }
    shell("Takeout", libraries, &here(me), &m)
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
