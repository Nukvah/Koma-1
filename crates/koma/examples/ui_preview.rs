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
//! after marking, `?reader` as an account that may not organise); `/move` (`?start`
//! before a choice), `/naming`, `/fixup`, `/details` and `/add` the
//! organise flows and adding files; `/l/manga?select` organise mode,
//! `/many/move` (`?start`, `?rename`) moving many at once; `/l/cosplay`
//! a cosplay library (`?select`) and `/s/40` one of its sets (`?v=402`).
//! Nothing
//! here is a real page.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use koma::accounts::Role;
use koma::auth::Viewer;
use koma::libraries::Library;
use koma::ui::icons::{Icon, icon};
use koma::ui::parts::{State, Tone, done_note, state};
use koma::ui::shell::{Here, Shell, page};
use koma::ui::{Theme, assets, organise};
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
        update: None,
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
            let (a, b) = p.split_once('=').unwrap_or((p, ""));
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
        update: None,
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
                videos: 0,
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
        organise: true,
        note: None,
        people: &[],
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
        update: None,
    };
    let libraries = [
        Library::from_folder("manga", 0, 214),
        Library::from_folder("comics", 1, 58),
        Library::from_folder("webtoon", 2, 31),
        Library::from_folder("cosplay", 3, 12),
    ];
    // `?long`: names long enough to be cut.
    let long = has("long");
    let now = koma::accounts::now();
    const PAGES: [i64; 12] = [188, 192, 196, 184, 200, 190, 196, 204, 198, 194, 190, 109];
    let volumes: Vec<Volume> = PAGES
        .iter()
        .enumerate()
        .map(|(i, &pages)| {
            let n = i as i64 + 1;
            Volume {
                id: 100 + n,
                label: if long {
                    format!("[Moonforge Workshop] Mirelle Osk - The Lamplighter's Very Long Ledger of Ships Still at Sea {n:02}")
                } else {
                    format!("Volume {n}")
                },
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
                videos: (0, 0),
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
        name: if long {
            "[Moonforge Workshop] Mirelle Osk - The Lamplighter's Very Long Ledger of Ships Still at Sea, Collected With Every Postscript"
        } else {
            "Harbor of Lanterns"
        },
        collection: Some(if long {
            "Moonforge Workshop and Friends of the Harbour Lantern Society"
        } else {
            "Moonforge"
        }),
        about: &about,
        volumes: &volumes,
        reversed: value("order") == "desc",
        more_by: Some(&more),
        organise: !has("reader"),
        select: has("select").then(|| Pick::parse(value("select"))),
        note: has("marked").then_some(&note),
        photos: &[],
        variant: None,
    })
}

const COLLECTIONS: [&str; 3] = ["Moonforge", "Night picks", "Starfall Press"];

/// Made-up cosplay sets: (set, cosplayer, variants, photos).
const SETS: [(&str, &str, i64, i64); 9] = [
    ("Summer Beach", "Mirelle", 3, 214),
    ("Harbor Lantern", "Low Tide Club", 1, 186),
    ("Glass Garden", "Ondine Vale", 2, 160),
    ("Starlit Uniform", "Mirelle", 1, 190),
    ("Forest Shrine", "Kestrel", 1, 120),
    ("Night Market", "Saffron Moss", 1, 115),
    ("Tidepool Idol", "Low Tide Club", 2, 148),
    ("Paper Crane", "Mirelle", 2, 170),
    ("Moon Gate", "Ondine Vale", 1, 158),
];

