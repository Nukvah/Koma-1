//! The UI's static files: its stylesheet, scripts and fonts, each at a URL
//! named by its content (`/a/<name>.<hash>.<ext>`), so they are cached for
//! good and a new version gets a new URL.

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::LazyLock;

use maud::{Markup, PreEscaped, html};

/// The token stylesheet: the six themes and what every theme shares.
pub const TOKENS_CSS: &str = include_str!("../../assets/ui/tokens.css");

/// What every new page starts from: resets, the body, icons.
pub const BASE_CSS: &str = include_str!("../../assets/ui/base.css");

/// The shell's stylesheet: sidebar, top bar, account menu, theme picker.
pub const SHELL_CSS: &str = include_str!("../../assets/ui/shell.css");

/// The pieces every screen is made of: buttons, pills, chips, cards,
/// sheets, the floating action bar, notes and the empty and error states.
pub const COMPONENTS_CSS: &str = include_str!("../../assets/ui/components.css");

/// The pages before the library: sign in, first start, a sign-in link.
pub const GATE_CSS: &str = include_str!("../../assets/ui/gate.css");

/// The library: grid, table, covers, the sidebar's ingest card.
pub const LIBRARY_CSS: &str = include_str!("../../assets/ui/library.css");

/// The library's script: the grid that scrolls on, the sort menu.
pub const LIBRARY_JS: &str = include_str!("../../assets/ui/library.js");

/// The series page: banner, volumes, select mode.
pub const SERIES_CSS: &str = include_str!("../../assets/ui/series.css");

/// The series page's script: what is picked in select mode, R to read on.
pub const SERIES_JS: &str = include_str!("../../assets/ui/series.js");

/// The readers: pictures, the end of a volume, EPUB.
pub const READER_CSS: &str = include_str!("../../assets/ui/reader.css");

/// The picture reader's script: pages turned in place, the bars, the
/// scrubber, thumbnails, settings, zoom.
pub const READER_JS: &str = include_str!("../../assets/ui/reader.js");

/// The end of a volume's script: its keys.
pub const END_JS: &str = include_str!("../../assets/ui/end.js");

/// The EPUB reader's script: text settings, how far, the position.
pub const EPUB_JS: &str = include_str!("../../assets/ui/epub.js");

/// Search: the quick search panel and the results page.
pub const SEARCH_CSS: &str = include_str!("../../assets/ui/search.css");

/// The quick search panel's script: `/` from anywhere, results as you
/// type, the keys.
pub const SEARCH_JS: &str = include_str!("../../assets/ui/search.js");

/// Settings and the admin's pages.
pub const SETTINGS_CSS: &str = include_str!("../../assets/ui/settings.css");

/// The settings pages' script: jobs live, Copy, a choice saved at once.
pub const SETTINGS_JS: &str = include_str!("../../assets/ui/settings.js");

/// The organise flows and adding files: Move, naming, fix-up, details, the drop.
pub const ORGANISE_CSS: &str = include_str!("../../assets/ui/organise.css");

/// The organise flows' script: a plan updated as the choice changes, what
/// is ticked counted, the fields changed marked, lists as chips.
pub const ORGANISE_JS: &str = include_str!("../../assets/ui/organise.js");

/// Adding files: reading the drop, the review, sending with Pause.
pub const ADD_JS: &str = include_str!("../../assets/ui/add.js");

/// The updates page's script: an update's download, and its installation.
pub const UPDATES_JS: &str = include_str!("../../assets/ui/updates.js");

/// The passkey script: signing in with one, adding one, and bringing what
/// this browser kept before accounts along with the sign-in form. Every
/// form works without it; passkeys need it.
pub const ACCOUNT_JS: &str = include_str!("../../assets/ui/account.js");

/// The shell's script: `/` to search, the theme picker, the drawer.
pub const SHELL_JS: &str = include_str!("../../assets/ui/shell.js");

/// A font file: its family, style, the characters it has, and its bytes.
pub struct Font {
    pub family: &'static str,
    pub style: &'static str,
    pub unicode_range: &'static str,
    /// Its file name in assets/ui/fonts.
    pub file: &'static str,
    pub bytes: &'static [u8],
}

