//! The pieces with a structure of their own (assets/ui/components.css):
//! empty and error states, and the note after a change. Buttons, pills,
//! chips, bars and sheets are classes, written where they are used.

use maud::{Markup, PreEscaped, html};

use super::icons::{Icon, icon};

/// A state's tone (docs/UI/states/States.html): blue nothing yet, green
/// all done, amber something to retry, red wrong or not allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Nothing,
    Done,
    Retry,
    Wrong,
}

impl Tone {
    fn class(self) -> &'static str {
        match self {
            Tone::Nothing => "state",
            Tone::Done => "state ok",
            Tone::Retry => "state warn",
            Tone::Wrong => "state danger",
        }
    }
}

/// An empty or error state.
pub struct State<'a> {
    pub tone: Tone,
    /// Where it appears, as the small capitals: "Library · nothing yet".
    pub place: &'a str,
    pub icon: Icon,
    pub title: &'a str,
    /// A sentence or two.
    pub text: Markup,
    /// The next step: buttons or links.
    pub next: Markup,
}

/// A name that may be too long for its place: kept to one line and cut
/// with "…", and the script (assets/ui/shell.js) slides the rest into view
/// (always in a button or the breadcrumb, on hover elsewhere).
pub fn fit(text: &str) -> Markup {
    html! { span class="fit" title=(text) { span { (text) } } }
}

pub fn state(s: State<'_>) -> Markup {
    html! {
        section class=(s.tone.class()) {
            p class="eyebrow" { (s.place) }
            span class="state-icon" { (icon(s.icon)) }
            h2 { (s.title) }
            p { (s.text) }
            div class="row" { (s.next) }
        }
    }
}

/// A warning above a page's content; `html` is HTML.
pub fn warning(html: Option<&str>) -> Markup {
    html! {
        @if let Some(n) = html {
            div class="note warn" role="status" {
                (icon(Icon::TriangleAlert))
                span class="grow" { (PreEscaped(n)) }
            }
        }
    }
}

/// The note on the page a change was made from, with its Undo (a form
/// that posts `undo` to `action`), if it can be undone.
pub fn done_note(text: &str, undo: Option<(&str, &str)>) -> Markup {
    html! {
        div class="note" role="status" {
            (icon(Icon::Check))
            span class="grow" { (text) }
            @if let Some((action, change)) = undo {
                form method="post" action=(action) {
                    input type="hidden" name="undo" value=(change);
                    button type="submit" { "Undo" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_has_its_tone_and_next_step() {
        let s = state(State {
            tone: Tone::Retry,
            place: "Reader · page failed",
            icon: Icon::FileText,
            title: "Page 12 didn’t load",
            text: html! { "The rest of " i { "Starfall" } " is fine." },
            next: html! { a class="btn primary" href="?" { "Try again" } },
        })
        .into_string();
        assert!(
            s.starts_with(
                "<section class=\"state warn\"><p class=\"eyebrow\">Reader · page failed</p>"
            ),
            "{s}"
        );
        assert!(
            s.contains("<h2>Page 12 didn’t load</h2><p>The rest of <i>Starfall</i> is fine.</p>"),
            "{s}"
        );
        assert!(s.ends_with("<div class=\"row\"><a class=\"btn primary\" href=\"?\">Try again</a></div></section>"), "{s}");
    }

    #[test]
    fn a_note_undoes_its_change() {
        let n = done_note(
            "Marked volumes 5 and 6 as read.",
            Some(("/jobs/undo", "41")),
        )
        .into_string();
        assert!(
            n.contains("<span class=\"grow\">Marked volumes 5 and 6 as read.</span>"),
            "{n}"
        );
        assert!(n.contains("action=\"/jobs/undo\""), "{n}");
        assert!(n.contains("name=\"undo\" value=\"41\""), "{n}");
        assert!(!done_note("Saved.", None).into_string().contains("<form"));
    }
}
