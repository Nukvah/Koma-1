//! Libraries: the top-level folders of `/library` that hold series.
//!
//! A library is not stored: it is the first folder of its series' paths.
//! `manga/Starfall` is the series Starfall in the library `manga`. A series
//! with a one-part path (`Starfall`, a photo folder, or books loose in the
//! root grouped by name) is in the default library, `""`, named "Library".
//! So a top-level folder that holds books directly is a series, and one that
//! holds series folders is a library, with no rule to keep in step.
//!
//! Inside a library, a folder that holds series folders is a collection:
//! `manga/Starfall Saga/Starfall` is in the collection `Starfall Saga`.
//!
//! Private libraries are kept under a top-level folder `~name`
//! (`~mirelle/sketchbooks`): there the library is the first two folders,
//! and a series straight in `~name` is in the library `~name`, so nothing in
//! it ever falls into a shared one.
//!
//! Every library is a catalogue row (M9, wave 2c-2, table `libraries`):
//! its settings, first from its folder name ([`Library::from_folder`]) and
//! then as changed in the UI ([`Settings`]), and its owner, an account id,
//! or none for a shared library. Who sees and organises a library is the
//! row's to say, never the folder's name: an account removed and another
//! made with its name sees nothing of the first one's. The worker makes the
//! rows ([`ensure`]).

/// What a library holds: sets how file names are read and the default
/// reading direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Manga,
    Comics,
    Cosplay,
    /// Regular books (novels, non-fiction): no manga or comics naming,
    /// read left to right.
    Books,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Manga, Kind::Comics, Kind::Cosplay, Kind::Books];

    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Manga => "manga",
            Kind::Comics => "comics",
            Kind::Cosplay => "cosplay",
            Kind::Books => "books",
        }
    }

    /// The kind a library's name says: comics if it says "comic", cosplay
    /// if "cosplay", books if "book" or "novel", else manga.
    pub fn from_name(name: &str) -> Kind {
        let lower = name.to_lowercase();
        if lower.contains("comic") {
            Kind::Comics
        } else if lower.contains("cosplay") {
            Kind::Cosplay
        } else if lower.contains("book") || lower.contains("novel") {
            Kind::Books
        } else {
            Kind::Manga
        }
    }

    /// What a library of this kind calls its collections, series and books:
    /// a cosplay library's are cosplayers, sets and their variants.
    pub fn words(self) -> Words {
        match self {
            Kind::Cosplay => Words {
                collection: ("cosplayer", "cosplayers"),
                series: ("set", "sets"),
                book: ("variant", "variants"),
            },
            Kind::Manga | Kind::Comics | Kind::Books => Words {
                collection: ("collection", "collections"),
                series: ("series", "series"),
                book: ("book", "books"),
            },
        }
    }

    /// The reading direction a kind starts with: right to left for manga.
    pub fn direction(self) -> Direction {
        match self {
            Kind::Manga => Direction::RightToLeft,
            Kind::Comics | Kind::Cosplay | Kind::Books => Direction::LeftToRight,
        }
    }
}

/// The words a library uses (see [`Kind::words`]): each `(one, many)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words {
    pub collection: (&'static str, &'static str),
    pub series: (&'static str, &'static str),
    pub book: (&'static str, &'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    RightToLeft,
    LeftToRight,
}

impl Direction {
    /// `rtl` or `ltr`, as stored.
    pub fn code(self) -> &'static str {
        match self {
            Direction::RightToLeft => "rtl",
            Direction::LeftToRight => "ltr",
        }
    }

    pub fn from_code(s: &str) -> Option<Direction> {
        match s {
            "rtl" => Some(Direction::RightToLeft),
            "ltr" => Some(Direction::LeftToRight),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Direction::RightToLeft => "right to left",
            Direction::LeftToRight => "left to right",
        }
    }
}