// The character ranges of each subset, as the fonts were cut
// (Fontsource's variable fonts, weights 100 to 900).
const LATIN: &str = "U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,\
    U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD";
const LATIN_EXT: &str = "U+0100-02BA,U+02BD-02C5,U+02C7-02CC,U+02CE-02D7,U+02DD-02FF,U+0304,\
    U+0308,U+0329,U+1D00-1DBF,U+1E00-1E9F,U+1EF2-1EFF,U+2020,U+20A0-20AB,U+20AD-20C0,U+2113,\
    U+2C60-2C7F,U+A720-A7FF";
const CYRILLIC: &str = "U+0301,U+0400-045F,U+0490-0491,U+04B0-04B1,U+2116";
const CYRILLIC_EXT: &str = "U+0460-052F,U+1C80-1C8A,U+20B4,U+2DE0-2DFF,U+A640-A69F,U+FE2E-FE2F";
const GREEK: &str = "U+0370-0377,U+037A-037F,U+0384-038A,U+038C,U+038E-03A1,U+03A3-03FF";
const GREEK_EXT: &str = "U+1F00-1FFF";
const VIETNAMESE: &str = "U+0102-0103,U+0110-0111,U+0128-0129,U+0168-0169,U+01A0-01A1,\
    U+01AF-01B0,U+0300-0301,U+0303-0304,U+0308-0309,U+0323,U+0329,U+1EA0-1EF9,U+20AB";

macro_rules! font {
    ($family:literal, $style:literal, $range:ident, $file:literal) => {
        Font {
            family: $family,
            style: $style,
            unicode_range: $range,
            file: $file,
            bytes: include_bytes!(concat!("../../assets/ui/fonts/", $file)),
        }
    };
}

/// Inter Tight (the interface), Literata (EPUB text, with its italics) and
/// JetBrains Mono (paths and file names), all under the SIL Open Font
/// License (assets/ui/fonts/OFL-*.txt). A browser downloads only the
/// subsets a page's text needs.
pub static FONTS: &[Font] = &[
    font!(
        "Inter Tight",
        "normal",
        LATIN,
        "inter-tight-latin-wght-normal.woff2"
    ),
    font!(
        "Inter Tight",
        "normal",
        LATIN_EXT,
        "inter-tight-latin-ext-wght-normal.woff2"
    ),
    font!(
        "Inter Tight",
        "normal",
        CYRILLIC,
        "inter-tight-cyrillic-wght-normal.woff2"
    ),
    font!(
        "Inter Tight",
        "normal",
        CYRILLIC_EXT,
        "inter-tight-cyrillic-ext-wght-normal.woff2"
    ),
    font!(
        "Inter Tight",
        "normal",
        GREEK,
        "inter-tight-greek-wght-normal.woff2"
    ),
    font!(
        "Inter Tight",
        "normal",
        GREEK_EXT,
        "inter-tight-greek-ext-wght-normal.woff2"
    ),
    font!(
        "Inter Tight",
        "normal",
        VIETNAMESE,
        "inter-tight-vietnamese-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "normal",
        LATIN,
        "literata-latin-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "normal",
        LATIN_EXT,
        "literata-latin-ext-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "normal",
        CYRILLIC,
        "literata-cyrillic-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "normal",
        CYRILLIC_EXT,
        "literata-cyrillic-ext-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "normal",
        GREEK,
        "literata-greek-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "normal",
        GREEK_EXT,
        "literata-greek-ext-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "normal",
        VIETNAMESE,
        "literata-vietnamese-wght-normal.woff2"
    ),
    font!(
        "Literata",
        "italic",
        LATIN,
        "literata-latin-wght-italic.woff2"
    ),
    font!(
        "Literata",
        "italic",
        LATIN_EXT,
        "literata-latin-ext-wght-italic.woff2"
    ),
    font!(
        "Literata",
        "italic",
        CYRILLIC,
        "literata-cyrillic-wght-italic.woff2"
    ),
    font!(
        "Literata",
        "italic",
        CYRILLIC_EXT,
        "literata-cyrillic-ext-wght-italic.woff2"
    ),
    font!(
        "Literata",
        "italic",
        GREEK,
        "literata-greek-wght-italic.woff2"
    ),
    font!(
        "Literata",
        "italic",
        GREEK_EXT,
        "literata-greek-ext-wght-italic.woff2"
    ),
    font!(
        "Literata",
        "italic",
        VIETNAMESE,
        "literata-vietnamese-wght-italic.woff2"
    ),
    font!(
        "JetBrains Mono",
        "normal",
        LATIN,
        "jetbrains-mono-latin-wght-normal.woff2"
    ),
    font!(
        "JetBrains Mono",
        "normal",
        LATIN_EXT,
        "jetbrains-mono-latin-ext-wght-normal.woff2"
    ),
    font!(
        "JetBrains Mono",
        "normal",
        CYRILLIC,
        "jetbrains-mono-cyrillic-wght-normal.woff2"
    ),
    font!(
        "JetBrains Mono",
        "normal",
        CYRILLIC_EXT,
        "jetbrains-mono-cyrillic-ext-wght-normal.woff2"
    ),
    font!(
        "JetBrains Mono",
        "normal",
        GREEK,
        "jetbrains-mono-greek-wght-normal.woff2"
    ),
    font!(
        "JetBrains Mono",
        "normal",
        VIETNAMESE,
        "jetbrains-mono-vietnamese-wght-normal.woff2"
    ),
];

