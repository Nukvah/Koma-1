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