/// Library colours, given out in library order.
pub const COLOURS: [(&str, &str); 6] = [
    ("amber", "#F2A33A"),
    ("teal", "#4FB3A9"),
    ("rose", "#D9708A"),
    ("slate", "#8A9BB0"),
    ("violet", "#9C7FD9"),
    ("green", "#7FC79A"),
];

/// A colour of [`COLOURS`] by its name.
pub fn colour(name: &str) -> Option<(&'static str, &'static str)> {
    COLOURS.into_iter().find(|c| c.0 == name)
}

/// A library's settings as changed in the UI, stored in the catalogue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub folder: String,
    pub name: String,
    pub kind: Kind,
    pub direction: Direction,
    pub colour: (&'static str, &'static str),
    /// Its screen copy setting (crate::copies).
    pub screen: crate::copies::Screen,
    /// The account it belongs to, by id; `None`: shared.
    pub owner: Option<i64>,
}

/// The choices of screen copy in the settings, as `(setting, label)`.
pub const SCREEN_CHOICES: [(crate::copies::Screen, &str); 2] = [
    (crate::copies::Screen::Edge2560, "2560, for pages over 3000"),
    (
        crate::copies::Screen::Edge3200,
        "3200, for pages over 3700 (4K screens)",
    ),
];

/// The name of the default library, for series not in a library folder.
pub const DEFAULT_NAME: &str = "Library";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    /// Its folder under `/library`; `""` for the default library.
    pub folder: String,
    pub name: String,
    pub kind: Kind,
    pub direction: Direction,
    /// `(name, CSS colour)` from [`COLOURS`].
    pub colour: (&'static str, &'static str),
    /// Its screen copy setting, as in [`Settings::screen`].
    pub screen: crate::copies::Screen,
    /// The account it belongs to, by id; `None`: shared.
    pub owner: Option<i64>,
    /// Series with a present book.
    pub series: i64,
}

impl Library {
    /// A library's settings from its folder name, at position `index` in
    /// library order:
    /// - name: the folder's name with its first letter capitalised;
    /// - kind: comics if the name says "comic", cosplay if it says
    ///   "cosplay", else manga;
    /// - direction: right to left for manga, left to right otherwise;
    /// - colour: the `index`th of [`COLOURS`], round and round.
    pub fn from_folder(folder: &str, index: usize, series: i64) -> Self {
        let last = folder.rsplit('/').next().unwrap_or(folder);
        let name = if folder.is_empty() {
            DEFAULT_NAME.to_owned()
        } else {
            let mut chars = last.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        };
        let kind = Kind::from_name(last);
        let direction = kind.direction();
        Self {
            folder: folder.to_owned(),
            name,
            kind,
            direction,
            colour: COLOURS[index % COLOURS.len()],
            screen: crate::copies::Screen::default(),
            owner: unrowed_owner(folder),
            series,
        }
    }

    /// Its settings as changed in the UI, over those from its folder.
    pub fn with(mut self, settings: Option<&Settings>) -> Self {
        if let Some(s) = settings {
            self.name.clone_from(&s.name);
            self.kind = s.kind;
            self.direction = s.direction;
            self.colour = s.colour;
            self.screen = s.screen;
            self.owner = s.owner;
        }
        self
    }

    /// Every library, from [`crate::catalog::Catalog::library_keys`] (the
    /// default first, then folders in natural order), with the settings
    /// of its row, then those made in the UI that hold nothing yet.
    pub fn all(keys: Vec<(String, i64)>, settings: &[Settings]) -> Vec<Library> {
        let mut all: Vec<Library> = keys
            .into_iter()
            .enumerate()
            .map(|(i, (folder, series))| {
                let changed = settings.iter().find(|s| s.folder == folder);
                Library::from_folder(&folder, i, series).with(changed)
            })
            .collect();
        let mut empty: Vec<&Settings> = settings
            .iter()
            .filter(|s| !all.iter().any(|l| l.folder == s.folder))
            .collect();
        empty.sort_by(|a, b| crate::natsort::compare_paths(&a.folder, &b.folder));
        for s in empty {
            all.push(Library::from_folder(&s.folder, 0, 0).with(Some(s)));
        }
        all
    }

