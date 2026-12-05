//! Icons: Lucide's (ISC licence, assets/ui/icons/LICENSE), only those the
//! screens use, written into the page as inline SVG (no request, no font
//! to wait for). Their stroke is set by the `.i` rule in assets/ui/base.css.
//! To add one, copy its file from the `lucide-static` package into
//! assets/ui/icons and name it below.

use std::sync::LazyLock;

use maud::{Markup, PreEscaped, html};

macro_rules! icons {
    ($($variant:ident => $file:literal,)*) => {
        /// An icon, by what it shows.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            /// Every icon.
            pub const ALL: &[Icon] = &[$(Icon::$variant,)*];

            /// Its Lucide name.
            pub fn name(self) -> &'static str {
                match self {
                    $(Icon::$variant => $file,)*
                }
            }

            fn source(self) -> &'static str {
                match self {
                    $(Icon::$variant => include_str!(concat!("../../assets/ui/icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    ArrowDownToLine => "arrow-down-to-line",
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    ArrowUpToLine => "arrow-up-to-line",
    BookOpen => "book-open",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    CircleAlert => "circle-alert",
    CircleCheck => "circle-check",
    Clock => "clock",
    CloudOff => "cloud-off",
    Copy => "copy",
    Download => "download",
    Ellipsis => "ellipsis",
    FileText => "file-text",
    Folder => "folder",
    FolderInput => "folder-input",
    Hash => "hash",
    History => "history",
    Images => "images",
    Info => "info",
    KeyRound => "key-round",
    Laptop => "laptop",
    Layers => "layers",
    LayoutGrid => "layout-grid",
    Library => "library",
    List => "list",
    ListOrdered => "list-ordered",
    Lock => "lock",
    LogOut => "log-out",
    Maximize => "maximize",
    Maximize2 => "maximize-2",
    Menu => "menu",
    Minimize => "minimize",
    Minimize2 => "minimize-2",
    Moon => "moon",
    Pause => "pause",
    Pencil => "pencil",
    Play => "play",
    Plus => "plus",
    Repeat => "repeat",
    RotateCcw => "rotate-ccw",
    Search => "search",
    Settings => "settings-2",
    SlidersHorizontal => "sliders-horizontal",
    Smartphone => "smartphone",
    Sun => "sun",
    Trash => "trash-2",
    TriangleAlert => "triangle-alert",
    Type => "type",
    Undo => "undo-2",
    Upload => "upload",
    User => "user",
    Users => "users",
    Volume => "volume-2",
    VolumeOff => "volume-x",
    X => "x",
}

/// Each icon's shapes: what is inside its `<svg>`, on one line.
static SHAPES: LazyLock<Vec<String>> = LazyLock::new(|| {
    Icon::ALL
        .iter()
        .map(|i| {
            let s = i.source();
            let open = s
                .find("<svg")
                .and_then(|at| s[at..].find('>').map(|end| at + end + 1));
            let close = s.rfind("</svg>");
            let inner = match (open, close) {
                (Some(open), Some(close)) if open <= close => &s[open..close],
                _ => "",
            };
            inner.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect()
});

impl Icon {
    fn shapes(self) -> &'static str {
        let at = Icon::ALL.iter().position(|i| *i == self).unwrap_or(0);
        &SHAPES[at]
    }
}

/// The icon as inline SVG, hidden from screen readers: the control it sits
/// in says what it does.
pub fn icon(i: Icon) -> Markup {
    html! {
        svg class="i" viewBox="0 0 24 24" aria-hidden="true" {
            (PreEscaped(i.shapes()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_shapes_and_nothing_else() {
        for &i in Icon::ALL {
            let s = i.shapes();
            assert!(s.starts_with('<'), "{}: {s}", i.name());
            assert!(
                !s.contains("<svg") && !s.contains("<script"),
                "{}",
                i.name()
            );
            assert!(!s.contains('\n'), "{}", i.name());
        }
    }

    #[test]
    fn an_icon_is_inline_svg() {
        let svg = icon(Icon::Search).into_string();
        assert!(
            svg.starts_with("<svg class=\"i\" viewBox=\"0 0 24 24\" aria-hidden=\"true\"><path"),
            "{svg}"
        );
        assert!(svg.ends_with("</svg>"), "{svg}");
    }
}
