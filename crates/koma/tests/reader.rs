//! The reader page and what its script reads: the page with its variants,
//! tap thirds and the dock's buttons in the book's direction (its own, else
//! its library's), the bars and the settings as the series starts, the
//! page number without JavaScript, the book's pages as JSON, and the end of
//! a volume.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use koma::catalog::Catalog;
use koma_fixtures::zip::{Compression, ZipWriter};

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

fn book(path: &Path, pages: &[Vec<u8>], info: Option<&str>) {
    let mut z = ZipWriter::new();
    for (n, p) in pages.iter().enumerate() {
        z.add(&format!("{n:02}.png"), p, Compression::Stored);
    }
    if let Some(info) = info {
        let xml = format!("<ComicInfo>{info}</ComicInfo>");
        z.add("ComicInfo.xml", xml.as_bytes(), Compression::Stored);
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, z.finish()).unwrap();
}

/// ```text
/// manga/Starfall/v01.cbz         a big page (variants), then two small ones: right to left
/// manga/Starfall/v02.cbz         the next book
/// comics/Harbor Lights/v01.cbz   left to right, by its library
/// comics/Moonforge/v01.cbz       right to left, by its own metadata
/// ```
fn library(root: &Path) -> PathBuf {
    let lib = root.join("library");
    let small = |s| koma_fixtures::png::page(30, 45, s);
    book(
        &lib.join("manga/Starfall/v01.cbz"),
        &[koma_fixtures::png::page(1200, 1800, 1), small(2), small(3)],
        None,
    );
    book(&lib.join("manga/Starfall/v02.cbz"), &[small(8)], None);
    book(
        &lib.join("comics/Harbor Lights/v01.cbz"),
        &[small(4), small(5)],
        None,
    );
    book(
        &lib.join("comics/Moonforge/v01.cbz"),
        &[small(6), small(7)],
        Some("<Manga>YesAndRightToLeft</Manga>"),
    );
    lib
}