    /// The account it belongs to, by id; `None`: shared.
    pub fn owner(&self) -> Option<i64> {
        self.owner
    }

    /// Whether the account `id` may see it: shared libraries everyone, a
    /// private one its owner alone (not the admin either).
    pub fn visible_to(&self, id: i64) -> bool {
        self.owner.is_none_or(|o| o == id)
    }

    /// Its page: `/` for the default library, `/l/<folder>` for the others.
    pub fn url(&self) -> String {
        if self.folder.is_empty() {
            "/".to_owned()
        } else {
            format!("/l/{}", encode_path_part(&self.folder))
        }
    }
}

/// The library folder a series is in, from its path, as the catalogue's
/// `series.library` column has it: `""` for the default library. In an
/// account's folder, the first two folders (`~mirelle/sketchbooks`), or
/// `~mirelle` itself for a series straight in it.
pub fn library_of(series_path: &str) -> &str {
    if series_path.starts_with('\0') {
        return "";
    }
    if series_path.starts_with('~') {
        let mut slashes = series_path.match_indices('/').map(|(i, _)| i);
        return match (slashes.next(), slashes.next()) {
            (None, _) => series_path,
            (Some(i), None) => &series_path[..i],
            (Some(_), Some(j)) => &series_path[..j],
        };
    }
    series_path
        .split_once('/')
        .map_or("", |(library, _)| library)
}

/// The collection a series is in, from its path: the folders between its
/// library's and its own, if any.
/// `manga/Starfall Saga/Starfall` → `Starfall Saga`; `manga/Starfall` → none.
pub fn collection_of(series_path: &str) -> Option<&str> {
    let library = library_of(series_path);
    if library.is_empty() || library.len() >= series_path.len() {
        return None;
    }
    let rest = &series_path[library.len() + 1..];
    rest.rsplit_once('/').map(|(collection, _)| collection)
}

/// The folder a new library named `name` gets, if its name can be one: a
/// shared library at the top, a private one in its owner's folder
/// (`~name/…`), with a “(2)” if `taken` says the place is someone's.
/// Folders are the catalogue's alone: no one sees them.
pub fn folder_for(name: &str, owner: Option<&str>, taken: &dyn Fn(&str) -> bool) -> Option<String> {
    if !crate::organise::safe_name(name) || name.starts_with('~') || name.chars().count() > 64 {
        return None;
    }
    let at = |n: &str| match owner {
        Some(o) => format!("~{o}/{n}"),
        None => n.to_owned(),
    };
    std::iter::once(name.to_owned())
        .chain((2..1000).map(|i| format!("{name} ({i})")))
        .map(|n| at(&n))
        .find(|f| !taken(f))
}

/// Where a book found at `rel` (in a folder imported, or loose at the top
/// of the intake) goes in the library `library`: the same path inside it,
/// except that a book or photo folder with no folder of its own gets one,
/// so that it is a series of the library and not the library itself:
/// `Lone Comet.cbz` → `<library>/Lone Comet/Lone Comet.cbz` (the series
/// its name says), the photo folder `Moon Maid` → `<library>/Moon Maid/Moon Maid`.
pub fn place_in(library: &str, rel: &str, photos: bool) -> String {
    if rel.contains('/') {
        return format!("{library}/{rel}");
    }
    let series = if photos {
        rel.to_owned()
    } else {
        crate::scan::place_of(rel, false).2.1
    };
    format!("{library}/{series}/{rel}")
}

/// The owner of a library with no catalogue row yet, from its folder:
/// shared, unless in an account's folder (`~name`), which is then no one's
/// (id 0, never an account's) until the worker makes its row.
pub fn unrowed_owner(folder: &str) -> Option<i64> {
    owner_of(folder).map(|_| 0)
}

