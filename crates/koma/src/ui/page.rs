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
{"not":{"href_matches":["/a/*","/b/*","/d/*","/e/*","/p/*","/up/*","/takeout/*","/jobs/events","/signout","/healthz"]}},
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
    html! {
        (DOCTYPE)
        html lang="en" data-theme=(doc.theme.name()) data-follow[doc.follow] {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width,initial-scale=1";
                meta name="color-scheme" content="dark light";
                title { (doc.title) }
                @for url in assets::preloads() {
                    link rel="preload" href=(url) as="font" type="font/woff2" crossorigin;
                }
                link rel="stylesheet" href=(assets::css_url());
                script type="speculationrules" { (PreEscaped(SPECULATION_RULES)) }
                (doc.head)
            }
            body { (doc.body) }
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
