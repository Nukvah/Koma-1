//! The colour themes (docs/UI/README.md, "Colour themes").

/// A colour theme: one `data-theme` on `<html>`, the same eight custom
/// properties each (assets/ui/tokens.css).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Afterglow,
    Ember,
    Moss,
    Sakura,
    /// Ink black, for OLED screens.
    Ink,
    /// The light one, and what "follow the system" uses when it is light.
    Paper,
}

impl Theme {
    /// Every theme, in the picker's order.
    pub const ALL: [Theme; 6] = [
        Theme::Afterglow,
        Theme::Ember,
        Theme::Moss,
        Theme::Sakura,
        Theme::Ink,
        Theme::Paper,
    ];

    /// Its `data-theme` value, and how it is kept.
    pub fn name(self) -> &'static str {
        match self {
            Theme::Afterglow => "afterglow",
            Theme::Ember => "ember",
            Theme::Moss => "moss",
            Theme::Sakura => "sakura",
            Theme::Ink => "ink",
            Theme::Paper => "paper",
        }
    }

    /// What the picker calls it.
    pub fn label(self) -> &'static str {
        match self {
            Theme::Afterglow => "Afterglow",
            Theme::Ember => "Ember",
            Theme::Moss => "Moss",
            Theme::Sakura => "Sakura",
            Theme::Ink => "Ink black",
            Theme::Paper => "Paper",
        }
    }

    /// The theme named `name`, if there is one.
    pub fn parse(name: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_both_ways() {
        for t in Theme::ALL {
            assert_eq!(Theme::parse(t.name()), Some(t));
        }
        assert_eq!(Theme::parse("Afterglow"), None);
        assert_eq!(Theme::parse(""), None);
    }
}