/// Makes the catalogue row of every library that has none (the worker's
/// job: at its start and after changes). A library in a folder `~name`
/// gets the account named so as its owner, by id, once there is one; the
/// row keeps that id, so an account made later with the name of a removed
/// one gets nothing of it. Errors are logged.
pub fn ensure(data: &std::path::Path, catalog: &crate::catalog::Catalog) {
    let accounts = crate::accounts::Accounts::open_read_only(&data.join("accounts.db"))
        .ok()
        .flatten();
    let owner_of = |name: &str| -> Option<i64> {
        accounts
            .as_ref()
            .and_then(|a| a.by_name(name).ok().flatten())
            .map(|a| a.id)
    };
    match catalog.ensure_libraries(&owner_of) {
        Ok(0) => {}
        Ok(n) => crate::log::info("worker: libraries made", &[("libraries", &n.to_string())]),
        Err(e) => crate::log::error(
            "worker: cannot make the libraries",
            &[("error", &e.to_string())],
        ),
    }
}

/// There is no default library (docs/prototype/m9-progress.md, "Managed
/// storage"): books the intake found loose at the top of `/data/library` (and series and
/// photo folders there) are moved into a shared library "Library" of their
/// own, keeping their ids. The worker's job, after the intake's jobs; once
/// done, nothing is left to move. Errors are logged.
pub fn rehome_default(catalog: &mut crate::catalog::Catalog) {
    let taken = |f: &str| catalog.library_taken(f).unwrap_or(true);
    let Some(folder) = folder_for(DEFAULT_NAME, None, &taken) else {
        return;
    };
    match catalog.rehome_default(&folder) {
        Ok(0) => {}
        Ok(n) => crate::log::info(
            "worker: loose books given a library",
            &[("library", &folder), ("books", &n.to_string())],
        ),
        Err(e) => crate::log::error(
            "worker: cannot give loose books a library",
            &[("error", &e.to_string())],
        ),
    }
}

/// The account name a library folder is kept under: `~mirelle/…` →
/// `mirelle`. Only where its row is first made: the row says who owns it.
pub fn owner_of(folder: &str) -> Option<&str> {
    let rest = folder.strip_prefix('~')?;
    Some(rest.split_once('/').map_or(rest, |(name, _)| name))
}

