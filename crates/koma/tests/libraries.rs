//! Libraries from the folder layout, end to end: which series land in which
//! library and collection, the pages that show them, and the upgrade from
//! schema 7 that keeps the catalogue (the old page copies listed for removal).

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use koma::catalog::Catalog;
use koma::libraries::{Direction, Kind, Library};
use koma_fixtures::zip::{Compression, ZipWriter};

fn book(path: &Path, seed: u32) {
    let mut z = ZipWriter::new();
    z.add(
        "1.png",
        &koma_fixtures::png::page(30, 45, seed),
        Compression::Stored,
    );
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// ```text
/// Starfall/Starfall v01.cbz             a series folder in the root: default library
/// Lone Comet.cbz                        a loose book: default library
/// Mirelle Set/cover.png                 a photo folder in the root: default library
/// manga/Moonforge/Moonforge v01.cbz     library manga
/// manga/Saga/Starfall Zero/v01.cbz      library manga, collection Saga
/// manga/Saga/Starfall Tales/v01.cbz     library manga, collection Saga
/// My Comics/Harbor Lights/v01.cbz       library "My Comics"
/// ```
fn library(root: &Path) -> PathBuf {
    let lib = root.join("library");
    book(&lib.join("Starfall/Starfall v01.cbz"), 1);
    book(&lib.join("Lone Comet.cbz"), 2);
    fs::create_dir_all(lib.join("Mirelle Set")).unwrap();
    fs::write(
        lib.join("Mirelle Set/cover.png"),
        koma_fixtures::png::page(30, 45, 3),
    )
    .unwrap();
    book(&lib.join("manga/Moonforge/Moonforge v01.cbz"), 4);
    book(
        &lib.join("manga/Saga/Starfall Zero/Starfall Zero v01.cbz"),
        5,
    );
    book(
        &lib.join("manga/Saga/Starfall Tales/Starfall Tales v01.cbz"),
        6,
    );
    book(
        &lib.join("My Comics/Harbor Lights/Harbor Lights v01.cbz"),
        7,
    );
    lib
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-libraries-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    root
}

fn names(series: &[(koma::catalog::Series, i64)]) -> Vec<&str> {
    series.iter().map(|(s, _)| s.name.as_str()).collect()
}

#[test]
fn series_land_in_their_library() {
    let root = temp_root("layout");
    let lib = library(&root);
    let data = root.join("data");
    let mut catalog = Catalog::open(&data.join("koma.db")).unwrap();
    koma::scan::scan(&lib, &data, &mut catalog).unwrap();

    let keys = catalog.library_keys().unwrap();
    assert_eq!(
        keys,
        [
            ("".to_owned(), 3),
            ("manga".to_owned(), 3),
            ("My Comics".to_owned(), 1)
        ]
    );
    assert_eq!(
        names(&catalog.series_in_library("").unwrap()),
        ["Lone Comet", "Mirelle Set", "Starfall"]
    );
    assert_eq!(
        names(&catalog.series_in_library("manga").unwrap()),
        ["Moonforge", "Starfall Tales", "Starfall Zero"]
    );
    assert_eq!(
        names(&catalog.series_in_library("My Comics").unwrap()),
        ["Harbor Lights"]
    );

    let libraries = Library::all(keys, &[]);
    let comics = &libraries[2];
    assert_eq!(
        (comics.name.as_str(), comics.kind, comics.direction),
        ("My Comics", Kind::Comics, Direction::LeftToRight)
    );
    let _ = fs::remove_dir_all(&root);
}

/// The catalogue of schema 7 (before libraries, search, collections and EPUB) is
/// upgraded in place, every step: the same series, books and the old page copies listed, now with
/// their library.
#[test]
fn schema_7_is_upgraded_in_place() {
    let root = temp_root("upgrade");
    let lib = library(&root);
    let data = root.join("data");
    let db = data.join("koma.db");
    let mut catalog = Catalog::open(&db).unwrap();
    koma::scan::scan(&lib, &data, &mut catalog).unwrap();
    let before = catalog.series_with_counts().unwrap();
    drop(catalog);

    // Turn it back into schema 7, as an earlier Koma-1 left it, with a
    // copy of the old chain, listed by the upgrade for removal.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP TABLE toc;
         DROP TABLE chapters;
         DROP INDEX series_shelf;
         DROP INDEX series_names;
         ALTER TABLE series DROP COLUMN collection;
         DROP TABLE search;
         DROP TABLE libraries;
         DROP INDEX series_library;
         ALTER TABLE series DROP COLUMN library;
         DROP TABLE copies;
         DROP TABLE copy_pages;
         DROP TABLE old_copies;
         CREATE TABLE variants (hash BLOB NOT NULL, width INTEGER NOT NULL,
             format TEXT NOT NULL, height INTEGER NOT NULL, length INTEGER NOT NULL,
             PRIMARY KEY (hash, width, format)) WITHOUT ROWID;
         CREATE TABLE variant_pages (hash BLOB PRIMARY KEY, version INTEGER NOT NULL,
             error TEXT) WITHOUT ROWID;
         INSERT INTO variant_pages (hash, version, error) VALUES (x'00', 1, NULL);
         INSERT INTO variants VALUES (x'00', 720, 'jpg', 1020, 1000);
         PRAGMA user_version = 7;",
    )
    .unwrap();
    drop(conn);

    let catalog = Catalog::open(&db).unwrap();
    assert_eq!(catalog.series_with_counts().unwrap(), before);
    // The copies of before are listed for removal; the page gets new ones.
    assert_eq!(catalog.copy_page_count(1).unwrap(), 0);
    assert_eq!(catalog.library_keys().unwrap().len(), 3);
    drop(catalog);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 32);
    let old: (i64, i64, String) = conn
        .query_row("SELECT width, version, format FROM old_copies", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(old, (720, 1, "jpg".to_owned()));
    let _ = fs::remove_dir_all(&root);
}

