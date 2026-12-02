//! RAR archives (CBR) for tests, written with rars.

use rars::{ArchiveVersion, Builder, WriterResources};

/// A RAR archive of `version` holding these files; `solid` codes them as
/// one stream, as WinRAR does for a solid archive.
pub fn write(files: &[(&str, &[u8])], version: ArchiveVersion, solid: bool) -> Vec<u8> {
    let mut b = Builder::new(version).solid(solid);
    for (name, data) in files {
        b.add_bytes(name.as_bytes().to_vec(), data.to_vec(), None, None)
            .expect("rar entry");
    }
    let mut out = Vec::new();
    b.write_to(&mut out, &WriterResources::default(), None)
        .expect("rar write");
    out
}

/// The RAR versions Koma-1 reads, oldest first.
pub const VERSIONS: [ArchiveVersion; 4] = [
    ArchiveVersion::Rar15,
    ArchiveVersion::Rar29,
    ArchiveVersion::Rar50,
    ArchiveVersion::Rar70,
];
