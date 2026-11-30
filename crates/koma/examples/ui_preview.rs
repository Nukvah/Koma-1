//! A preview of the new UI's shell and components, with made-up libraries,
//! for looking at a wave's work in a browser at each device's size:
//!
//!     cargo run -p koma --example ui_preview -- 127.0.0.1:8090
//!
//! `/?theme=paper` shows another theme; `/signin`, `/signin-wrong`,
//! `/setup`, `/first`, `/join`, `/dead` and `/refusal` the pages before the
//! library. Nothing here is a real page.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use koma::accounts::Role;
use koma::auth::Viewer;
use koma::libraries::Library;
use koma::ui::icons::{Icon, icon};
use koma::ui::parts::{State, Tone, done_note, state};
use koma::ui::shell::{Here, Shell, page};
use koma::ui::{Theme, assets};
use maud::html;

fn gallery(theme: Theme) -> String {
    let me = Viewer {
        id: 1,
        name: "mirelle".into(),
        role: Role::Admin,
        session: None,
        owners: Default::default(),
        theme,
        follow: false,
    };
    let libraries = [
        Library::from_folder("manga", 0, 214),
        Library::from_folder("comics", 1, 58),
        Library::from_folder("webtoon", 2, 31),
        Library::from_folder("cosplay", 3, 12),
    ];
    let main = html! {
        (done_note("Marked volumes 5 and 6 of Starfall as read.", Some(("/jobs/undo", "1"))))
        h1 style="margin:0 0 20px;font-size:28px;letter-spacing:-.02em" { "Components" }
        div style="display:flex;gap:12px;flex-wrap:wrap;margin-bottom:20px" {
            a class="btn light" href="#" { (icon(Icon::Play)) "Read on " kbd { "R" } }
            a class="btn primary" href="#" { "Add files" }
            a class="btn" href="#" { (icon(Icon::Download)) "Download all · 1.2 GB" }
            a class="btn danger" href="#" { (icon(Icon::Trash)) "Delete series" }
        }
        div style="display:flex;gap:12px;flex-wrap:wrap;align-items:center;margin-bottom:20px" {
            div class="pills" {
                a class="pill" href="#" aria-current="true" { "All" }
                a class="pill" href="#" { "Reading" }
                a class="pill" href="#" { "Unread" }
                a class="pill" href="#" { "Title A–Z" (icon(Icon::ChevronDown)) }
            }
            div class="seg" role="group" aria-label="View" {
                a href="#" aria-current="true" { "Grid" }
                a href="#" { "Table" }
            }
        }
        div class="chips" style="margin-bottom:20px" {
            a class="chip" href="#" { "Mirelle Osk" }
            span class="chip" { "12 volumes" }
            span class="chip" { "2,304 pages" }
            span class="chip solid" { "Right to left" }
            span class="tag" { "NEW" }
            span class="tag quiet" { "READ" }
        }
        div class="card" style="max-width:420px;margin-bottom:28px" {
            b { "Starfall" }
            p class="dim" style="margin:4px 0 10px" { "Vol 4 · 81%" }
            div class="bar" style="--p:81" {}
        }
        div style="display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:16px" {
            (state(State { tone: Tone::Nothing, place: "Library · nothing yet", icon: Icon::Library,
                title: "Nothing here yet",
                text: html! { "Books come in by upload, or by an import of a folder on the server (" code { "koma import" } ")." },
                next: html! { a class="btn primary" href="#" { "Add files" } a class="btn" href="#" { "How import works" } } }))
            (state(State { tone: Tone::Done, place: "Jobs · all done", icon: Icon::CircleCheck,
                title: "Nothing running", text: html! { "Every change has been carried out." },
                next: html! { a class="btn" href="#" { "See the journal" } } }))
            (state(State { tone: Tone::Retry, place: "Reader · page failed", icon: Icon::FileText,
                title: "Page 112 didn’t load", text: html! { "The connection may have dropped. The rest of the volume is fine." },
                next: html! { a class="btn primary" href="#" { "Try again" } a class="btn" href="#" { "Skip to page 113" } } }))
            (state(State { tone: Tone::Wrong, place: "Not allowed", icon: Icon::Lock,
                title: "This library is private", text: html! { "Only its owner sees it." },
                next: html! { a class="btn" href="#" { "Back to the library" } } }))
        }
        div class="actions" {
            b { "2 selected · 412 MB" }
            button class="btn" { "Mark read" }
            button class="btn" { (icon(Icon::FolderInput)) "Move to…" }
            button class="btn primary" { "Edit details" }
        }
    };
    page(Shell {
        title: "Preview",
        me: &me,
        libraries: &libraries,
        here: Here::In("manga"),
        query: "",
        back: "/",
        head: html! {},
        side: Some(html! {
            div class="card" style="font-size:12px;color:var(--dim);padding:12px" {
                "Scanning " b style="color:var(--text)" { "Webtoon" } " · 3 new books"
                div class="bar" style="--p:40;height:3px;margin-top:8px" {}
            }
        }),
        main,
    })
    .into_string()
}

/// The pages before the library, by path.
fn gate_page(path: &str) -> Option<String> {
    use koma::ui::gate;
    let bram = koma::accounts::Account {
        id: 2,
        name: "bram".into(),
        role: Role::Guest,
        password: None,
        created: 0,
        seen: None,
        theme: Theme::default(),
        follow: false,
    };
    Some(match path {
        "/signin" => gate::signin(None, "mirelle", "/"),
        "/signin-wrong" => gate::signin(
            Some(
                "That name and password don’t match. After 5 wrong tries in a row, wait a minute.",
            ),
            "mirelle",
            "/",
        ),
        "/setup" => gate::setup(None, ""),
        "/first" => gate::first_library(Role::Admin, None),
        "/join" => gate::join(&bram, None),
        "/dead" => gate::dead_link(),
        "/refusal" => gate::refusal("Only the admin adds accounts."),
        _ => return None,
    })
}

fn main() {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:8090".into());
    let listener = TcpListener::bind(&addr).expect("bind");
    eprintln!("preview at http://{addr}/");
    for stream in listener.incoming().flatten() {
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            continue;
        }
        let target = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h).map_or(true, |n| n == 0) || h == "\r\n" {
                break;
            }
        }
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let (status, kind, body): (&str, &str, Vec<u8>) = if let Some(a) = assets::get(path) {
            ("200 OK", a.content_type, a.body.to_vec())
        } else if path == koma::pages::account_js_url() {
            (
                "200 OK",
                "text/javascript; charset=utf-8",
                koma::pages::ACCOUNT_JS.as_bytes().to_vec(),
            )
        } else if let Some(gate) = gate_page(path) {
            ("200 OK", "text/html; charset=utf-8", gate.into_bytes())
        } else if path == "/" {
            let theme = query
                .strip_prefix("theme=")
                .and_then(Theme::parse)
                .unwrap_or_default();
            (
                "200 OK",
                "text/html; charset=utf-8",
                gallery(theme).into_bytes(),
            )
        } else {
            ("404 Not Found", "text/plain", b"not here".to_vec())
        };
        let mut out = &stream;
        let _ = write!(
            out,
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = out.write_all(&body);
    }
}