/// A made-up cosplay library: its cosplayers, then every set.
fn cosplay_preview(theme: Theme, query: &str) -> String {
    use koma::ui::library::{Ask, Entry, Person, Reading, Shelf, Tile, shelf};
    let ask = Ask::parse(|k| {
        query.split('&').find_map(|p| {
            let (a, b) = p.split_once('=').unwrap_or((p, ""));
            (a == k && k != "theme").then(|| b.replace("%20", " "))
        })
    })
    .unwrap_or_default();
    let me = Viewer {
        id: 1,
        name: "mirelle".into(),
        role: Role::Admin,
        session: None,
        owners: Default::default(),
        theme,
        follow: false,
        update: None,
    };
    let libraries = [
        Library::from_folder("manga", 0, 214),
        Library::from_folder("comics", 1, 58),
        Library::from_folder("webtoon", 2, 31),
        Library::from_folder("cosplay", 3, 12),
    ];
    let now = koma::accounts::now();
    let mut entries: Vec<Entry> = SETS
        .iter()
        .enumerate()
        .map(|(i, &(name, who, variants, photos))| Entry {
            id: 40 + i as i64,
            name: name.into(),
            collection: Some(who.into()),
            books: variants,
            pages: photos,
            videos: 0,
            added: now - i as i64 * 20 * 86_400,
            authors: String::new(),
            genres: String::new(),
            reading: if i < 2 {
                Reading::Unread { new: true }
            } else {
                Reading::Unread { new: false }
            },
            read_at: 0,
            cover: None,
        })
        .collect();
    if let Some(c) = &ask.collection {
        entries.retain(|e| e.collection.as_deref() == Some(c));
    }
    let mut people: Vec<Person> = Vec::new();
    if ask.stacks() && ask.select.is_none() {
        for who in [
            "Mirelle",
            "Low Tide Club",
            "Ondine Vale",
            "Kestrel",
            "Saffron Moss",
        ] {
            let theirs: Vec<&Entry> = entries
                .iter()
                .filter(|e| e.collection.as_deref() == Some(who))
                .collect();
            people.push(Person {
                name: who.into(),
                sets: theirs.len() as i64,
                variants: theirs.iter().map(|e| e.books).sum(),
                photos: theirs.iter().map(|e| e.pages).sum(),
                videos: 0,
                covers: theirs.iter().take(3).map(|e| (e.id, None)).collect(),
                latest: (theirs[0].name.clone(), theirs[0].books),
            });
        }
    }
    let series = entries.len();
    let mut tiles = Vec::new();
    if ask.stacks() && ask.select.is_some() {
        for who in [
            "Mirelle",
            "Low Tide Club",
            "Ondine Vale",
            "Kestrel",
            "Saffron Moss",
        ] {
            let theirs: Vec<&Entry> = entries
                .iter()
                .filter(|e| e.collection.as_deref() == Some(who))
                .collect();
            tiles.push(Tile::Collection {
                name: who.into(),
                series: theirs.len() as i64,
                books: theirs.iter().map(|e| e.books).sum(),
                cover: None,
            });
        }
        entries.clear();
    }
    tiles.extend(entries.into_iter().map(Tile::Series));
    let collections: Vec<String> = [
        "Kestrel",
        "Low Tide Club",
        "Mirelle",
        "Ondine Vale",
        "Saffron Moss",
    ]
    .map(String::from)
    .to_vec();
    shelf(&Shelf {
        me: &me,
        libraries: &libraries,
        library: &libraries[3],
        ask: &ask,
        total: tiles.len(),
        tiles: &tiles,
        series,
        ingest: &[],
        notice: None,
        collections: &collections,
        head: None,
        organise: true,
        note: None,
        people: &people,
        reading: &[],
    })
}

/// A made-up photo: a soft gradient, as an SVG.
fn photo_svg(path: &str) -> Vec<u8> {
    let n: u32 = path.bytes().map(u32::from).sum();
    let hues = [330, 280, 20, 210, 350, 300, 190, 30];
    let h = hues[(n % 8) as usize];
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='800' height='1200' viewBox='0 0 800 1200'>\
         <defs><linearGradient id='g' x1='0' y1='0' x2='.6' y2='1'>\
         <stop offset='0' stop-color='hsl({h},38%,{}%)'/><stop offset='1' stop-color='hsl({},34%,22%)'/>\
         </linearGradient></defs><rect width='800' height='1200' fill='url(#g)'/>\
         <circle cx='{}' cy='{}' r='220' fill='hsl({h},45%,75%)' opacity='.25'/></svg>",
        48 + n % 20,
        (h + 30) % 360,
        250 + n % 300,
        380 + n % 400
    )
    .into_bytes()
}

