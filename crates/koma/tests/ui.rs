//! The new UI's files (milestone U): served at URLs named by their content,
//! with no account needed, and cached for good.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// The status, the head (lower case) and the body of a GET.
fn get(addr: SocketAddr, path: &str) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..end].to_vec())
        .unwrap()
        .to_ascii_lowercase();
    (head[9..12].parse().unwrap(), head, raw[end + 4..].to_vec())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_stylesheet_and_fonts_are_served_for_good() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let empty = std::env::temp_dir().join(format!("koma-ui-{}", std::process::id()));
    let state = koma::serve::AppState::new(&koma::cli::Paths {
        library: empty.join("library"),
        data: empty.join("data"),
    });
    let server = tokio::spawn(koma::serve::serve(listener, state, async {
        let _ = stopped.await;
    }));

    tokio::task::spawn_blocking(move || {
        let (status, head, body) = get(addr, koma::ui::assets::css_url());
        assert_eq!(status, 200);
        assert!(
            head.contains("content-type: text/css; charset=utf-8"),
            "{head}"
        );
        assert!(head.contains("cache-control: public, max-age=31536000, immutable"));
        let css = String::from_utf8(body).unwrap();
        assert!(css.contains("[data-theme=\"paper\"]"));

        for font in koma::ui::assets::FONTS {
            let url = koma::ui::assets::font_url(font);
            assert!(css.contains(&url), "{url}");
            let (status, head, body) = get(addr, &url);
            assert_eq!(status, 200, "{url}");
            assert!(head.contains("content-type: font/woff2"), "{head}");
            assert!(head.contains("immutable"), "{head}");
            assert_eq!(body, font.bytes, "{url}");
        }

        assert_eq!(get(addr, "/a/ui.0000000000000000.css").0, 404);
    })
    .await
    .unwrap();

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = std::fs::remove_dir_all(&empty);
}

/// A POST as the account the sign-in proxy names: status and head.
fn post(addr: SocketAddr, path: &str, user: &str, extra: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: koma.local:8080\r\nRemote-User: {user}\r\n\
         Origin: http://koma.local:8080\r\n{extra}\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();
    (text[9..12].parse().unwrap(), text)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_theme_is_kept_with_the_account() {
    let root = std::env::temp_dir().join(format!("koma-ui-theme-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = koma::cli::Paths {
        library: root.join("library"),
        data: root.join("data"),
    };
    std::fs::create_dir_all(&paths.library).unwrap();
    let state = koma::serve::AppState::with_auth(
        &paths,
        koma::auth::Config::parse(Some("Remote-User"), Some("127.0.0.0/8")).unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(koma::serve::serve(listener, state, async {
        let _ = stopped.await;
    }));
    let db = paths.data.join("accounts.db");

    tokio::task::spawn_blocking(move || {
        let theme = |name: &str| {
            let a = koma::accounts::Accounts::open(&db).unwrap();
            let m = a.by_name(name).unwrap().unwrap();
            (m.theme, m.follow)
        };
        use koma::ui::Theme;

        // The shell's script: nothing comes back.
        let (status, _) = post(
            addr,
            "/theme",
            "mirelle",
            "X-Koma-Fetch: 1\r\n",
            "theme=ember&follow=1",
        );
        assert_eq!(status, 204);
        assert_eq!(theme("mirelle"), (Theme::Ember, true));

        // A plain form comes back to where it was, on this server only.
        let (status, head) = post(
            addr,
            "/theme",
            "mirelle",
            "",
            "theme=paper&back=%2Fl%2Fmanga%3Fpage%3D2",
        );
        assert_eq!(status, 303);
        assert!(head.contains("location: /l/manga?page=2"), "{head}");
        assert_eq!(theme("mirelle"), (Theme::Paper, false));
        let (_, head) = post(
            addr,
            "/theme",
            "mirelle",
            "",
            "theme=moss&back=https%3A%2F%2Fexample.com%2F",
        );
        assert!(head.contains("location: /\r\n"), "{head}");

        // An unknown theme keeps the one it has; one account's choice is its own.
        post(
            addr,
            "/theme",
            "mirelle",
            "X-Koma-Fetch: 1\r\n",
            "theme=neon",
        );
        assert_eq!(theme("mirelle"), (Theme::Moss, false));
        post(
            addr,
            "/theme",
            "bram",
            "X-Koma-Fetch: 1\r\n",
            "theme=sakura",
        );
        assert_eq!(theme("bram"), (Theme::Sakura, false));
        assert_eq!(theme("mirelle"), (Theme::Moss, false));
    })
    .await
    .unwrap();

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}
