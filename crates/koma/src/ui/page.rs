//! The document every new page is: `<html>` with its theme, the head that
//! makes it fast, and the page's own head and body.

use maud::{DOCTYPE, Markup, PreEscaped, html};

use super::{Theme, assets};

/// Links worth fetching before they are clicked: Chromium fetches a page
/// when the pointer rests on a link to it (`moderate`), so the click shows
/// it at once. Not what is not a page (downloads, page images, scripts and
/// styles, uploads, live events, takeouts), not what changes something
/// (sign out is a form, never a link), and not a link marked
/// `data-no-prefetch`. Other browsers ignore it.
pub const SPECULATION_RULES: &str = r#"{"prefetch":[{"where":{"and":[
{"href_matches":"/*"},
{"not":{"href_matches":["/a/*","/b/*","/d/*","/e/*","/p/*","/v/*","/up/*","/takeout/*","/jobs/events","/signout","/healthz"]}},
{"not":{"selector_matches":"[data-no-prefetch],[download]"}}
]},"eagerness":"moderate"}]}"#;

/// A page: what it is called, the account's theme, and its own parts.
pub struct Doc<'a> {
    pub title: &'a str,
    pub theme: Theme,
    /// Follow the system's light and dark: Paper when it is light.
    pub follow: bool,
    /// The page's own stylesheets, scripts and preloads.
    pub head: Markup,
    pub body: Markup,
}

/// The whole document.
pub fn document(doc: Doc<'_>) -> Markup {
    frame(
        Frame {
            title: doc.title,
            theme: doc.theme,
            follow: doc.follow,
            head: doc.head,
            kept: None,
            edge: false,
            prefetch: true,
        },
        html! { body { (doc.body) } },
    )
}

/// A document whose `<body>` is the page's own (the readers': it carries
/// what the script needs to know).
pub struct Frame<'a> {
    pub title: &'a str,
    pub theme: Theme,
    pub follow: bool,
    pub head: Markup,
    /// What the account keeps for the page's script ([`crate::kept`]), a
    /// JSON object, as `data-kept` on `<html>`.
    pub kept: Option<&'a str>,
    /// The page reaches the screen's edges (`viewport-fit=cover`), under a
    /// notch and rounded corners, and keeps its own parts clear of them
    /// (the picture reader, edge to edge in fullscreen).
    pub edge: bool,
    /// The rules that fetch a page when the pointer rests on a link to it.
    /// A page whose security policy allows no inline script (an EPUB
    /// chapter) goes without.
    pub prefetch: bool,
}

/// The document around `body`, which is the whole `<body>` element.
pub fn frame(f: Frame<'_>, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" data-theme=(f.theme.name()) data-follow[f.follow] data-kept=[f.kept] {
            head {
                meta charset="utf-8";
                @if f.edge {
                    meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover";
                } @else {
                    meta name="viewport" content="width=device-width,initial-scale=1";
                }
                meta name="color-scheme" content="dark light";
                link rel="icon" href=(assets::icon_ico_url()) sizes="32x32";
                link rel="icon" href=(assets::icon_svg_url()) type="image/svg+xml";
                // Added to a Home Screen: an app of its own, no browser bars.
                link rel="manifest" href=(assets::manifest_url());
                link rel="apple-touch-icon" href=(assets::touch_icon_url());
                meta name="mobile-web-app-capable" content="yes";
                meta name="apple-mobile-web-app-capable" content="yes";
                meta name="apple-mobile-web-app-title" content="Koma-1";
                meta name="theme-color" content="#0B0C10";
                title { (f.title) }
                @for url in assets::preloads() {
                    link rel="preload" href=(url) as="font" type="font/woff2" crossorigin;
                }
                link rel="stylesheet" href=(assets::css_url());
                @if f.prefetch {
                    script type="speculationrules" { (PreEscaped(SPECULATION_RULES)) }
                }
                (f.head)
            }
            (body)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(theme: Theme, follow: bool) -> String {
        document(Doc {
            title: "Starfall <1>",
            theme,
            follow,
            head: html! {},
            body: html! { main { "Moonforge" } },
        })
        .into_string()
    }

    #[test]
    fn the_theme_is_written_into_the_page() {
        let p = page(Theme::Ember, false);
        assert!(
            p.starts_with("<!DOCTYPE html><html lang=\"en\" data-theme=\"ember\">"),
            "{p}"
        );
        let p = page(Theme::Moss, true);
        assert!(p.contains("data-theme=\"moss\" data-follow>"), "{p}");
    }

    #[test]
    fn the_head_preloads_styles_and_prefetches() {
        let p = page(Theme::default(), false);
        assert!(p.contains("<title>Starfall &lt;1&gt;</title>"), "{p}");
        assert!(
            p.contains(&format!("href=\"{}\"", assets::css_url())),
            "{p}"
        );
        assert!(p.contains("rel=\"preload\""), "{p}");
        for url in [assets::icon_ico_url(), assets::icon_svg_url()] {
            assert!(
                p.contains(&format!("<link rel=\"icon\" href=\"{url}\"")),
                "{p}"
            );
        }
        assert!(
            p.contains("<script type=\"speculationrules\">{\"prefetch\""),
            "{p}"
        );
        assert!(
            p.ends_with("<body><main>Moonforge</main></body></html>"),
            "{p}"
        );
    }

    #[test]
    fn the_speculation_rules_are_json() {
        let rules: serde_json::Value = serde_json::from_str(SPECULATION_RULES).unwrap();
        assert_eq!(rules["prefetch"][0]["eagerness"], "moderate");
    }
}