/// A made-up cosplay set: three variants, their photos in a grid.
fn set_preview(theme: Theme, query: &str) -> String {
    use koma::ui::reader::PageImage;
    use koma::ui::series::{Progress, SeriesPage, Volume, series_page};
    let me = Viewer {
        id: 1,
        name: "mirelle".into(),
        role: Role::Admin,
        session: None,
        owners: Default::default(),
        theme,
        follow: false,
        update: None,
    };
    let libraries = [
        Library::from_folder("manga", 0, 214),
        Library::from_folder("comics", 1, 58),
        Library::from_folder("webtoon", 2, 31),
        Library::from_folder("cosplay", 3, 12),
    ];
    let variants = [("Swimsuit", 32), ("Sailor", 24), ("Sunset", 12)];
    let volumes: Vec<Volume> = variants
        .iter()
        .enumerate()
        .map(|(i, &(v, n))| Volume {
            id: 401 + i as i64,
            label: format!("[Seabird] Mirelle - Summer Beach - {v}"),
            number: None,
            length: n,
            epub: false,
            size: n as u64 * 4_200_000,
            progress: Progress::Unread { new: i == 0 },
            cover: None,
            videos: (0, 0),
        })
        .collect();
    let variant = query
        .split('&')
        .find_map(|p| p.strip_prefix("v="))
        .and_then(|v| v.parse::<i64>().ok());
    let photos: Vec<(i64, Vec<PageImage>, Vec<koma::catalog::Video>)> = volumes
        .iter()
        .filter(|v| variant.is_none_or(|x| x == v.id))
        .map(|v| {
            let pages = (0..v.length)
                .map(|i| PageImage {
                    hash: blake3::hash(format!("{}-{i}", v.id).as_bytes()),
                    format: "svg".into(),
                    width: if i % 7 == 3 { 1200 } else { 800 },
                    height: if i % 7 == 3 { 800 } else { 1200 },
                    screen: None,
                    thumb: None,
                    version: koma::copies::VERSION,
                })
                .collect();
            (v.id, pages, Vec::new())
        })
        .collect();
    let about = koma::catalog::SeriesAbout {
        summary: String::new(),
        authors: vec!["Seabird".into()],
        genres: Vec::new(),
    };
    series_page(&SeriesPage {
        me: &me,
        libraries: &libraries,
        library: &libraries[3],
        id: 40,
        name: "Summer Beach",
        collection: Some("Mirelle"),
        about: &about,
        volumes: &volumes,
        reversed: false,
        more_by: None,
        organise: true,
        select: None,
        note: None,
        photos: &photos,
        variant,
    })
}

/// Moving three series and a collection at once, to another library.
fn many_preview(theme: Theme, query: &str) -> String {
    use organise::{ManyMovePage, PlanRow};
    let rename = query.contains("rename");
    let rows: Vec<PlanRow> = if rename {
        ["Blue Hour Courier", "Paper Moon Shrine", "Signal Fox"]
            .iter()
            .map(|n| PlanRow {
                book: None,
                from: format!("manga/Moonforge/{n}"),
                to: format!("manga/Moonforge Classics/{n}"),
                clash: false,
                skip: false,
            })
            .collect()
    } else {
        [
            (
                "Moonforge/Blue Hour Courier",
                "Moonforge/Blue Hour Courier",
                false,
            ),
            (
                "Moonforge/Paper Moon Shrine",
                "Moonforge/Paper Moon Shrine",
                false,
            ),
            ("Moonforge/Signal Fox", "Moonforge/Signal Fox", false),
            ("Brass Orchard", "Brass Orchard (2)", true),
            ("Cinder Lane", "Cinder Lane", false),
        ]
        .iter()
        .map(|&(a, b, clash)| PlanRow {
            book: None,
            from: format!("manga/{a}"),
            to: format!("comics/{b}"),
            clash,
            skip: false,
        })
        .collect()
    };
    let planned = !query.contains("start");
    let places = places();
    let notes = if rename {
        Vec::new()
    } else {
        vec!["Moonforge is in Comics already: these go in beside its series.".to_owned()]
    };
    organise::many_move_page(&ManyMovePage {
        theme,
        follow: false,
        back: ("/l/manga?select", "Manga"),
        heading: if rename {
            "Rename the collection Moonforge"
        } else {
            "Move 5 series"
        },
        sub: if rename {
            "Manga · Moonforge"
        } else {
            "Manga · Moonforge, Brass Orchard, Cinder Lane"
        },
        picked: "l=manga&c=Moonforge&s=5&s=6",
        words: (("collection", "collections"), ("series", "series")),
        rename: rename.then_some("Moonforge"),
        places: &places,
        library: if rename || !planned {
            "manga"
        } else {
            "comics"
        },
        together: rename,
        into: if rename { "Moonforge Classics" } else { "" },
        collections: &["Moonforge".to_owned(), "Night picks".to_owned()],
        notes: &notes,
        plan: planned.then_some(Ok(&rows[..])),
        files: false,
        merge_into: None,
        series: if rename { 3 } else { 5 },
        size: 9_321_000_000,
        error: None,
    })
    .into_string()
}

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
        update: None,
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
            videos: 0,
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
        "/setup" => gate::setup(None, "", ""),
        "/first" => gate::first_library(Role::Admin, None, true),
        "/join" => gate::join(&bram, None),
        "/dead" => gate::dead_link(),
        "/refusal" => gate::refusal("Only the admin adds accounts."),
        _ => return None,
    })
}

