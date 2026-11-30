//! A preview of the new UI's shell and components, with made-up libraries,
//! for looking at a wave's work in a browser at each device's size:
//!
//!     cargo run -p koma --example ui_preview -- 127.0.0.1:8090
//!
//! `/?theme=paper` shows another theme; `/signin`, `/signin-wrong`,
//! `/setup`, `/first`, `/join`, `/dead` and `/refusal` the pages before the
//! library; `/l/manga` the library (`?view=table`, `?show=reading`,
//! `?sort=-added`, `?c=Moonforge`, `?theme=` as on the real page);
//! `/collections` (`?l=manga`) the collections; `/s/4` a series
//! (`?order=desc`, `?select`, `?select=unread`, `?marked` for the note
//! after marking, `?reader` as an account that may not organise). Nothing
//! here is a real page.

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
        list: None,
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

/// Made-up series for the library.
const SERIES: [(&str, Option<&str>, &str, &str); 14] = [
    (
        "Blue Hour Courier",
        Some("Moonforge"),
        "Mirelle Osk",
        "Drama, Mystery",
    ),
    ("Ember Cartography", None, "Bram Tellis", "Adventure"),
    (
        "Glass Orchard",
        Some("Starfall Press"),
        "Sena Rowe",
        "Romance",
    ),
    (
        "Harbor of Lanterns",
        Some("Moonforge"),
        "Mirelle Osk",
        "Drama, Slice of life",
    ),
    (
        "Iron Petal",
        Some("Night picks"),
        "Kade Imura, Lio Fenn",
        "Action",
    ),
    (
        "Lantern Tower",
        Some("Night picks"),
        "Hale Ide",
        "Horror, Mystery",
    ),
    ("Moth & Meridian", None, "Yuna Tam", "Fantasy"),
    (
        "Paper Moon Shrine",
        Some("Moonforge"),
        "Mirelle Osk",
        "Fantasy, Drama",
    ),
    ("Saltwind Academy", None, "Noa Kiri", "School, Comedy"),
    ("Signal Fox", Some("Moonforge"), "Bram Tellis", "Sci-fi"),
    (
        "The Ninth Kitchen",
        Some("Starfall Press"),
        "Sena Rowe",
        "Cooking",
    ),
    ("Tidewater Saints", None, "Orla Venn", "Drama"),
    ("Velvet Static", None, "Pim Arden", "Music"),
    ("Winter Ledger", None, "Ivo Marsh", "Mystery"),
];