/// A static file: its URL, type and bytes.
pub struct Asset {
    pub url: String,
    pub content_type: &'static str,
    pub body: &'static [u8],
}

fn named(stem: &str, ext: &str, bytes: &[u8]) -> String {
    let hex = blake3::hash(bytes).to_hex();
    format!("/a/{stem}.{}.{ext}", &hex[..16])
}

/// A font's URL.
pub fn font_url(font: &Font) -> String {
    let stem = font.file.strip_suffix(".woff2").unwrap_or(font.file);
    named(stem, "woff2", font.bytes)
}

/// The stylesheet: the fonts' @font-face rules, the tokens, the base, the
/// shell, the components, the pages before the library, the library and
/// the series page.
static CSS: LazyLock<String> = LazyLock::new(|| {
    let mut css = String::with_capacity(TOKENS_CSS.len() + BASE_CSS.len() + 8192);
    for f in FONTS {
        let _ = writeln!(
            css,
            "@font-face{{font-family:\"{}\";font-style:{};font-weight:100 900;\
             font-display:swap;src:url({}) format(\"woff2\");unicode-range:{}}}",
            f.family,
            f.style,
            font_url(f),
            f.unicode_range
        );
    }
    css.push_str(TOKENS_CSS);
    css.push_str(BASE_CSS);
    css.push_str(SHELL_CSS);
    css.push_str(COMPONENTS_CSS);
    css.push_str(GATE_CSS);
    css.push_str(LIBRARY_CSS);
    css.push_str(SERIES_CSS);
    css.push_str(SEARCH_CSS);
    css.push_str(SETTINGS_CSS);
    css.push_str(ORGANISE_CSS);
    css.push_str(READER_CSS);
    css
});

static CSS_URL: LazyLock<String> = LazyLock::new(|| named("ui", "css", CSS.as_bytes()));

/// The stylesheet's URL.
pub fn css_url() -> &'static str {
    &CSS_URL
}

static SHELL_JS_URL: LazyLock<String> = LazyLock::new(|| named("shell", "js", SHELL_JS.as_bytes()));

/// The shell's script's URL.
pub fn shell_js_url() -> &'static str {
    &SHELL_JS_URL
}

static LIBRARY_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("library", "js", LIBRARY_JS.as_bytes()));

/// The library's script's URL.
pub fn library_js_url() -> &'static str {
    &LIBRARY_JS_URL
}

static SERIES_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("series", "js", SERIES_JS.as_bytes()));