fn book_id(c: &Catalog, series: &str) -> (i64, i64) {
    for s in c.series().unwrap() {
        if s.name == series {
            return (c.books(s.id).unwrap()[0].id, s.id);
        }
    }
    panic!("no series {series}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reader_page() {
    let root = std::env::temp_dir().join(format!("koma-reader-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    let paths = koma::cli::Paths {
        library: library(&root),
        data: root.join("data"),
    };
    let mut c = Catalog::open(&paths.data.join("koma.db")).unwrap();
    koma::scan::scan(&paths.library, &paths.data, &mut c).unwrap();
    let (starfall, starfall_series) = book_id(&c, "Starfall");
    let (harbor, _) = book_id(&c, "Harbor Lights");
    let (moonforge, _) = book_id(&c, "Moonforge");
    let big = c.pages(starfall).unwrap()[0].hash.to_hex().to_string();
    let v02 = c.books(starfall_series).unwrap()[1].id;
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
        let (status, page) = get(addr, &format!("/r/{starfall}/1"));
        assert_eq!(status, 200);
        // The UI's stylesheet and the reader's script, at content-named URLs.
        assert!(page.contains(&format!("href=\"{}\"", koma::ui::assets::css_url())));
        assert!(page.contains(&format!(
            "<script type=\"module\" src=\"{}\"></script>",
            koma::ui::assets::reader_js_url()
        )));
        // The page with its variants: AVIF, then WebP, JPEG to fall back on, the
        // page itself last; shown whole in the window.
        let v = koma::variants::VERSION;
        assert!(page.contains(&format!(
            "<picture><source type=\"image/avif\" srcset=\"/p/{big}.240.v{v}.avif 240w, /p/{big}.720.v{v}.avif 720w, /p/{big}.1080.v{v}.avif 1080w, /p/{big}.png 1200w\" sizes=\"min(100vw, 66.7vh)\">\
             <source type=\"image/webp\" srcset=\"/p/{big}.240.v{v}.webp 240w, /p/{big}.720.v{v}.webp 720w, /p/{big}.1080.v{v}.webp 1080w, /p/{big}.png 1200w\" sizes=\"min(100vw, 66.7vh)\">"
        )), "{page}");
        assert!(page.contains(&format!(
            "<img id=\"pg\" src=\"/p/{big}.png\" srcset=\"/p/{big}.240.v{v}.jpg 240w, /p/{big}.720.v{v}.jpg 720w, /p/{big}.1080.v{v}.jpg 1080w, /p/{big}.png 1200w\""
        )));
        assert!(page.contains("width=\"1200\" height=\"1800\" alt=\"Page 1\" fetchpriority=\"high\""));
        // The bars open with the page, and the tap zones are shown once.
        assert!(page.contains("<body class=\"rd open hint\""), "{page}");
        assert!(page.contains("Manga reads right to left · shown once"), "{page}");
        // Right to left (a manga library): the left third goes forward; on
        // the first page the right third goes back to the series.
        assert!(page.contains(&format!(
            "<a class=\"rd-zone fwd\" href=\"/r/{starfall}/2\" data-turn=\"1\">"
        )), "{page}");
        assert!(page.contains(&format!(
            "<a class=\"rd-zone\" href=\"/s/{starfall_series}\" data-turn=\"-1\">"
        )), "{page}");
        assert!(page.contains("data-dir=\"rtl\" data-mode=\"auto\" data-fit=\"page\" data-bg=\"black\""));
        // Back, where it is, the page number to type.
        assert!(page.contains(&format!(
            "<a class=\"rd-btn back\" href=\"/s/{starfall_series}\" aria-label=\"Back to Starfall\">"
        )), "{page}");
        assert!(page.contains(&format!("<form class=\"rd-at\" action=\"/r/{starfall}\" method=\"get\">")));
        assert!(page.contains("value=\"1\" aria-label=\"Page, of 3\""));
        // Previous and next in the dock, in the book's direction; the
        // scrubber fills from the right.
        assert!(page.contains(&format!(
            "<a class=\"rd-turn\" href=\"/r/{starfall}/2\" aria-label=\"Next page\" data-step=\"1\">"
        )), "{page}");
        assert!(page.contains("<div class=\"rd-scrub\" dir=\"rtl\">"));
        assert!(page.contains("type=\"range\" min=\"1\" max=\"3\" value=\"1\""));
        assert!(page.contains("2 pages left"));
        // The settings, as the series starts: auto, page, right to left, black.
        for (k, v) in [("mode", "auto"), ("fit", "page"), ("dir", "rtl"), ("bg", "black")] {
            assert!(
                page.contains(&format!("data-set=\"{k}\" value=\"{v}\" aria-pressed=\"true\"")),
                "{k}"
            );
        }
        assert!(page.contains("Saved for <b>Starfall</b> on every device."));
        assert!(page.contains(&format!("<link rel=\"next\" href=\"/r/{starfall}/2\">")));

        // The last page goes on to the end of the volume.
        let (_, last) = get(addr, &format!("/r/{starfall}/3"));
        assert!(last.contains(&format!("href=\"/r/{starfall}/end\" data-turn=\"1\"")), "{last}");
        assert!(!last.contains("rel=\"next\""));

        // Left to right by its library; right to left by its own metadata.
        let (_, ltr) = get(addr, &format!("/r/{harbor}/1"));
        assert!(ltr.contains("data-dir=\"ltr\"") && ltr.contains("Comics reads left to right"));
        let (_, own) = get(addr, &format!("/r/{moonforge}/1"));
        assert!(own.contains("data-dir=\"rtl\""));

        assert_eq!(get(addr, &format!("/r/{starfall}/0")).0, 404);
        assert_eq!(get(addr, &format!("/r/{starfall}/4")).0, 404);

        // The page number typed, without the script: the nearest page.
        let (status, to) = get(addr, &format!("/r/{starfall}?n=2"));
        assert_eq!(status, 303);
        assert!(to.contains(&format!("location: /r/{starfall}/2")), "{to}");
        let (_, to) = get(addr, &format!("/r/{starfall}?n=99"));
        assert!(to.contains(&format!("location: /r/{starfall}/3")), "{to}");

        // The book's pages for the script.
        let (status, json) = get(addr, &format!("/b/{starfall}"));
        assert_eq!(status, 200);
        let body = json.split_once("\r\n\r\n").unwrap().1;
        let j: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(j["v"], v);
        let p = j["p"].as_array().unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0]["h"], big.as_str());
        assert_eq!(p[0]["w"], 1200);
        assert_eq!(p[0]["s"], serde_json::json!([[240, 7], [720, 7], [1080, 7]]));
        assert_eq!(p[1]["s"], serde_json::json!([]));
        assert_eq!(get(addr, "/b/999").0, 404);

        // The end of the volume: the next one, from its start; the last
        // goes back to the series.
        let (status, end) = get(addr, &format!("/r/{starfall}/end"));
        assert_eq!(status, 200);
        assert!(end.contains("Volume 1 finished"), "{end}");
        assert!(end.contains("<h1>Volume 2</h1>"), "{end}");
        assert!(end.contains("Start volume 2 <kbd>←</kbd>"), "{end}");
        assert!(end.contains(&format!(
            "<a class=\"btn light big\" href=\"/r/{v02}/1\" data-start>"
        )), "{end}");
        assert!(end.contains("aria-label=\"1 of 2 volumes read\""), "{end}");
        assert!(end.contains(&format!("href=\"/r/{starfall}/1\"")), "read it again");
        assert!(end.contains(&format!("data-back=\"/r/{starfall}/3\"")), "{end}");
        let (_, last) = get(addr, &format!("/r/{v02}/end"));
        assert!(last.contains("The last volume of the series."), "{last}");
        assert!(last.contains(&format!("href=\"/s/{starfall_series}\" data-start>")), "{last}");
        assert_eq!(get(addr, "/r/999/end").0, 404);

        for url in [
            koma::ui::assets::reader_js_url(),
            koma::ui::assets::end_js_url(),
        ] {
            let (status, asset) = get(addr, url);
            assert_eq!(status, 200, "{url}");
            assert!(asset.contains("immutable"));
        }
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}

