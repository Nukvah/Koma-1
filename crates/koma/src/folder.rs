//! Whether a new Koma-1 can keep its data in a folder: what the Windows
//! installer asks before it goes on (`koma check-folder`). Each reason is
//! for someone who has never set up a server.

use std::fs;
use std::path::Path;

/// The least free space to start with.
const LEAST_FREE: u64 = 1 << 30;
/// One of these at its top, and a folder is a Koma-1's already.
const OURS: [&str; 3] = ["koma.db", "accounts.db", "blobs"];

/// `Ok` if `folder` will do: on a drive of this computer, with room, and
/// empty, a Koma-1's, or not there yet. Leaves things as they were.
pub fn check(folder: &Path) -> Result<(), String> {
    if !folder.is_absolute() {
        return Err("Choose a folder by its full path, such as D:\\Koma-1.".into());
    }
    #[cfg(windows)]
    drive(folder)?;
    if folder.parent().is_none() {
        return Err(
            "Choose a folder on the drive, not the drive itself, such as D:\\Koma-1.".into(),
        );
    }
    if folder.exists() && !folder.is_dir() {
        return Err("There is a file with this name. Choose a folder.".into());
    }
    let ours = OURS.iter().any(|f| folder.join(f).exists());
    // What cannot be listed is told below: it cannot be written to either.
    if !ours && fs::read_dir(folder).is_ok_and(|mut all| all.next().is_some()) {
        return Err(
            "This folder has other files in it. Koma-1 needs a folder of its own: choose an empty one, or type a new name. Your books can stay where they are, you add them later."
                .into(),
        );
    }
    writable(folder)?;
    // The nearest folder that is there answers for its drive.
    let there = folder.ancestors().find(|a| a.is_dir()).unwrap_or(folder);
    match crate::system::disk(there) {
        Some((free, _)) if free < LEAST_FREE => Err(format!(
            "This drive is almost full: {} are free. Koma-1 keeps a copy of every book you add, so choose a drive with room for them.",
            crate::html::human_size(free)
        )),
        _ => Ok(()),
    }
}

/// Makes the folder if it is not there, writes a file in it, and takes away
/// what it made.
fn writable(folder: &Path) -> Result<(), String> {
    let made: Vec<&Path> = folder.ancestors().take_while(|a| !a.exists()).collect();
    let file = folder.join(".koma-check");
    let tried = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&file, b"koma"))
        .and_then(|()| fs::remove_file(&file));
    for folder in made {
        let _ = fs::remove_dir(folder);
    }
    tried.map_err(|e| format!("Koma-1 cannot write in this folder ({e}). Choose another one."))
}

/// On a drive that is there whenever the computer is on, and formatted so
/// that Koma-1 can keep others out of its data and store a book once.
#[cfg(windows)]
fn drive(folder: &Path) -> Result<(), String> {
    use koma_windows::machine::{Drive, drive, keeps_permissions};
    match drive(folder) {
        Drive::Fixed => {}
        Drive::Network => {
            return Err("This folder is on another computer. Koma-1 can lose data over a network: choose a folder on a drive in this computer.".into());
        }
        Drive::Removable => {
            return Err("This is a USB stick or a memory card, which may be taken out while Koma-1 runs. Choose a folder on a drive in this computer.".into());
        }
        Drive::Other => {
            return Err(
                "Windows cannot find this drive. Choose a folder on a drive in this computer."
                    .into(),
            );
        }
    }
    if !keeps_permissions(folder) {
        return Err("This drive is formatted in a way Koma-1 cannot use (FAT or exFAT). Choose a folder on another drive, such as C:, or format this one as NTFS.".into());
    }
    let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"];
    let inside = |of: &str| {
        let lower = |p: &Path| std::path::PathBuf::from(p.as_os_str().to_ascii_lowercase());
        std::env::var_os(of).is_some_and(|p| lower(folder).starts_with(lower(p.as_ref())))
    };
    if system.into_iter().any(inside) {
        return Err("This folder is for Windows and its programs. Choose another one, such as C:\\ProgramData\\Koma-1.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check;
    use std::fs;

    #[test]
    fn an_empty_new_or_own_folder_will_do() {
        let root = std::env::temp_dir().join(format!("koma-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let new = root.join("a/b");
        assert_eq!(check(&new), Ok(()));
        assert!(!root.exists(), "left as it was");
        fs::create_dir_all(&new).unwrap();
        assert_eq!(check(&new), Ok(()));
        fs::write(new.join("notes.txt"), b"x").unwrap();
        assert!(check(&new).unwrap_err().contains("other files"));
        fs::write(new.join("koma.db"), b"").unwrap();
        assert_eq!(check(&new), Ok(()));
        assert!(
            check(&new.join("notes.txt"))
                .unwrap_err()
                .contains("a file")
        );
        assert!(check("Koma-1".as_ref()).unwrap_err().contains("full path"));
        fs::remove_dir_all(&root).unwrap();
    }
}