// The organise flows and adding files (wave 6), with made-up books.

fn theme_of(query: &str) -> Theme {
    query
        .split('&')
        .find_map(|p| p.strip_prefix("theme="))
        .and_then(Theme::parse)
        .unwrap_or_default()
}

fn places() -> Vec<organise::Place> {
    [
        ("manga", "Manga", "#FF8A65"),
        ("comics", "Comics", "#8EA2FF"),
        ("webtoon", "Webtoon", "#5DD39E"),
        ("~mira", "~mira", "#E58FE0"),
    ]
    .into_iter()
    .map(|(f, n, c)| organise::Place {
        folder: f.into(),
        name: n.into(),
        colour: c,
    })
    .collect()
}

fn move_preview(theme: Theme, query: &str) -> String {
    use organise::{MovePage, PlanRow, Target};
    let target = |id, name: &str, books, here| Target {
        id,
        name: name.into(),
        collection: String::new(),
        books,
        here,
        colour: "#FF8A65",
    };
    let targets = [
        target(7, "Harbor of Lanterns · Deluxe", 6, false),
        target(4, "Harbor of Lanterns", 12, true),
    ];
    let dir = "manga/Moonforge/Harbor of Lanterns";
    let to = "manga/Moonforge/Harbor of Lanterns · Deluxe";
    let rows: Vec<PlanRow> = [(8, false), (9, true), (10, false)]
        .into_iter()
        .map(|(n, clash)| PlanRow {
            book: Some(n),
            from: format!("{dir}/Harbor of Lanterns - Vol. {n:02}.cbz"),
            to: format!(
                "{to}/Harbor of Lanterns - Vol. {n:02}{}.cbz",
                if clash { " (2)" } else { "" }
            ),
            clash,
            skip: false,
        })
        .collect();
    let planned = !query.contains("start");
    let collections = ["Moonforge".to_owned(), "Seinen picks".to_owned()];
    organise::move_page(&MovePage {
        theme,
        follow: false,
        back: ("/s/4?select", "Harbor of Lanterns"),
        heading: "Move 3 volumes",
        sub: "Volumes 8, 9 and 10 of Harbor of Lanterns",
        series: None,
        books: &[8, 9, 10],
        word: ("volume", "volumes"),
        places: &places(),
        library: "manga",
        collections: &collections,
        collection: "Moonforge",
        name: "Harbor of Lanterns · Extras",
        query: if planned { "harbor" } else { "" },
        targets: &targets,
        more: 0,
        to: planned.then_some(7),
        new: false,
        plan: planned.then_some(Ok(&rows[..])),
        size: 616_562_688,
        error: None,
    })
    .into_string()
}