fn get(addr: SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nRemote-User: mirelle\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8(raw).unwrap();
    (text[9..12].parse().unwrap(), text)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_library_has_its_page() {
    let root = temp_root("serve");
    let paths = koma::cli::Paths {
        library: library(&root),
        data: root.join("data"),
    };
    let mut catalog = Catalog::open(&paths.data.join("koma.db")).unwrap();
    koma::scan::scan(&paths.library, &paths.data, &mut catalog).unwrap();
    drop(catalog);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(koma::serve::serve(
        listener,
        koma::serve::AppState::with_auth(
            &paths,
            koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.1")).unwrap(),
        ),
        async {
            let _ = stopped.await;
        },
    ));

    tokio::task::spawn_blocking(move || {
        // The default library, with links to the others.
        let (status, home) = get(addr, "/");
        assert_eq!(status, 200);
        assert!(
            home.contains("<a class=\"side-link\" href=\"/\" aria-current=\"true\">"),
            "{home}"
        );
        assert!(
            home.contains("<a class=\"side-lib\" href=\"/\" aria-current=\"page\">"),
            "{home}"
        );
        assert!(home.contains(
            "href=\"/l/manga\"><span class=\"dot\" style=\"--c:#4FB3A9\"></span><span class=\"grow\">Manga</span><span class=\"count\">3</span>"
        ));
        assert!(home.contains("href=\"/l/My%20Comics\">"));
        assert!(home.contains("<b>Starfall</b>") && home.contains("<b>Lone Comet</b>"));
        assert!(!home.contains("<b>Moonforge</b>"));

        // A library: its collections as stacks first, then its own series.
        let (status, manga) = get(addr, "/l/manga");
        assert_eq!(status, 200);
        let at = |s: &str| manga.find(s).unwrap_or_else(|| panic!("{s} in {manga}"));
        assert!(at("<a class=\"tile\" href=\"/l/manga?c=Saga\">") < at("<b>Moonforge</b>"));
        assert!(manga.contains("<span class=\"tag quiet stack-count\">2 series</span>"));
        assert!(manga.contains("<b>Saga</b><span class=\"dim\">Collection · 2 books</span>"));
        assert!(!manga.contains("<b>Starfall Tales</b>"));
        assert!(manga.contains("<h1>Manga</h1><span class=\"dim\">3 series</span>"));

        // One collection, with the way back to its library.
        let (status, saga) = get(addr, "/l/manga?c=Saga");
        assert_eq!(status, 200);
        assert!(saga.contains("<b>Starfall Tales</b>") && saga.contains("<b>Starfall Zero</b>"));
        assert!(!saga.contains("<b>Moonforge</b>"));
        assert!(saga.contains(
            "<nav class=\"crumbs\" aria-label=\"Breadcrumb\"><a href=\"/l/manga\">Manga</a>"
        ));
        assert!(saga.contains("<h1>Saga</h1><p class=\"dim\">2 series · 2 books"), "{saga}");
        assert!(saga.contains("<a class=\"side-link side-sub\" href=\"/l/manga?c=Saga\" aria-current=\"page\">Saga</a>"));
        assert_eq!(get(addr, "/l/manga?c=Nothing").0, 404);

        // Sorted or filtered, every series shows, wherever it is.
        let (_, added) = get(addr, "/l/manga?sort=-added");
        assert!(added.contains("<b>Starfall Tales</b>") && added.contains("<b>Moonforge</b>"));
        assert!(!added.contains("?c=Saga\"><span class=\"stack\">"));
        // Nothing is read yet: nothing to read on, everything unread.
        let (_, reading) = get(addr, "/l/manga?show=reading");
        assert!(reading.contains("Nothing you’re reading here"), "{reading}");
        let (_, unread) = get(addr, "/l/manga?show=unread");
        assert!(unread.contains("<b>Moonforge</b>") && unread.contains("<b>Starfall Zero</b>"));
        // New: it came in just now.
        assert!(unread.contains("<span class=\"tag\">NEW</span>"));
        assert_eq!(get(addr, "/l/manga?show=everything").0, 404);
        assert_eq!(get(addr, "/l/manga?sort=colour").0, 404);

        // Chunks of covers: there is only one here.
        assert_eq!(get(addr, "/l/manga?page=1").0, 200);
        assert_eq!(get(addr, "/l/manga?page=2").0, 404);
        assert_eq!(get(addr, "/l/manga?page=0").0, 404);
        assert_eq!(get(addr, "/?page=x").0, 404);

        // The collections, of one library or of all; Recent.
        let (status, piles) = get(addr, "/collections?l=manga");
        assert_eq!(status, 200);
        assert!(piles.contains("<a class=\"pile\" href=\"/l/manga?c=Saga\">"), "{piles}");
        assert!(piles.contains("<b>Saga</b><span class=\"dim\">2 series · 2 books · 2 new</span>"), "{piles}");
        let (status, all) = get(addr, "/collections");
        assert_eq!(status, 200);
        assert!(all.contains("<span class=\"dim\">Manga · 2 series"), "{all}");
        assert_eq!(get(addr, "/collections?l=nothing").0, 404);
        let (status, recent) = get(addr, "/recent");
        assert_eq!(status, 200);
        assert!(recent.contains("<b>Moonforge</b>"), "{recent}");

        // The default library never has collections: no such column.
        let (status, flat) = get(addr, "/?view=table");
        assert_eq!(status, 200);
        assert!(flat.contains(">Lone Comet</a>") && !flat.contains(">Collection</a>"));

        // Names that need encoding.
        let (status, comics) = get(addr, "/l/My%20Comics");
        assert_eq!(status, 200);
        assert!(comics.contains("<b>Harbor Lights</b>"));

        // No such library: not even the default one by its empty name.
        assert_eq!(get(addr, "/l/nothing").0, 404);
        assert_eq!(get(addr, "/l/").0, 404);

        // A series in a collection: the breadcrumb leads back to both.
        let zero = saga
            .split("<a class=\"tile\" href=\"/s/")
            .nth(2)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        let (status, series) = get(addr, &format!("/s/{zero}"));
        assert_eq!(status, 200);
        assert!(
            series.contains(
                "<a href=\"/l/manga\"><span class=\"fit\" title=\"Manga\"><span>Manga</span></span></a><span>/</span><a href=\"/l/manga?c=Saga\"><span class=\"fit\" title=\"Saga\"><span>Saga</span></span></a>"
            ),
            "{series}"
        );
        assert!(series.contains("Read from the start"));

        // The admin (the first account) sees every setting as a form, a
        // library at a time.
        let editor = |folder: &str| {
            let (status, page) = get(addr, &format!("/libraries?l={folder}"));
            assert_eq!(status, 200);
            let at = page.find("class=\"st-card st-form st-editor\"").unwrap();
            page[at..].to_owned()
        };
        let manga = editor("manga");
        assert!(manga.contains("<code class=\"dim\">/library/manga</code>"), "{manga}");
        assert!(manga.contains("<option value=\"manga\" selected>"), "{manga}");
        assert!(manga.contains("name=\"dir\" value=\"rtl\" checked"));
        assert!(manga.contains("--c:#4FB3A9") && manga.contains("value=\"teal\" checked"));
        let (_, list) = get(addr, "/libraries");
        assert!(list.contains("Manga · 3 series · "), "{list}");
        let comics = editor("My%20Comics");
        assert!(comics.contains("<option value=\"comics\" selected>"), "{comics}");
        assert!(comics.contains("name=\"dir\" value=\"ltr\" checked"));

        // The stylesheets, at the URL every page names, cached for good.
        let ui_css = koma::ui::assets::css_url();
        assert!(home.contains(&format!("<link rel=\"stylesheet\" href=\"{ui_css}\">")));
        let (status, css) = get(addr, ui_css);
        assert_eq!(status, 200);
        assert!(css.contains("content-type: text/css"));
        assert!(css.contains("cache-control: public, max-age=31536000, immutable"));
        assert_eq!(get(addr, "/a/koma.0000000000000000.css").0, 404);
    })
    .await
    .unwrap();

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_library_comes_a_page_at_a_time() {
    let root = temp_root("pages");
    let lib = root.join("library");
    for n in 1..=65 {
        book(&lib.join(format!("manga/Series {n:02}/v01.cbz")), 100 + n);
    }
    let paths = koma::cli::Paths {
        library: lib,
        data: root.join("data"),
    };
    let mut catalog = Catalog::open(&paths.data.join("koma.db")).unwrap();
    koma::scan::scan(&paths.library, &paths.data, &mut catalog).unwrap();
    drop(catalog);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(koma::serve::serve(
        listener,
        koma::serve::AppState::with_auth(
            &paths,
            koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.1")).unwrap(),
        ),
        async {
            let _ = stopped.await;
        },
    ));
    tokio::task::spawn_blocking(move || {
        // Every series is in the library "manga": it is the first, at /.
        let chunk = koma::ui::library::GRID_CHUNK;
        let (_, one) = get(addr, "/");
        assert_eq!(one.matches("<a class=\"tile\"").count(), chunk);
        assert!(one.contains("<b>Series 01</b>") && one.contains("<b>Series 60</b>"));
        assert!(one.contains("1–60 of 65 · page 1 of 2"), "{one}");
        assert!(
            one.contains("rel=\"next\" href=\"/l/manga?page=2\""),
            "{one}"
        );
        assert!(!one.contains("rel=\"prev\""));

        let (status, two) = get(addr, "/l/manga?page=2");
        assert_eq!(status, 200);
        assert_eq!(two.matches("<a class=\"tile\"").count(), 65 - chunk);
        assert!(two.contains("<b>Series 61</b>") && two.contains("<b>Series 65</b>"));
        assert!(two.contains("rel=\"prev\" href=\"/l/manga\""), "{two}");
        assert!(two.contains("61–65 of 65 · page 2 of 2"));
        assert_eq!(get(addr, "/l/manga?page=3").0, 404);
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}

/// A book with `pages` pages and ComicInfo.xml fields `info`.
fn book_with(path: &Path, seed: u32, pages: u32, info: &str) {
    let mut z = ZipWriter::new();
    for p in 0..pages {
        z.add(
            &format!("{p:02}.png"),
            &koma_fixtures::png::page(30, 45, seed * 10 + p),
            Compression::Stored,
        );
    }
    let xml = format!("<ComicInfo>{info}</ComicInfo>");
    z.add("ComicInfo.xml", xml.as_bytes(), Compression::Stored);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// The titles of a table page's rows, in order.
fn row_titles(html: &str) -> Vec<String> {
    html.split("<a class=\"row-title\" href=\"/s/")
        .skip(1)
        .map(|row| {
            let cell = &row[..row.find("</a>").unwrap()];
            cell[cell.rfind('>').unwrap() + 1..].to_owned()
        })
        .collect()
}

/// A table page's row for `title`.
fn row<'a>(html: &'a str, title: &str) -> &'a str {
    let at = html.find(&format!("</span>{title}</a>")).unwrap();
    &html[at..at + html[at..].find("</tr>").unwrap()]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_table_view_sorts_by_any_column() {
    let root = temp_root("table");
    let lib = root.join("library");
    let writer = |w: &str| format!("<Writer>{w}</Writer><Genre>Drama, Sea</Genre>");
    book_with(
        &lib.join("manga/Glass Harbor/v01.cbz"),
        1,
        2,
        &writer("Sela Marr"),
    );
    book_with(
        &lib.join("manga/Glass Harbor/v02.cbz"),
        2,
        2,
        &writer("Sela Marr"),
    );
    book_with(
        &lib.join("manga/Ironbloom/v01.cbz"),
        3,
        1,
        &writer("Kade Imura"),
    );
    book_with(&lib.join("manga/Saga/Starfall Zero/v01.cbz"), 4, 1, "");
    book_with(&lib.join("manga/Saga/Starfall Tales/v01.cbz"), 5, 6, "");
    let paths = koma::cli::Paths {
        library: lib,
        data: root.join("data"),
    };
    let mut catalog = Catalog::open(&paths.data.join("koma.db")).unwrap();
    koma::scan::scan(&paths.library, &paths.data, &mut catalog).unwrap();
    drop(catalog);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(koma::serve::serve(
        listener,
        koma::serve::AppState::with_auth(
            &paths,
            koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.1")).unwrap(),
        ),
        async {
            let _ = stopped.await;
        },
    ));
    tokio::task::spawn_blocking(move || {
        // The grid links to the table and back.
        let (_, grid) = get(addr, "/l/manga");
        assert!(grid.contains("<a href=\"/l/manga\" aria-current=\"true\">"), "{grid}");
        assert!(grid.contains("<a href=\"/l/manga?view=table\">"), "{grid}");

        let (status, table) = get(addr, "/l/manga?view=table");
        assert_eq!(status, 200);
        assert!(table.contains("<a href=\"/l/manga?view=table\" aria-current=\"true\">"));
        assert_eq!(
            row_titles(&table),
            ["Glass Harbor", "Ironbloom", "Starfall Tales", "Starfall Zero"]
        );
        // Title is the sort: its link turns it round.
        assert!(table.contains(
            "aria-sort=\"ascending\"><a href=\"/l/manga?view=table&amp;sort=-title\">Title"
        ));
        // Every column of a row.
        let glass = row(&table, "Glass Harbor");
        assert!(glass.contains("<td class=\"opt\"><span class=\"dim\">—</span></td><td class=\"opt\">Sela Marr</td><td class=\"num\">2</td><td class=\"num opt\">4</td><td class=\"opt\">Drama, Sea</td><td class=\"opt nowrap\">"), "{glass}");
        assert!(row(&table, "Starfall Zero").contains("<a href=\"/l/manga?c=Saga\">Saga</a>"));

        let (_, by_books) = get(addr, "/l/manga?view=table&sort=-books");
        assert_eq!(row_titles(&by_books)[0], "Glass Harbor");
        assert!(by_books.contains(
            "aria-sort=\"descending\"><a href=\"/l/manga?view=table&amp;sort=books\">Books"
        ));
        let (_, by_pages) = get(addr, "/l/manga?view=table&sort=pages");
        assert_eq!(
            row_titles(&by_pages),
            ["Ironbloom", "Starfall Zero", "Glass Harbor", "Starfall Tales"]
        );
        // By author: series with none last.
        let (_, by_author) = get(addr, "/l/manga?view=table&sort=author");
        assert_eq!(
            row_titles(&by_author),
            ["Ironbloom", "Glass Harbor", "Starfall Tales", "Starfall Zero"]
        );

        // A collection's table: its series only, no collection column.
        let (status, saga) = get(addr, "/l/manga?c=Saga&view=table&sort=-title");
        assert_eq!(status, 200);
        assert_eq!(row_titles(&saga), ["Starfall Zero", "Starfall Tales"]);
        assert!(!saga.contains(">Collection</a>"));
        // A whole library that has collections shows the column.
        let (_, whole) = get(addr, "/l/manga?view=table");
        assert!(whole.contains(">Collection</a>"));

        assert_eq!(get(addr, "/l/manga?view=list").0, 404);
        assert_eq!(get(addr, "/l/manga?view=table&sort=colour").0, 404);
        assert_eq!(get(addr, "/l/manga?view=table&page=2").0, 404);
        assert_eq!(get(addr, "/l/manga?c=Nothing&view=table").0, 404);
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}

/// Every library a row (M9, wave 2c-2): shared ones at once, one in an
/// account's folder once that account exists, owned by its id from then on.
#[test]
fn libraries_are_rows_owned_by_account_id() {
    let root = std::env::temp_dir().join(format!("koma-libraries-rows-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let lib = root.join("library");
    book(&lib.join("manga/Moonforge/Moonforge v01.cbz"), 1);
    book(
        &lib.join("~bram/notes/Harbor Lights/Harbor Lights v01.cbz"),
        2,
    );
    book(
        &lib.join("~ines/sketches/Quiet Orbit/Quiet Orbit v01.cbz"),
        3,
    );
    fs::create_dir_all(root.join("data")).unwrap();
    let mut c = Catalog::open(&root.join("data/koma.db")).unwrap();
    koma::scan::scan(&lib, &root.join("data"), &mut c).unwrap();
    // Before any row: shared, and an account's folder no one's.
    assert_eq!(c.library_owner("manga").unwrap(), None);
    assert_eq!(c.library_owner("~bram/notes").unwrap(), Some(0));

    // bram is account 7; there is no ines yet.
    let bram = |name: &str| (name == "bram").then_some(7);
    assert_eq!(c.ensure_libraries(&bram).unwrap(), 2);
    assert_eq!(c.library_owner("manga").unwrap(), None);
    assert_eq!(c.library_owner("~bram/notes").unwrap(), Some(7));
    assert_eq!(c.library_owner("~ines/sketches").unwrap(), Some(0));
    assert_eq!(c.owned_series(7).unwrap().0.len(), 1);
    assert!(c.owned_series(0).unwrap().0.is_empty());

    // bram removed and another account made with the name (id 9): the row
    // keeps the first one's id. ines made (id 8): hers now.
    let later = |name: &str| match name {
        "bram" => Some(9),
        "ines" => Some(8),
        _ => None,
    };
    assert_eq!(c.ensure_libraries(&later).unwrap(), 1);
    assert_eq!(c.library_owner("~bram/notes").unwrap(), Some(7));
    assert_eq!(c.library_owner("~ines/sketches").unwrap(), Some(8));
    assert!(c.owned_series(9).unwrap().0.is_empty());
    let all = Library::all(c.library_keys().unwrap(), &c.library_settings().unwrap());
    let seen: Vec<&str> = all
        .iter()
        .filter(|l| l.visible_to(9))
        .map(|l| l.folder.as_str())
        .collect();
    assert_eq!(seen, ["manga"]);

    // Made in the UI: a free place only; listed while empty; removed only
    // while empty.
    assert!(
        !c.create_library("manga", "Manga", Kind::Manga, None)
            .unwrap()
    );
    assert!(
        c.create_library("~bram/later", "Later", Kind::Comics, Some(7))
            .unwrap()
    );
    let later = Library::all(c.library_keys().unwrap(), &c.library_settings().unwrap())
        .into_iter()
        .find(|l| l.folder == "~bram/later")
        .unwrap();
    assert_eq!(
        (later.series, later.owner, later.kind),
        (0, Some(7), Kind::Comics)
    );
    assert_eq!(later.direction, Direction::LeftToRight);
    assert!(!c.remove_library("manga").unwrap(), "it holds books");
    assert!(c.remove_library("~bram/later").unwrap());
    assert_eq!(c.library_owner("~bram/later").unwrap(), Some(0));
    // Names: a free place for each, numbered when taken.
    let taken = |f: &str| f == "Manga" || f == "~bram/Manga";
    assert_eq!(
        koma::libraries::folder_for("Manga", None, &taken).as_deref(),
        Some("Manga (2)")
    );
    assert_eq!(
        koma::libraries::folder_for("Manga", Some("ines"), &taken).as_deref(),
        Some("~ines/Manga")
    );
    for bad in ["", " x", ".x", "~x", "a/b"] {
        assert_eq!(
            koma::libraries::folder_for(bad, None, &taken),
            None,
            "{bad:?}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

/// A series' path and id, and its books' paths and ids.
type Shelf = (String, i64, Vec<(String, i64)>);

/// No default library (M9, wave 2c-2): what the intake found loose at the
/// top (a series folder, a loose book, a photo folder) moves into a shared
/// library "Library", each book and series keeping its id; done once.
#[test]
fn loose_books_get_a_library_of_their_own() {
    let root = std::env::temp_dir().join(format!("koma-libraries-loose-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let lib = library(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    let mut c = Catalog::open(&root.join("data/koma.db")).unwrap();
    koma::scan::scan(&lib, &root.join("data"), &mut c).unwrap();
    let ids = |c: &Catalog| -> Vec<Shelf> {
        let mut out: Vec<_> = c
            .series()
            .unwrap()
            .into_iter()
            .map(|s| {
                let books = c
                    .books(s.id)
                    .unwrap()
                    .into_iter()
                    .map(|b| (b.path, b.id))
                    .collect();
                (s.path, s.id, books)
            })
            .collect();
        out.sort();
        out
    };
    let before = ids(&c);
    let in_default = before
        .iter()
        .filter(|(p, ..)| koma::libraries::library_of(p).is_empty())
        .count();
    assert_eq!(in_default, 3);

    koma::libraries::rehome_default(&mut c);
    let after = ids(&c);
    let paths: Vec<&str> = after.iter().map(|(p, ..)| p.as_str()).collect();
    assert!(
        paths
            .iter()
            .all(|p| !koma::libraries::library_of(p).is_empty()),
        "{paths:?}"
    );
    let books = |all: &[Shelf]| -> Vec<(String, i64)> {
        let mut b: Vec<_> = all.iter().flat_map(|(.., b)| b.clone()).collect();
        b.sort_by_key(|x| x.1);
        b
    };
    let moved: Vec<(String, i64)> = books(&after);
    assert_eq!(moved.len(), books(&before).len());
    for (path, _) in &moved {
        assert!(
            path.starts_with("Library/")
                || path.starts_with("manga/")
                || path.starts_with("My Comics/"),
            "{path}"
        );
    }
    let at = |p: &str| moved.iter().find(|(x, _)| x == p).map(|x| x.1);
    let was = |p: &str| books(&before).iter().find(|(x, _)| x == p).map(|x| x.1);
    assert_eq!(
        at("Library/Starfall/Starfall v01.cbz"),
        was("Starfall/Starfall v01.cbz")
    );
    assert_eq!(
        at("Library/Lone Comet/Lone Comet.cbz"),
        was("Lone Comet.cbz")
    );
    assert_eq!(at("Library/Mirelle Set/Mirelle Set"), was("Mirelle Set"));
    // The series folder kept its id.
    let sid = |all: &[Shelf], p: &str| all.iter().find(|(x, ..)| x == p).map(|x| x.1);
    assert_eq!(sid(&after, "Library/Starfall"), sid(&before, "Starfall"));
    // A shared library row, listed with the others; nothing left to move.
    assert_eq!(c.library_owner("Library").unwrap(), None);
    let all = Library::all(c.library_keys().unwrap(), &c.library_settings().unwrap());
    assert!(all.iter().all(|l| !l.folder.is_empty()));
    assert_eq!(c.rehome_default("Library").unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}
