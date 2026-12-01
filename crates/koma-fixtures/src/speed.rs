//! The library the browser speed run reads (`xtask/speed/speed.cjs`): the
//! made-up [`library`](crate::library), and beside it what the UI's other
//! screens need, so every screen has something to show.
//!
//! ```text
//! Manga/Harbor Saga/Harbor Echoes/Harbor Echoes v01.cbz   24 pages: a collection, and a book long enough to turn pages in
//! Manga/Harbor Saga/Harbor Echoes/Harbor Echoes v02.cbz   6 pages
//! Manga/Harbor Saga/Harbor Lights/Harbor Lights v01.cbz   4 pages
//! Novels/Low Tide/Low Tide.epub                           an EPUB of three chapters
//! Studio Cosplay/Mirelle/Moonlit Garden/01.png..08.png    a cosplay set of eight photos
//! ```
//!
//! The made-up library's series stay in the default library, "Library",
//! which comes first, so `/` opens on it as it did before these were added.

use std::fs;
use std::io;
use std::path::Path;

use crate::epub::Epub;
use crate::library::{PAGE_HEIGHT, PAGE_WIDTH};
use crate::png;
use crate::zip::{Compression, ZipWriter};

/// Books (and sets) [`write`] adds to the made-up library.
pub const EXTRA_BOOKS: usize = 5;

/// Writes the made-up library and the speed run's extras under `root`.
/// Returns how many books the worker finds in it.
pub fn write(root: &Path) -> io::Result<usize> {
    let books = crate::library::write(root)?.len();
    let mut seed = 1000;
    let mut page = || {
        seed += 1;
        png::page(PAGE_WIDTH, PAGE_HEIGHT, seed)
    };
    let mut cbz = |path: &str, pages: usize| -> io::Result<()> {
        let mut z = ZipWriter::new();
        for n in 1..=pages {
            z.add(&format!("{n:03}.png"), &page(), Compression::Stored);
        }
        put(&root.join(path), &z.finish())
    };
    cbz("Manga/Harbor Saga/Harbor Echoes/Harbor Echoes v01.cbz", 24)?;
    cbz("Manga/Harbor Saga/Harbor Echoes/Harbor Echoes v02.cbz", 6)?;
    cbz("Manga/Harbor Saga/Harbor Lights/Harbor Lights v01.cbz", 4)?;

    let paragraph = "<p>The tide went out past the harbour wall and left the boats \
        leaning on their keels, and the gulls walked the mud as if they owned it.</p>";
    let epub = Epub::new("Low Tide", "Mirelle Vance")
        .chapter(
            "The Wall",
            &format!("<h1>The Wall</h1>{}", paragraph.repeat(30)),
        )
        .chapter(
            "The Mud",
            &format!("<h1>The Mud</h1>{}", paragraph.repeat(20)),
        )
        .chapter(
            "The Bell",
            &format!("<h1>The Bell</h1>{}", paragraph.repeat(25)),
        )
        .build();
    put(&root.join("Novels/Low Tide/Low Tide.epub"), &epub)?;

    let set = root.join("Studio Cosplay/Mirelle/Moonlit Garden");
    for n in 1..=8 {
        let photo = png::page(PAGE_HEIGHT, PAGE_HEIGHT * 3 / 2, 2000 + n);
        put(&set.join(format!("{n:02}.png")), &photo)?;
    }
    Ok(books + EXTRA_BOOKS)
}

fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, bytes)
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_the_extras_beside_the_library() {
        let root = std::env::temp_dir().join(format!("koma-fixtures-speed-{}", std::process::id()));
        let books = super::write(&root).unwrap();
        assert_eq!(books, 8 + super::EXTRA_BOOKS);
        assert!(root.join("Novels/Low Tide/Low Tide.epub").is_file());
        assert!(
            root.join("Studio Cosplay/Mirelle/Moonlit Garden/08.png")
                .is_file()
        );
        assert!(
            root.join("Manga/Harbor Saga/Harbor Echoes/Harbor Echoes v01.cbz")
                .is_file()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