fn naming_preview(theme: Theme) -> String {
    use organise::{NameRow, NamingPage};
    let olds = [
        "low_tide_club_001.cbz",
        "Low Tide Club ep2 [EN].cbz",
        "LTC - 03 (digital).cbz",
        "Low Tide Club 10.5.cbz",
        "low tide club 12.cbz",
        "Low_Tide_Club_c13.cbz",
    ];
    let news = ["01", "02", "03", "10.5", "12", "13"];
    let froms: Vec<String> = olds
        .iter()
        .map(|o| format!("webtoon/Low Tide Club/{o}"))
        .collect();
    let tos: Vec<String> = news
        .iter()
        .map(|n| {
            format!(
                "webtoon/Low Tide Club/[Saltmarsh (Nami Oshiro)] Low Tide Club - Ch. {n} [EN].cbz"
            )
        })
        .collect();
    let renames: Vec<NameRow> = froms
        .iter()
        .zip(&tos)
        .enumerate()
        .map(|(i, (f, t))| NameRow {
            book: i as i64 + 1,
            from: f,
            to: t,
            fixup: None,
        })
        .collect();
    let same_from =
        "webtoon/Low Tide Club/[Saltmarsh (Nami Oshiro)] Low Tide Club - Ch. 11 [EN].cbz";
    let same = [NameRow {
        book: 20,
        from: same_from,
        to: same_from,
        fixup: None,
    }];
    let fixups = [
        NameRow {
            book: 30,
            from: "webtoon/Low Tide Club/low tide club extra.cbz",
            to: "",
            fixup: Some("no number, and not the series' only book"),
        },
        NameRow {
            book: 31,
            from: "webtoon/Low Tide Club/Low Tide Club 42 (fixed).cbz",
            to: "",
            fixup: Some(
                "another file would also be [Saltmarsh (Nami Oshiro)] Low Tide Club - Ch. 42 [EN].cbz",
            ),
        },
    ];
    organise::naming_page(&NamingPage {
        theme,
        follow: false,
        back: ("/s/4", "Low Tide Club"),
        name: "Low Tide Club",
        sub: "Webtoon · 61 books",
        scope: "s=4",
        cosplay: false,
        renames: &renames,
        same: &same,
        fixups: &fixups,
        widest: Some("61, so two digits".into()),
    })
    .into_string()
}

fn fixup_preview(theme: Theme) -> String {
    use organise::{FixCard, FixupPage, Why};
    let cards = [
        FixCard {
            book: 30,
            path: "webtoon/Low Tide Club/low tide club extra.cbz".into(),
            place: "Webtoon / Low Tide Club".into(),
            reason: "no number, and not the series' only book".into(),
            why: Why::NoNumber,
            cosplay: false,
            fields: vec![
                ("series", "Series", "Low Tide Club".into()),
                ("number", "Number", String::new()),
                ("kind", "Kind", "chapter".into()),
                ("author", "Author", "Nami Oshiro".into()),
                ("circle", "Circle", "Saltmarsh".into()),
            ],
            will_be: "[Saltmarsh (Nami Oshiro)] Low Tide Club - Ch. __ [EN].cbz".into(),
        },
        FixCard {
            book: 31,
            path: "webtoon/Low Tide Club/Low Tide Club 42 (fixed).cbz".into(),
            place: "Webtoon / Low Tide Club".into(),
            reason: "another file would also be [Saltmarsh (Nami Oshiro)] Low Tide Club - Ch. 42 [EN].cbz".into(),
            why: Why::SameName,
            cosplay: false,
            fields: vec![
                ("series", "Series", "Low Tide Club".into()),
                ("number", "Number", "42".into()),
                ("kind", "Kind", "chapter".into()),
                ("author", "Author", "Nami Oshiro".into()),
                ("circle", "Circle", "Saltmarsh".into()),
            ],
            will_be: "[Saltmarsh (Nami Oshiro)] Low Tide Club - Ch. 42 [EN] (2).cbz".into(),
        },
        FixCard {
            book: 40,
            path: "cosplay/IMG_set_0412.zip".into(),
            place: "Cosplay".into(),
            reason: "no cosplayer in the name".into(),
            why: Why::NoCosplayer,
            cosplay: true,
            fields: vec![
                ("cosplayer", "Cosplayer", String::new()),
                ("set", "Set", "Lantern Festival".into()),
                ("variant", "Variant", String::new()),
                ("circle", "Circle", String::new()),
            ],
            will_be: "__ / Lantern Festival / IMG_set_0412.zip".into(),
        },
    ];
    organise::fixup_page(&FixupPage {
        theme,
        follow: false,
        back: ("/", "Library"),
        cards: &cards,
        counts: &[
            (Why::NoNumber, 1),
            (Why::SameName, 1),
            (Why::NoCosplayer, 1),
            (Why::Other, 0),
        ],
        why: None,
        scope: "",
        naming: Some("/naming?s=4"),
        note: None,
    })
    .into_string()
}

