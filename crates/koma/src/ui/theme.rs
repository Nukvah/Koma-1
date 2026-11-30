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

/// `POST /theme`: `theme`, `follow` (1 to follow the system) and `back`
/// (where to come back to). The shell's script sends `X-Koma-Fetch` and
/// gets nothing back; a plain form comes back to `back`.
pub async fn save(
    axum::extract::State(state): axum::extract::State<crate::serve::AppState>,
    axum::Extension(me): axum::Extension<crate::auth::Viewer>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, crate::serve::Failure> {
    use axum::response::IntoResponse;

    let f = crate::auth::form(&body);
    let theme = Theme::parse(crate::auth::field(&f, "theme")).unwrap_or(me.theme);
    let follow = crate::auth::field(&f, "follow") == "1";
    let id = me.id;
    state
        .accounts(move |a| Ok(a.set_theme(id, theme, follow)?))
        .await?;
    if headers.contains_key("x-koma-fetch") {
        return Ok(axum::http::StatusCode::NO_CONTENT.into_response());
    }
    Ok(crate::auth::see_other(&back_to(crate::auth::field(
        &f, "back",
    ))))
}

/// Where a form may come back to: a path on this server, else the library.
pub fn back_to(back: &str) -> String {
    let local = back.starts_with('/')
        && !back.starts_with("//")
        && !back.starts_with("/\\")
        && !back.chars().any(|c| c.is_control());
    if local {
        back.to_owned()
    } else {
        "/".to_owned()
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

    #[test]
    fn a_form_comes_back_only_to_this_server() {
        assert_eq!(back_to("/l/manga?page=2"), "/l/manga?page=2");
        for elsewhere in [
            "https://example.com/",
            "//example.com",
            "/\\example.com",
            "",
            "s/1",
            "/\n",
        ] {
            assert_eq!(back_to(elsewhere), "/", "{elsewhere:?}");
        }
    }
}