/// The series page's script's URL.
pub fn series_js_url() -> &'static str {
    &SERIES_JS_URL
}

static READER_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("reader", "js", READER_JS.as_bytes()));

/// The picture reader's script's URL.
pub fn reader_js_url() -> &'static str {
    &READER_JS_URL
}

static SEARCH_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("search", "js", SEARCH_JS.as_bytes()));

/// The quick search panel's script's URL.
pub fn search_js_url() -> &'static str {
    &SEARCH_JS_URL
}

static END_JS_URL: LazyLock<String> = LazyLock::new(|| named("end", "js", END_JS.as_bytes()));

/// The end of a volume's script's URL.
pub fn end_js_url() -> &'static str {
    &END_JS_URL
}

static EPUB_JS_URL: LazyLock<String> = LazyLock::new(|| named("epub", "js", EPUB_JS.as_bytes()));

/// The EPUB reader's script's URL.
pub fn epub_js_url() -> &'static str {
    &EPUB_JS_URL
}

static SETTINGS_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("settings", "js", SETTINGS_JS.as_bytes()));

/// The settings pages' script's URL.
pub fn settings_js_url() -> &'static str {
    &SETTINGS_JS_URL
}

static ORGANISE_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("organise", "js", ORGANISE_JS.as_bytes()));

/// The organise flows' script's URL.
pub fn organise_js_url() -> &'static str {
    &ORGANISE_JS_URL
}

static ADD_JS_URL: LazyLock<String> = LazyLock::new(|| named("add", "js", ADD_JS.as_bytes()));

/// The add-files script's URL.
pub fn add_js_url() -> &'static str {
    &ADD_JS_URL
}

static ACCOUNT_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("account", "js", ACCOUNT_JS.as_bytes()));

static UPDATES_JS_URL: LazyLock<String> =
    LazyLock::new(|| named("updates", "js", UPDATES_JS.as_bytes()));

/// The updates page's script's URL.
pub fn updates_js_url() -> &'static str {
    &UPDATES_JS_URL
}

/// The passkey script's URL.
pub fn account_js_url() -> &'static str {
    &ACCOUNT_JS_URL
}

/// The fonts a page asks for before its stylesheet has said so: the
/// interface's Latin, which almost every page shows at once. Named once:
/// hashing a font on every page was most of a page's time.
static PRELOADS: LazyLock<Vec<String>> = LazyLock::new(|| {
    FONTS
        .iter()
        .filter(|f| f.file == "inter-tight-latin-wght-normal.woff2")
        .map(font_url)
        .collect()
});

pub fn preloads() -> impl Iterator<Item = &'static str> {
    PRELOADS.iter().map(String::as_str)
}

/// Koma-1's icon (assets/brand): a comic page of three panels, on nothing,
/// for a browser's tab.
const ICON_SVG: &str = include_str!("../../assets/brand/icon.svg");
/// The same for browsers without SVG icons, and for Windows: 16 to 256
/// pixels, the smallest with wider gaps between the panels.
const ICON_ICO: &[u8] = include_bytes!("../../assets/brand/koma.ico");
// On the dark of the reader, with a margin: a phone cuts the icon to its
// own shape.
const ICON_180: &[u8] = include_bytes!("../../assets/brand/app-180.png");
const ICON_192: &[u8] = include_bytes!("../../assets/brand/app-192.png");
const ICON_512: &[u8] = include_bytes!("../../assets/brand/app-512.png");
static ICON_SVG_URL: LazyLock<String> = LazyLock::new(|| named("icon", "svg", ICON_SVG.as_bytes()));
static ICON_ICO_URL: LazyLock<String> = LazyLock::new(|| named("icon", "ico", ICON_ICO));
static ICON_180_URL: LazyLock<String> = LazyLock::new(|| named("icon-180", "png", ICON_180));
static ICON_192_URL: LazyLock<String> = LazyLock::new(|| named("icon-192", "png", ICON_192));
static ICON_512_URL: LazyLock<String> = LazyLock::new(|| named("icon-512", "png", ICON_512));