/// M10's exit: the end of a set's last variant goes on into the next set,
/// the cosplayer's next, then the next cosplayer's first; the last set
/// goes back to its page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_set_goes_on_into_the_next() {
    let root = std::env::temp_dir().join(format!("koma-reader-sets-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("data")).unwrap();
    let lib = root.join("library");
    let small = |s| koma_fixtures::png::page(30, 45, s);
    book(
        &lib.join("cosplay/Mirelle/Summer Beach/Sailor.zip"),
        &[small(1)],
        None,
    );
    book(
        &lib.join("cosplay/Mirelle/Summer Beach/Swimsuit.zip"),
        &[small(2)],
        None,
    );
    book(
        &lib.join("cosplay/Mirelle/Winter Fair/Coat.zip"),
        &[small(3), small(4)],
        None,
    );
    book(&lib.join("cosplay/Nyx/Autumn/Leaf.zip"), &[small(5)], None);
    book(&lib.join("cosplay/Nyx/Autumn/Rain.zip"), &[small(6)], None);
    let paths = koma::cli::Paths {
        library: lib,
        data: root.join("data"),
    };
    let mut c = Catalog::open(&paths.data.join("koma.db")).unwrap();
    koma::scan::scan(&paths.library, &paths.data, &mut c).unwrap();
    let id = |end: &str| {
        c.series()
            .unwrap()
            .iter()
            .flat_map(|s| c.books(s.id).unwrap())
            .find(|b| b.path.ends_with(end))
            .unwrap_or_else(|| panic!("no book {end}"))
            .id
    };
    let (sailor, swimsuit, winter, leaf, rain) = (
        id("Sailor.zip"),
        id("Swimsuit.zip"),
        id("Winter Fair/Coat.zip"),
        id("Leaf.zip"),
        id("Rain.zip"),
    );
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
        let start = |to: i64| format!("<a class=\"btn light big\" href=\"/r/{to}/1\" data-start>");
        // A variant: the set's next one, as before.
        let (_, end) = get(addr, &format!("/r/{sailor}/end"));
        assert!(end.contains(&start(swimsuit)), "{end}");
        // The set's last variant: the cosplayer's next set.
        let (_, end) = get(addr, &format!("/r/{swimsuit}/end"));
        assert!(end.contains(&start(winter)), "{end}");
        assert!(end.contains("<h1>Winter Fair</h1>"), "{end}");
        assert!(end.contains("Next set · Mirelle · 2 pages"), "{end}");
        // The cosplayer's last set: the next cosplayer's first, its variant named.
        let (_, end) = get(addr, &format!("/r/{winter}/end"));
        assert!(end.contains(&start(leaf)), "{end}");
        assert!(end.contains("<h1>Autumn · Leaf</h1>"), "{end}");
        assert!(end.contains("Next set · Nyx"), "{end}");
        // The library's last set: back to its page.
        let (_, end) = get(addr, &format!("/r/{rain}/end"));
        assert!(!end.contains("Next set"), "{end}");
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = fs::remove_dir_all(&root);
}