fn details_preview(theme: Theme) -> String {
    use organise::{DetailBook, DetailField, DetailsPage};
    let book = |id: i64, colour: &str, pages| DetailBook {
        id,
        label: format!("Volume {id}"),
        cover: None,
        colour: Some(colour.into()),
        pages,
        size: 196_000_000,
        format: ".cbz".into(),
    };
    let books = [
        book(8, "#355876", 204),
        book(9, "#2E4A62", 198),
        book(10, "#4A3B62", 194),
    ];
    let f = |name, label, value: Option<&str>, mixed| DetailField {
        name,
        label,
        value: value.map(str::to_owned),
        mixed,
    };
    let fields = [
        f(
            "title",
            "Title",
            None,
            "The Night Ferry; The Lamplighter; Salt and Ash",
        ),
        f("number", "Number", None, "8 · 9 · 10"),
        f("kind", "Kind", Some("volume"), ""),
        f("authors", "Authors", Some("Aoi Tsukimura"), ""),
        f("publishers", "Circle or publisher", Some("Moonforge"), ""),
        f("language", "Language", None, "EN; empty; EN"),
        f("genres", "Genres", Some("Drama, Slice of life"), ""),
        f("tags", "Tags", Some("harbour town, lanterns"), ""),
        f("summary", "Summary", None, ""),
        f("year", "Released", None, "2019; 2020; 2020"),
        f("direction", "Reading direction", Some(""), ""),
    ];
    organise::details_page(&DetailsPage {
        theme,
        follow: false,
        back: ("/s/4", "Harbor of Lanterns"),
        heading: "Details · 3 books",
        sub: "Harbor of Lanterns, Volume 8, Volume 9, Volume 10",
        books: &books,
        series: "Harbor of Lanterns",
        fields: &fields,
        cosplay: false,
        names: &[],
        cosplayers: &[],
        pages: &[],
        cover: 1,
    })
    .into_string()
}

fn add_preview(theme: Theme) -> String {
    organise::add_page(&organise::AddPage {
        notice: None,
        theme,
        follow: false,
        back: ("/l/manga", "Manga"),
        to: "Manga",
        sub: "Dropped on the Manga library",
        library: "manga",
        library_name: "Manga",
        series: None,
        collection: None,
        cosplay: false,
        choices: &[],
    })
    .into_string()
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
        } else if path == "/l/cosplay" {
            (
                "200 OK",
                "text/html; charset=utf-8",
                cosplay_preview(theme_of(query), query).into_bytes(),
            )
        } else if path == "/s/40" {
            (
                "200 OK",
                "text/html; charset=utf-8",
                set_preview(theme_of(query), query).into_bytes(),
            )
        } else if path.starts_with("/p/") {
            ("200 OK", "image/svg+xml", photo_svg(path))
        } else if path == "/many/move" {
            (
                "200 OK",
                "text/html; charset=utf-8",
                many_preview(theme_of(query), query).into_bytes(),
            )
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
        } else if let Some(html) = match path {
            "/move" => Some(move_preview(theme_of(query), query)),
            "/naming" => Some(naming_preview(theme_of(query))),
            "/fixup" => Some(fixup_preview(theme_of(query))),
            "/details" => Some(details_preview(theme_of(query))),
            "/add" => Some(add_preview(theme_of(query))),
            _ => None,
        } {
            ("200 OK", "text/html; charset=utf-8", html.into_bytes())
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