/// The icon in the page itself, beside the name: there with the first
/// paint, no request of its own. The name says it to a screen reader.
pub fn mark() -> Markup {
    html! { i class="mark" aria-hidden="true" { (PreEscaped(ICON_SVG)) } }
}

/// The icon a browser's tab shows.
pub fn icon_svg_url() -> &'static str {
    &ICON_SVG_URL
}

/// The icon a browser's tab shows where SVG icons are not known.
pub fn icon_ico_url() -> &'static str {
    &ICON_ICO_URL
}

/// The icon a phone's Home Screen shows (Apple's size).
pub fn touch_icon_url() -> &'static str {
    &ICON_180_URL
}

/// The web app manifest: added to a Home Screen, Koma-1 opens without the
/// browser's bars (fullscreen where the phone allows it, else standalone).
static MANIFEST: LazyLock<String> = LazyLock::new(|| {
    serde_json::json!({
        "name": "Koma-1",
        "short_name": "Koma-1",
        "start_url": "/",
        "scope": "/",
        "display": "standalone",
        "display_override": ["fullscreen", "standalone"],
        "background_color": "#0B0C10",
        "theme_color": "#0B0C10",
        "icons": [
            { "src": &*ICON_192_URL, "sizes": "192x192", "type": "image/png" },
            { "src": &*ICON_512_URL, "sizes": "512x512", "type": "image/png" },
            { "src": &*ICON_512_URL, "sizes": "512x512", "type": "image/png", "purpose": "maskable" },
        ],
    })
    .to_string()
});
static MANIFEST_URL: LazyLock<String> =
    LazyLock::new(|| named("app", "webmanifest", MANIFEST.as_bytes()));

/// The web app manifest's URL.
pub fn manifest_url() -> &'static str {
    &MANIFEST_URL
}

static ASSETS: LazyLock<HashMap<String, Asset>> = LazyLock::new(|| {
    let css = Asset {
        url: css_url().to_owned(),
        content_type: "text/css; charset=utf-8",
        body: CSS.as_bytes(),
    };
    let fonts = FONTS.iter().map(|f| Asset {
        url: font_url(f),
        content_type: "font/woff2",
        body: f.bytes,
    });
    let js = Asset {
        url: shell_js_url().to_owned(),
        content_type: "text/javascript; charset=utf-8",
        body: SHELL_JS.as_bytes(),
    };
    let library = Asset {
        url: library_js_url().to_owned(),
        content_type: "text/javascript; charset=utf-8",
        body: LIBRARY_JS.as_bytes(),
    };
    let series = Asset {
        url: series_js_url().to_owned(),
        content_type: "text/javascript; charset=utf-8",
        body: SERIES_JS.as_bytes(),
    };
    let script = |url: &str, body: &'static str| Asset {
        url: url.to_owned(),
        content_type: "text/javascript; charset=utf-8",
        body: body.as_bytes(),
    };
    [
        css,
        js,
        library,
        series,
        script(reader_js_url(), READER_JS),
        script(end_js_url(), END_JS),
        script(search_js_url(), SEARCH_JS),
        script(epub_js_url(), EPUB_JS),
        script(settings_js_url(), SETTINGS_JS),
        script(organise_js_url(), ORGANISE_JS),
        script(add_js_url(), ADD_JS),
        script(account_js_url(), ACCOUNT_JS),
        script(updates_js_url(), UPDATES_JS),
        Asset {
            url: manifest_url().to_owned(),
            content_type: "application/manifest+json",
            body: MANIFEST.as_bytes(),
        },
        Asset {
            url: ICON_SVG_URL.clone(),
            content_type: "image/svg+xml",
            body: ICON_SVG.as_bytes(),
        },
        Asset {
            url: ICON_ICO_URL.clone(),
            content_type: "image/x-icon",
            body: ICON_ICO,
        },
        Asset {
            url: ICON_180_URL.clone(),
            content_type: "image/png",
            body: ICON_180,
        },
        Asset {
            url: ICON_192_URL.clone(),
            content_type: "image/png",
            body: ICON_192,
        },
        Asset {
            url: ICON_512_URL.clone(),
            content_type: "image/png",
            body: ICON_512,
        },
    ]
    .into_iter()
    .chain(fonts)
    .map(|a| (a.url.clone(), a))
    .collect()
});

