//! A takeout restored from the browser (https://nukvah.github.io/koma1/docs/takeout/): the
//! admin picks the takeout's ZIP parts on the takeout page, they arrive as
//! uploads ([`crate::staging`]), and a `restore` change has the worker
//! unpack them one at a time (each part deleted once it is unpacked),
//! check every book against the manifest, and import each library as
//! `koma import` does, all as one change that undo takes back.
//!
//! The worker does not write accounts.db, so the reading progress the
//! manifest keeps is handed over in a file, `<data>/restored/<op>.json`:
//! `{"account": <id>, "positions": [[<book id>, "pos"|"epos", <value>]…]}`.
//! `koma serve` writes them into the account's kept values and deletes the
//! file ([`apply_progress`]), at its start and while a restore runs.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::archive::crc32::Crc32;
use crate::archive::zip::{self, Limits, Method};

/// What a restore's uploads are filed under: no library has this folder.
pub const LIBRARY: &str = "\u{0}takeout";

/// Where the progress of restores waits for `koma serve`.
pub fn progress_dir(data: &Path) -> PathBuf {
    data.join("restored")
}

/// Where a restore unpacks its parts: beside the uploads, on their drive.
pub fn unpack_dir(data: &Path, op: i64) -> PathBuf {
    crate::staging::Staging::new(data)
        .dir()
        .join(format!("restore-{op}"))
}

/// Whether a member's name is a plain relative path: no root, no `..`,
/// no empty or `.` parts, no control characters.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.chars().any(char::is_control)
        && name
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// Unpacks the takeout part `zip` into `into`: every member as it is, its
/// CRC checked. A takeout's parts are stored ZIPs; anything else is
/// refused. Returns how many files it held.
pub fn unpack(zip: &Path, into: &Path) -> Result<usize, String> {
    let limits = Limits {
        max_entries: crate::takeout::CHUNK_ENTRIES + 10_000,
        max_central_directory: 64 * 1024 * 1024,
        max_name_len: 4096,
    };
    let entries = zip::read_file_index(zip, &limits)
        .map_err(|e| format!("not a ZIP file, or a damaged one ({e})"))?;
    let mut file = File::open(zip).map_err(|e| e.to_string())?;
    let mut n = 0;
    let mut buf = vec![0u8; 1 << 20];
    for e in entries {
        if e.is_dir() {
            continue;
        }
        if !plain(&e.name) {
            return Err(format!("{}: not a place a takeout puts a file", e.name));
        }
        if e.encrypted || e.method != Method::Stored {
            return Err(format!(
                "{}: compressed or encrypted, so not as Koma-1 made it",
                e.name
            ));
        }
        let to = into.join(&e.name);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let range = e.data_range();
        file.seek(SeekFrom::Start(range.start))
            .map_err(|e| e.to_string())?;
        let mut left = range.end - range.start;
        let mut out = File::create(&to).map_err(|err| format!("{}: {err}", e.name))?;
        let mut crc = Crc32::default();
        while left > 0 {
            let want = buf.len().min(left as usize);
            file.read_exact(&mut buf[..want])
                .map_err(|err| format!("{}: cut short ({err})", e.name))?;
            crc.update(&buf[..want]);
            out.write_all(&buf[..want])
                .map_err(|err| format!("{}: {err}", e.name))?;
            left -= want as u64;
        }
        if crc.finish() != e.crc32 {
            return Err(format!("{}: damaged (its CRC does not match)", e.name));
        }
        out.sync_all().map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(n)
}

/// A book's reading position: its id, `pos` or `epos`, and the value.
pub type Position = (i64, String, String);

/// Hands the progress a restore found to `koma serve`.
pub fn write_progress(
    data: &Path,
    op: i64,
    account: i64,
    positions: &[Position],
) -> io::Result<()> {
    let dir = progress_dir(data);
    fs::create_dir_all(&dir)?;
    let v = json!({ "account": account, "positions": positions });
    let tmp = dir.join(format!("{op}.json.tmp"));
    fs::write(&tmp, v.to_string())?;
    crate::system::rename(tmp, dir.join(format!("{op}.json")))
}

/// Progress handed over by restores: `(file, account, positions)`.
pub fn pending(data: &Path) -> Vec<(PathBuf, i64, Vec<Position>)> {
    let Ok(entries) = fs::read_dir(progress_dir(data)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Some(v) = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            continue;
        };
        let Some(account) = v.get("account").and_then(Value::as_i64) else {
            continue;
        };
        let positions = v
            .get("positions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some((
                    p.get(0)?.as_i64()?,
                    p.get(1)?.as_str()?.to_owned(),
                    p.get(2)?.as_str()?.to_owned(),
                ))
            })
            .filter(|(_, k, _)| k == "pos" || k == "epos")
            .collect();
        out.push((path, account, positions));
    }
    out
}

/// Writes the progress restores handed over into accounts.db, then
/// deletes their files. Returns how many positions were written.
pub fn apply_progress(data: &Path, accounts: &crate::accounts::Accounts) -> usize {
    let mut written = 0;
    for (file, account, positions) in pending(data) {
        let values: Vec<(String, String)> = positions
            .into_iter()
            .map(|(book, kind, value)| (format!("{kind}:{book}"), value))
            .collect();
        match accounts.keep(account, &values, false) {
            Ok(n) => {
                written += n;
                let _ = crate::system::remove_file(&file);
            }
            Err(e) => crate::log::error(
                "serve: reading progress of a restore not kept",
                &[("error", &e.to_string())],
            ),
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_paths_unpack() {
        assert!(plain("Manga/Starfall/Starfall v01.cbz"));
        assert!(plain("koma-takeout.json"));
        assert!(!plain("/etc/passwd"));
        assert!(!plain("Manga/../../x"));
        assert!(!plain("Manga//x"));
        assert!(!plain("./x"));
        assert!(!plain("a\u{0}b"));
        assert!(!plain(""));
    }

    #[test]
    fn a_part_not_as_koma_made_it_is_refused() {
        let dir = std::env::temp_dir().join(format!("koma-restore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let not_zip = dir.join("notes.zip");
        fs::write(&not_zip, b"not a zip at all").unwrap();
        assert!(
            unpack(&not_zip, &dir.join("out"))
                .unwrap_err()
                .contains("not a ZIP")
        );
        // Deflated: not a takeout's.
        let mut z = koma_fixtures::zip::ZipWriter::new();
        z.add(
            "Comics/a.cbz",
            &[7u8; 4096],
            koma_fixtures::zip::Compression::Deflated,
        );
        let deflated = dir.join("deflated.zip");
        fs::write(&deflated, z.finish()).unwrap();
        assert!(
            unpack(&deflated, &dir.join("out"))
                .unwrap_err()
                .contains("compressed")
        );
        // Stored: unpacked as it is.
        let mut z = koma_fixtures::zip::ZipWriter::new();
        z.add(
            "Comics/Starfall/a.cbz",
            b"starfall",
            koma_fixtures::zip::Compression::Stored,
        );
        z.add(
            "koma-takeout.json",
            b"{}",
            koma_fixtures::zip::Compression::Stored,
        );
        let stored = dir.join("stored.zip");
        fs::write(&stored, z.finish()).unwrap();
        assert_eq!(unpack(&stored, &dir.join("out")).unwrap(), 2);
        assert_eq!(
            fs::read(dir.join("out/Comics/Starfall/a.cbz")).unwrap(),
            b"starfall"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