fn library_page(theme: Theme, query: &str) -> Option<String> {
    use koma::ui::library::{Ask, Entry, Ingest, ReadOn, Reading, Shelf, Tile, shelf};
    let ask = Ask::parse(|k| {
        query.split('&').find_map(|p| {
            let (a, b) = p.split_once('=')?;
            (a == k && k != "theme").then(|| b.replace("%20", " "))
        })
    })?;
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
    let now = koma::accounts::now();
    let states = [
        Reading::At {
            percent: Some(81),
            done: 3,
        },
        Reading::Unread { new: false },
        Reading::Unread { new: true },
        Reading::At {
            percent: Some(57),
            done: 6,
        },
        Reading::Unread { new: true },
        Reading::Done,
        Reading::At {
            percent: Some(22),
            done: 1,
        },
        Reading::At {
            percent: Some(34),
            done: 8,
        },
        Reading::Unread { new: false },
        Reading::Unread { new: false },
        Reading::Done,
        Reading::Unread { new: false },
        Reading::At {
            percent: None,
            done: 2,
        },
        Reading::Unread { new: false },
    ];
    let mut entries: Vec<Entry> = SERIES
        .iter()
        .zip(states)
        .enumerate()
        .map(
            |(i, (&(name, collection, authors, genres), reading))| Entry {
                id: i as i64 + 1,
                name: name.into(),
                collection: collection.map(str::to_owned),
                books: 3 + (i as i64 * 7) % 19,
                pages: 580 + (i as i64 * 397) % 3500,
                added: now - (i as i64 * 37 % 400) * 86_400,
                authors: authors.into(),
                genres: genres.into(),
                reading,
                read_at: if matches!(reading, Reading::Unread { .. }) {
                    0
                } else {
                    now - i as i64 * 3600
                },
                cover: None,
            },
        )
        .collect();
    entries.retain(|e| ask.filter.keeps(e.reading));
    if let Some(c) = &ask.collection {
        entries.retain(|e| e.collection.as_deref() == Some(c));
    }
    let series = entries.len();
    let head = ask
        .collection
        .as_ref()
        .map(|c| pile(&libraries[0], c, &entries));
    ask.sort.apply(&mut entries);
    let mut tiles = Vec::new();
    if ask.stacks() {
        for (name, n) in [("Moonforge", 4), ("Night picks", 2), ("Starfall Press", 2)] {
            tiles.push(Tile::Collection {
                name: name.into(),
                series: n,
                books: n * 9,
                cover: None,
            });
        }
        entries.retain(|e| e.collection.is_none());
    }
    tiles.extend(entries.into_iter().map(Tile::Series));
    let ingest = [Ingest {
        what: "Adding to",
        count: 3,
        library: "Webtoon".into(),
    }];
    Some(shelf(&Shelf {
        me: &me,
        libraries: &libraries,
        library: &libraries[0],
        ask: &ask,
        total: tiles.len(),
        tiles: &tiles,
        series,
        ingest: &ingest,
        notice: None,
        collections: &COLLECTIONS.map(String::from),
        head: head.as_ref(),
        reading: &if ask.page == 1
            && ask.collection.is_none()
            && ask.view == koma::ui::library::View::Grid
        {
            [
                ("Harbor of Lanterns", 12, "Volume 7", 112, 196, 4),
                ("Blue Hour Courier", 9, "Volume 4", 81, 100, 1),
                ("Paper Moon Shrine", 11, "Volume 9", 34, 100, 8),
                ("Moth & Meridian", 5, "Volume 2", 22, 100, 7),
            ]
            .into_iter()
            .map(|(series, books, book, at, of, id)| ReadOn {
                series_id: id,
                series: series.into(),
                books,
                book: book.into(),
                book_id: id,
                at,
                of,
                epub: false,
                cover: None,
            })
            .collect::<Vec<_>>()
        } else {
            Vec::new()
        },
    }))
}

/// A made-up series: twelve volumes, six read, the seventh begun.
fn series_preview(theme: Theme, query: &str) -> String {
    use koma::ui::series::{MoreBy, Note, Pick, Progress, SeriesPage, Volume, series_page};
    let has = |k: &str| {
        query
            .split('&')
            .any(|p| p == k || p.starts_with(&format!("{k}=")))
    };
    let value = |k: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(&format!("{k}=")))
            .unwrap_or("")
    };
    let me = Viewer {
        id: 1,
        name: "mirelle".into(),
        role: if has("reader") {
            Role::Guest
        } else {
            Role::Admin
        },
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
    let now = koma::accounts::now();
    const PAGES: [i64; 12] = [188, 192, 196, 184, 200, 190, 196, 204, 198, 194, 190, 109];
    let volumes: Vec<Volume> = PAGES
        .iter()
        .enumerate()
        .map(|(i, &pages)| {
            let n = i as i64 + 1;
            Volume {
                id: 100 + n,
                label: format!("Volume {n}"),
                number: Some(n as f64),
                length: pages,
                epub: false,
                size: 140_000_000 + (n as u64 * 7_300_000) % 30_000_000,
                progress: match n {
                    1..=6 => Progress::Done,
                    7 => Progress::At {
                        at: 112,
                        percent: 57,
                        when: now - 3600,
                    },
                    12 => Progress::Unread { new: true },
                    _ => Progress::Unread { new: false },
                },
                cover: None,
            }
        })
        .collect();
    let about = koma::catalog::SeriesAbout {
        summary: "A harbour town lights a lantern for every ship still at sea. When the \
            lamplighter's apprentice finds one burning for a ship that sank forty years ago, \
            she starts asking the questions the town stopped asking. Quiet, patient and warm, \
            with the sea always just out of frame: the kind of story that is about the people \
            who stay behind."
            .into(),
        authors: vec!["Mirelle Osk".into()],
        genres: vec!["Drama".into(), "Slice of life".into(), "Seinen".into()],
    };
    let more = MoreBy {
        author: "Mirelle Osk".into(),
        series: vec![
            (1, "Blue Hour Courier".into(), 9, None),
            (8, "Paper Moon Shrine".into(), 11, None),
        ],
    };
    let note = Note::Done {
        text: "Marked volumes 5 and 6 as read.".into(),
        undo: Some(("/marked/undo".into(), "4".into())),
    };
    series_page(&SeriesPage {
        me: &me,
        libraries: &libraries,
        library: &libraries[0],
        id: 4,
        name: "Harbor of Lanterns",
        collection: Some("Moonforge"),
        about: &about,
        volumes: &volumes,
        reversed: value("order") == "desc",
        more_by: Some(&more),
        organise: !has("reader"),
        select: has("select").then(|| Pick::parse(value("select"))),
        note: has("marked").then_some(&note),
    })
}