/// The file served at `url`, if it is one of the new UI's.
pub fn get(url: &str) -> Option<&'static Asset> {
    ASSETS.get(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Theme;

    #[test]
    fn every_file_is_served_at_its_own_url() {
        assert_eq!(get(css_url()).unwrap().body, CSS.as_bytes());
        for f in FONTS {
            let a = get(&font_url(f)).unwrap();
            assert_eq!(a.body, f.bytes);
            assert_eq!(a.content_type, "font/woff2");
            assert!(f.bytes.starts_with(b"wOF2"), "{}", f.file);
        }
        assert_eq!(get(shell_js_url()).unwrap().body, SHELL_JS.as_bytes());
        assert_eq!(get(library_js_url()).unwrap().body, LIBRARY_JS.as_bytes());
        assert_eq!(get(series_js_url()).unwrap().body, SERIES_JS.as_bytes());
        assert_eq!(get(reader_js_url()).unwrap().body, READER_JS.as_bytes());
        assert_eq!(get(end_js_url()).unwrap().body, END_JS.as_bytes());
        assert_eq!(get(epub_js_url()).unwrap().body, EPUB_JS.as_bytes());
        assert_eq!(get(search_js_url()).unwrap().body, SEARCH_JS.as_bytes());
        assert_eq!(get(settings_js_url()).unwrap().body, SETTINGS_JS.as_bytes());
        assert_eq!(get(organise_js_url()).unwrap().body, ORGANISE_JS.as_bytes());
        assert_eq!(get(add_js_url()).unwrap().body, ADD_JS.as_bytes());
        assert_eq!(get(account_js_url()).unwrap().body, ACCOUNT_JS.as_bytes());
        assert_eq!(get(updates_js_url()).unwrap().body, UPDATES_JS.as_bytes());
        assert_eq!(ASSETS.len(), FONTS.len() + 19);
        let m: serde_json::Value =
            serde_json::from_slice(get(manifest_url()).unwrap().body).unwrap();
        for icon in m["icons"].as_array().unwrap() {
            let png = get(icon["src"].as_str().unwrap()).unwrap();
            assert_eq!(png.content_type, "image/png");
            let size = image::load_from_memory(png.body).unwrap();
            assert_eq!(format!("{0}x{0}", size.width()), icon["sizes"]);
        }
        assert!(get(icon_svg_url()).unwrap().body.starts_with(b"<svg"));
        assert_eq!(
            get(icon_ico_url()).unwrap().body[..4],
            [0, 0, 1, 0],
            "an icon file"
        );
        assert!(get(touch_icon_url()).unwrap().body.starts_with(b"\x89PNG"));
        assert!(get("/a/ui.0000000000000000.css").is_none());
    }

    #[test]
    fn the_stylesheet_names_every_font_and_preloads_one() {
        for f in FONTS {
            assert!(CSS.contains(&font_url(f)), "{}", f.file);
        }
        let preloads: Vec<&str> = preloads().collect();
        assert_eq!(preloads.len(), 1);
        assert!(get(preloads[0]).is_some());
    }

    #[test]
    fn every_theme_sets_the_same_eight_properties() {
        const PROPERTIES: [&str; 8] = [
            "--bg:",
            "--surface:",
            "--raised:",
            "--line:",
            "--text:",
            "--dim:",
            "--accent:",
            "--on-accent:",
        ];
        for t in Theme::ALL {
            let start = TOKENS_CSS
                .find(&format!("[data-theme=\"{}\"]", t.name()))
                .unwrap_or_else(|| panic!("{} has no rule", t.name()));
            let rule = &TOKENS_CSS[start..];
            let rule = &rule[..rule.find('}').unwrap()];
            for p in PROPERTIES {
                assert_eq!(rule.matches(p).count(), 1, "{} {p}", t.name());
            }
        }
    }
}
