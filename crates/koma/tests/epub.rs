//! EPUB books end to end: ingest (package, contents, cleaned chapters,
//! pictures as pages) and the reader's chapter pages.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use koma::catalog::Catalog;
use koma_fixtures::epub::Epub;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("koma-epub-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    root
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// ```text
/// books/Saltwind/Saltwind 01 - The Harbor Fire.epub   three chapters, a cover and a map
/// books/Saltwind/Saltwind 02 - Ash on the Water.epub  EPUB 2 (contents in an NCX)
/// books/Saltwind/Saltwind 03.epub                     fixed layout: refused for now
/// ```
fn library(root: &Path) -> PathBuf {
    let lib = root.join("library");
    let mut one = Epub::new("The Harbor Fire", "Sela Marr")
        .chapter(
            "1 · Low Tide",
            "<h1 id=\"top\">Low Tide</h1><p>The bell on the breakwater rang twice.\
             <a href=\"ch03.xhtml#n1\" epub:type=\"noteref\">1</a></p>\
             <p><img src=\"../images/map.png\" alt=\"The harbor\"/></p>",
        )
        .chapter(
            "2 · The Night Ferry",
            "<p onclick=\"steal()\">Mirelle counted the boats.</p><script>steal()</script>\
             <p><a href=\"javascript:steal()\">a link</a></p>",
        )
        .chapter(
            "Notes",
            "<aside id=\"n1\" epub:type=\"footnote\"><p>The old bell.</p></aside>",
        );
    one.cover = Some(koma_fixtures::png::page(60, 90, 1));
    one.pictures = vec![("map.png", koma_fixtures::png::page(80, 40, 2))];
    write(
        &lib.join("books/Saltwind/Saltwind 01 - The Harbor Fire.epub"),
        &one.build(),
    );
    let mut two = Epub::new("Ash on the Water", "Sela Marr")
        .chapter("Ash", "<p>Grey water.</p>")
        .chapter("Embers", "<p>Red sky.</p>");
    two.ncx = true;
    write(
        &lib.join("books/Saltwind/Saltwind 02 - Ash on the Water.epub"),
        &two.build(),
    );
    let mut fixed = Epub::new("Pictures", "Sela Marr").chapter("One", "<p>x</p>");
    fixed.fixed_layout = true;
    write(&lib.join("books/Saltwind/Saltwind 03.epub"), &fixed.build());
    // Every page one picture (M11): a comic, read as pages.
    let mut comic = Epub::new("Tidewater", "Sela Marr")
        .chapter("Cover", "<div><img src=\"../images/cover.png\" alt=\"\"/></div>")
        .chapter("1", "<p><img src=\"../images/p01.png\" alt=\"\"/></p>")
        .chapter(
            "2",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
             viewBox=\"0 0 70 100\"><image xlink:href=\"../images/p02.png\" width=\"70\" height=\"100\"/></svg>",
        );
    comic.fixed_layout = true;
    comic.cover = Some(koma_fixtures::png::page(70, 100, 3));
    comic.pictures = vec![
        ("p01.png", koma_fixtures::png::page(70, 100, 4)),
        ("p02.png", koma_fixtures::png::page(70, 100, 5)),
    ];
    write(&lib.join("books/Saltwind/Saltwind 04.epub"), &comic.build());
    lib
}

fn html_of(data: &Path, hash: &blake3::Hash) -> String {
    let path = koma::blobs::BlobStore::new(data).path(hash, "html");
    fs::read_to_string(path).unwrap()
}

#[test]
fn epub_ingest() {
    let root = temp_root("ingest");
    let lib = library(&root);
    let data = root.join("data");
    let mut c = Catalog::open(&data.join("koma.db")).unwrap();
    let report = koma::scan::scan(&lib, &data, &mut c).unwrap();
    assert_eq!((report.indexed, report.failed), (4, 0), "{report:?}");

    let series = c.series().unwrap();
    assert_eq!(series.len(), 1);
    let books = c.books(series[0].id).unwrap();
    assert_eq!(books.len(), 4);
    let one = &books[0];
    assert!(one.text);
    // A book of chapters: its page count is its chapters.
    assert_eq!(one.page_count, 3);
    let details = c.details(&one.path).unwrap().unwrap();
    assert_eq!(details.title, "The Harbor Fire");
    assert_eq!(details.authors, ["Sela Marr"]);
    assert_eq!(details.language, "en");

    // Its pictures are its pages, the cover first.
    let pages = c.pages(one.id).unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].size.map(|s| (s.width, s.height)), Some((60, 90)));

    // The contents, and each chapter cleaned.
    let toc = c.toc(one.id).unwrap();
    let titles: Vec<_> = toc.iter().map(|t| (t.title.as_str(), t.chapter)).collect();
    assert_eq!(
        titles,
        [
            ("1 · Low Tide", 0),
            ("2 · The Night Ferry", 1),
            ("Notes", 2)
        ]
    );
    let first = c.chapter(one.id, 0).unwrap().unwrap();
    assert_eq!(first.title, "1 · Low Tide");
    let map = &pages[1];
    assert_eq!(
        html_of(&data, &first.hash),
        format!(
            "<h1 id=\"e-top\">Low Tide</h1><p>The bell on the breakwater rang twice.\
             <a href=\"3#e-n1\">1</a></p><p><img src=\"/p/{}.png\" alt=\"The harbor\" \
             width=\"80\" height=\"40\" loading=\"lazy\"></p>",
            map.hash.to_hex()
        )
    );
    let second = c.chapter(one.id, 1).unwrap().unwrap();
    assert_eq!(
        html_of(&data, &second.hash),
        "<p>Mirelle counted the boats.</p><p><a>a link</a></p>"
    );
    assert!(c.chapter(one.id, 3).unwrap().is_none());

    // EPUB 2: the contents from the NCX.
    let toc = c.toc(books[1].id).unwrap();
    assert_eq!(toc.len(), 2);
    assert_eq!(toc[1].title, "Embers");

    // Fixed layout with text in it: read as text all the same.
    assert!(books[2].text);
    assert_eq!(books[2].page_count, 1);

    // Every page one picture (an <img>, or an <image> in SVG): pages, in
    // spine order, read like a comic; no chapters.
    let comic = &books[3];
    assert!(!comic.text);
    assert_eq!(comic.page_count, 3);
    assert!(c.chapter(comic.id, 0).unwrap().is_none());
    let got: Vec<blake3::Hash> = c.pages(comic.id).unwrap().iter().map(|p| p.hash).collect();
    assert_eq!(
        got,
        [3, 4, 5].map(|n| blake3::hash(&koma_fixtures::png::page(70, 100, n)))
    );
    assert!(c.errors().unwrap().is_empty());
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
    let text = String::from_utf8_lossy(&raw).into_owned();
    (text[9..12].parse().unwrap(), text)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn epub_pages() {
    let root = temp_root("serve");
    let paths = koma::cli::Paths {
        library: library(&root),
        data: root.join("data"),
    };
    let mut c = Catalog::open(&paths.data.join("koma.db")).unwrap();
    koma::scan::scan(&paths.library, &paths.data, &mut c).unwrap();
    let series = c.series().unwrap()[0].clone();
    let books = c.books(series.id).unwrap();
    let (one, two, comic) = (books[0].id, books[1].id, books[3].id);
    drop(c);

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
        // The series links to the EPUB reader and counts chapters.
        let (_, page) = get(addr, &format!("/s/{}", series.id));
        assert!(page.contains(&format!("href=\"/e/{one}/1\" data-read-on>")), "{page}");
        assert!(page.contains("<span class=\"chip glass\">6 chapters</span>"), "{page}");
        assert!(page.contains(">3 chapters · ") && page.contains(">2 chapters · "), "{page}");
        // An EPUB of pictures is a book of pages, in the page reader (M11).
        assert!(page.contains("<span class=\"chip glass\">3 pages</span>"), "{page}");
        assert!(page.contains(">3 pages · "), "{page}");
        let (status, reader) = get(addr, &format!("/r/{comic}/2"));
        assert_eq!(status, 200, "{reader}");
        assert_eq!(get(addr, &format!("/e/{comic}/1")).0, 404);

        // A chapter: its cleaned text, where it is, the chapters around it.
        let (status, ch) = get(addr, &format!("/e/{one}/1"));
        assert_eq!(status, 200);
        assert!(ch.contains("content-security-policy: default-src 'none'; img-src 'self';"), "{ch}");
        assert!(ch.contains("<main class=\"ep-text\" lang=\"en\"><p class=\"ep-eyebrow\">Chapter 1 of 3</p><h1 id=\"e-top\">Low Tide</h1>"), "{ch}");
        assert!(ch.contains(&format!("href=\"{}\"", koma::ui::assets::css_url())));
        assert!(ch.contains(&format!(
            "<script type=\"module\" src=\"{}\"></script>",
            koma::ui::assets::epub_js_url()
        )));
        // No inline script: the page's policy would refuse it.
        assert!(!ch.contains("speculationrules"));
        assert!(ch.contains("<title>1 · Low Tide · Saltwind 01 - The Harbor Fire · Koma-1</title>"), "{ch}");
        // The text as it starts for every EPUB.
        assert!(ch.contains(
            "data-size=\"19\" data-font=\"serif\" data-width=\"medium\" data-space=\"normal\" data-page=\"night\""
        ), "{ch}");
        // The contents, this chapter marked.
        assert!(ch.contains("<a class=\"ep-row l1\" href=\"1\" aria-current=\"page\">"), "{ch}");
        assert!(ch.contains("<a class=\"ep-row l1\" href=\"2\">"), "{ch}");
        // The dock: the series before the first chapter, the next one, a
        // segment per chapter.
        assert!(ch.contains(&format!(
            "<a class=\"rd-turn\" href=\"/s/{}\" aria-label=\"Back to Saltwind\">",
            series.id
        )), "{ch}");
        assert!(ch.contains("<a class=\"rd-turn\" rel=\"next\" href=\"2\" title=\"2 · The Night Ferry\">Ch 2"), "{ch}");
        assert_eq!(ch.matches("data-len=").count(), 3);
        assert!(!ch.contains("steal"));
        let (_, ch2) = get(addr, &format!("/e/{one}/2"));
        assert!(!ch2.contains("steal") && ch2.contains("<p>Mirelle counted the boats.</p>"));
        assert!(ch2.contains("<a class=\"ep-row l1 read\" href=\"1\">"), "{ch2}");
        // The last chapter goes on to the end of the book.
        let (_, last) = get(addr, &format!("/e/{one}/3"));
        assert!(last.contains(&format!(
            "<a class=\"rd-turn\" rel=\"next\" href=\"/r/{one}/end\">Finish"
        )), "{last}");
        let (_, end) = get(addr, &format!("/r/{one}/end"));
        assert!(end.contains(&format!("href=\"/e/{two}/1\" data-start>")), "{end}");

        assert_eq!(get(addr, &format!("/e/{one}/0")).0, 404);
        assert_eq!(get(addr, &format!("/e/{one}/4")).0, 404);
        assert_eq!(get(addr, "/e/999/1").0, 404);
        // The page reader sends an EPUB here.
        let (status, moved) = get(addr, &format!("/r/{one}/2"));
        assert_eq!(status, 303);
        assert!(moved.contains(&format!("location: /e/{one}/1")));

        let (status, asset) = get(addr, koma::ui::assets::epub_js_url());
        assert_eq!(status, 200);
        assert!(asset.contains("immutable"));
        let (_, file) = get(addr, &format!("/d/{one}"));
        assert!(file.contains("content-type: application/epub+zip"));
        // Search finds the book by its title, and links to the EPUB reader.
        let (_, found) = get(addr, "/search?q=harbor");
        assert!(found.contains(&format!("href=\"/e/{one}/1\"")), "{found}");
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}