const COLLECTIONS: [&str; 3] = ["Moonforge", "Night picks", "Starfall Press"];

/// A made-up collection's card, from its series.
fn pile(
    library: &Library,
    name: &str,
    series: &[koma::ui::library::Entry],
) -> koma::ui::library::Pile {
    use koma::ui::library::{Pile, ReadOn, Reading};
    let reading = series
        .iter()
        .find(|e| matches!(e.reading, Reading::At { .. }));
    Pile {
        name: name.into(),
        library: library.clone(),
        series: series.len() as i64,
        books: series.iter().map(|e| e.books).sum(),
        size: series.iter().map(|e| e.pages as u64 * 410_000).sum(),
        reading: series
            .iter()
            .filter(|e| matches!(e.reading, Reading::At { .. }))
            .count() as i64,
        new: series
            .iter()
            .filter(|e| e.reading == Reading::Unread { new: true })
            .count() as i64,
        covers: series.iter().take(3).map(|e| (e.id, None)).collect(),
        read_on: reading.map(|e| ReadOn {
            series_id: e.id,
            series: e.name.clone(),
            books: e.books,
            book: "Volume 3".into(),
            book_id: e.id,
            at: 40,
            of: 180,
            epub: false,
            cover: None,
        }),
        may_add: true,
    }
}

/// `/collections`: the made-up collections, of Manga (`?l=manga`) or all.
fn collections_page(theme: Theme, query: &str) -> String {
    use koma::ui::library::{Entry, Reading};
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
    let entries: Vec<Entry> = SERIES
        .iter()
        .enumerate()
        .map(|(i, &(name, collection, ..))| Entry {
            id: i as i64 + 1,
            name: name.into(),
            collection: collection.map(str::to_owned),
            books: 3 + (i as i64 * 7) % 19,
            pages: 580 + (i as i64 * 397) % 3500,
            added: 0,
            authors: String::new(),
            genres: String::new(),
            reading: match i % 4 {
                0 => Reading::At {
                    percent: Some(40),
                    done: 1,
                },
                1 => Reading::Unread { new: true },
                _ => Reading::Unread { new: false },
            },
            read_at: 0,
            cover: None,
        })
        .collect();
    let mut piles: Vec<_> = COLLECTIONS
        .iter()
        .map(|c| {
            let of: Vec<_> = entries
                .iter()
                .filter(|e| e.collection.as_deref() == Some(c))
                .cloned()
                .collect();
            let mut p = pile(&libraries[0], c, &of);
            p.read_on = None;
            p
        })
        .collect();
    let current = query.contains("l=manga").then_some(&libraries[0]);
    if current.is_none() {
        let mut more = pile(&libraries[1], "Ironclad Annuals", &entries[3..5]);
        more.read_on = None;
        piles.push(more);
    }
    koma::ui::library::collections_page(
        &me,
        &libraries,
        current,
        &[&libraries[0], &libraries[1]],
        &piles,
    )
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
        } else if let Some(lib) = (path == "/l/manga")
            .then(|| {
                let theme = query
                    .split('&')
                    .find_map(|p| p.strip_prefix("theme="))
                    .and_then(Theme::parse)
                    .unwrap_or_default();
                library_page(theme, query)
            })
            .flatten()
        {
            ("200 OK", "text/html; charset=utf-8", lib.into_bytes())
        } else if path == "/collections" {
            let theme = query
                .split('&')
                .find_map(|p| p.strip_prefix("theme="))
                .and_then(Theme::parse)
                .unwrap_or_default();
            (
                "200 OK",
                "text/html; charset=utf-8",
                collections_page(theme, query).into_bytes(),
            )
        } else if path == "/s/4" {
            let theme = query
                .split('&')
                .find_map(|p| p.strip_prefix("theme="))
                .and_then(Theme::parse)
                .unwrap_or_default();
            (
                "200 OK",
                "text/html; charset=utf-8",
                series_preview(theme, query).into_bytes(),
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