/// Percent-encodes one path segment for a URL: everything but unreserved
/// ASCII (RFC 3986), so any folder name round-trips.
pub fn encode_path_part(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_from_the_folder_name() {
        let l = Library::from_folder("manga", 0, 3);
        assert_eq!(
            (l.name.as_str(), l.kind, l.direction, l.colour.0),
            ("Manga", Kind::Manga, Direction::RightToLeft, "amber")
        );
        let l = Library::from_folder("My Comics", 1, 3);
        assert_eq!(
            (l.name.as_str(), l.kind, l.direction, l.colour.0),
            ("My Comics", Kind::Comics, Direction::LeftToRight, "teal")
        );
        let l = Library::from_folder("cosplay sets", 2, 3);
        assert_eq!(
            (l.kind, l.direction),
            (Kind::Cosplay, Direction::LeftToRight)
        );
        // Webtoons and anything else are read as manga.
        assert_eq!(Library::from_folder("webtoons", 3, 1).kind, Kind::Manga);
        let l = Library::from_folder("Light Novels", 4, 1);
        assert_eq!((l.kind, l.direction), (Kind::Books, Direction::LeftToRight));
        assert_eq!(Kind::from_name("My books"), Kind::Books);
        assert_eq!(Library::from_folder("ébauches", 3, 1).name, "Ébauches");
        assert_eq!(Library::from_folder("", 0, 1).name, "Library");
        // Colours go round.
        assert_eq!(Library::from_folder("x", 6, 1).colour.0, "amber");
    }

    #[test]
    fn library_of_a_series() {
        assert_eq!(library_of("manga/Starfall Saga/Starfall"), "manga");
        assert_eq!(library_of("manga/Starfall"), "manga");
        assert_eq!(library_of("Starfall"), "");
        assert_eq!(library_of("\0starfall"), "");
    }

    #[test]
    fn private_libraries() {
        assert_eq!(
            library_of("~mirelle/sketchbooks/Starfall"),
            "~mirelle/sketchbooks"
        );
        assert_eq!(
            library_of("~mirelle/sketchbooks/a/Starfall"),
            "~mirelle/sketchbooks"
        );
        assert_eq!(library_of("~mirelle/Starfall"), "~mirelle");
        assert_eq!(library_of("~mirelle"), "~mirelle");
        assert_eq!(collection_of("~mirelle/sketchbooks/a/Starfall"), Some("a"));
        assert_eq!(collection_of("~mirelle/sketchbooks/Starfall"), None);
        assert_eq!(collection_of("~mirelle/Starfall"), None);
        assert_eq!(collection_of("~mirelle"), None);
        assert_eq!(owner_of("~mirelle/sketchbooks"), Some("mirelle"));
        assert_eq!(owner_of("~mirelle"), Some("mirelle"));
        assert_eq!(owner_of("~"), Some(""));
        assert_eq!(owner_of("manga"), None);
        let l = Library::from_folder("~mirelle/sketch comics", 2, 1);
        assert_eq!((l.name.as_str(), l.kind), ("Sketch comics", Kind::Comics));
        // Before its row: no one's; the row says whose.
        assert!(!l.visible_to(3));
        assert!(Library::from_folder("manga", 1, 1).visible_to(4));
        assert!(!Library::from_folder("~", 1, 1).visible_to(4));
        let mine = Settings {
            folder: l.folder.clone(),
            name: l.name.clone(),
            kind: l.kind,
            direction: l.direction,
            colour: l.colour,
            screen: l.screen,
            owner: Some(3),
        };
        let l = l.with(Some(&mine));
        assert!(l.visible_to(3));
        assert!(!l.visible_to(4));
        assert_eq!(l.url(), "/l/~mirelle%2Fsketch%20comics");
    }

    #[test]
    fn changed_settings() {
        let s = Settings {
            folder: "webtoons".into(),
            name: "Webtoon".into(),
            kind: Kind::Comics,
            direction: Direction::LeftToRight,
            colour: colour("rose").unwrap(),
            screen: crate::copies::Screen::Edge3200,
            owner: None,
        };
        let all = Library::all(vec![("manga".into(), 1), ("webtoons".into(), 2)], &[s]);
        assert_eq!(all[0].name, "Manga");
        assert_eq!(
            (all[1].name.as_str(), all[1].kind, all[1].colour.0),
            ("Webtoon", Kind::Comics, "rose")
        );
        assert_eq!(
            (all[0].screen, all[1].screen),
            (
                crate::copies::Screen::Edge2560,
                crate::copies::Screen::Edge3200
            )
        );
    }

    #[test]
    fn collections() {
        assert_eq!(
            collection_of("manga/Starfall Saga/Starfall"),
            Some("Starfall Saga")
        );
        assert_eq!(collection_of("manga/a/b/Starfall"), Some("a/b"));
        assert_eq!(collection_of("manga/Starfall"), None);
        assert_eq!(collection_of("Starfall"), None);
        assert_eq!(collection_of("\0starfall"), None);
    }

    #[test]
    fn urls() {
        assert_eq!(Library::from_folder("", 0, 1).url(), "/");
        assert_eq!(Library::from_folder("manga", 1, 1).url(), "/l/manga");
        assert_eq!(
            Library::from_folder("Mirelle's 漫画", 1, 1).url(),
            "/l/Mirelle%27s%20%E6%BC%AB%E7%94%BB"
        );
    }
}
