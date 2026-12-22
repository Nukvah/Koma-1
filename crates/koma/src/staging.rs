//! Where uploads wait until the worker files them: `<data>/uploads`, written
//! only by `koma serve` (docs/prototype/design/README.md, "Uploads"). Mount a folder on
//! the library's drive there and filing an upload is a rename.
//!
//! Each upload is two files: `<id>.part`, the bytes so far, and `<id>.json`,
//! what it is and whose. A file upload is sent in pieces, each at the offset
//! the server has (the `.part` file's length), so after a dropped connection
//! the browser asks where the server got to and carries on from there. A
//! pack is a stored ZIP built on the server as its images arrive, one image
//! at a time: an image cut off on the way is dropped and sent again. A big
//! member (a video) comes in pieces instead, written straight into the ZIP
//! (its CRC goes into the local header after the last piece), so a dropped
//! connection costs one piece, not the video.
//!
//! Nothing here trusts the browser: names are checked, sizes are capped, and
//! an upload is seen only by the account that started it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::archive::crc32::Crc32;
use crate::archive::zipout::{self, Member};
use crate::drops;

/// Largest file one upload may be.
pub const MAX_FILE: u64 = 256 * 1024 * 1024 * 1024;
/// Largest image (or metadata file) in a pack, as for pages at ingest.
pub const MAX_PAGE: u64 = 256 * 1024 * 1024;
/// Largest video in a pack, as at ingest.
pub const MAX_VIDEO: u64 = crate::video::MAX_VIDEO_BYTES;
/// Most images in one pack.
pub const MAX_PAGES: usize = 50_000;
/// An upload untouched this long is swept away.
pub const STALE: Duration = Duration::from_secs(24 * 3600);

/// What an upload is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One file, sent as it is.
    File,
    /// Images packed into a stored ZIP as they arrive.
    Pack,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Pack => "pack",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "file" => Some(Kind::File),
            "pack" => Some(Kind::Pack),
            _ => None,
        }
    }
}

/// An upload's description, kept in `<id>.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    pub id: String,
    pub owner: i64,
    /// The library folder it goes to (`manga`, `~mirelle/sketchbooks`).
    pub library: String,
    pub kind: Kind,
    /// Its name as dropped (for a pack, the archive's name).
    pub name: String,
    /// A file's size, as declared when it started.
    pub size: u64,
    /// The drop it is part of, for the upload log.
    pub batch: String,
    /// A pack's images so far, in the order they came.
    pub members: Vec<Member>,
    /// The member being sent in pieces.
    pub pending: Option<Pending>,
    /// All of it has arrived.
    pub done: bool,
}

/// A member being sent in pieces, already in the ZIP after the last one
/// taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub name: String,
    /// Its size, as declared.
    pub size: u64,
    /// Its bytes so far, and their CRC.
    pub received: u64,
    pub crc: u32,
}

#[derive(Debug)]
pub enum Error {
    NotFound,
    /// Not the offset the server has: send from this one.
    Offset(u64),
    /// Already in the pack.
    Duplicate,
    /// Being written by another request: try again in a moment.
    Busy,
    /// Something the browser sent that cannot be taken, and why.
    Refused(String),
    /// The body ended early; this much is kept.
    Cut(u64),
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound => write!(f, "no such upload"),
            Error::Offset(n) => write!(f, "the server has {n} bytes"),
            Error::Duplicate => write!(f, "already in this pack"),
            Error::Busy => write!(f, "being written: try again"),
            Error::Refused(why) => write!(f, "{why}"),
            Error::Cut(n) => write!(f, "cut off after {n} bytes"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

/// An upload id: 32 hex digits.
fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn new_id() -> String {
    crate::accounts::random()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The most bytes the member `name` may have.
fn largest(name: &str) -> u64 {
    if crate::video::is_video_name(name) {
        MAX_VIDEO
    } else {
        MAX_PAGE
    }
}

fn too_big(name: &str) -> String {
    if crate::video::is_video_name(name) {
        format!("{name}: larger than 128 GB")
    } else {
        format!("{name}: larger than 256 MB")
    }
}

/// The name a pack member gets: its base name, if it is an image, a video or
/// a metadata file and can be a file name.
pub fn member_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next()?.trim();
    let ok = !base.is_empty()
        && base.len() <= 255
        && !base.starts_with('.')
        && !base.chars().any(|c| c.is_control())
        && drops::packs_member(base);
    ok.then(|| base.to_owned())
}

/// The staging folder.
#[derive(Clone, Debug)]
pub struct Staging {
    dir: PathBuf,
}

impl Staging {
    pub fn new(data: &Path) -> Self {
        Self {
            dir: data.join("uploads"),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn part(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.part"))
    }

    fn json(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Starts an upload; first sweeps away uploads left untouched for a day.
    pub fn create(
        &self,
        owner: i64,
        library: &str,
        kind: Kind,
        name: &str,
        size: u64,
        batch: &str,
    ) -> Result<Upload, Error> {
        if kind == Kind::File && size > MAX_FILE {
            return Err(Error::Refused("larger than 256 GB".into()));
        }
        if name.is_empty() || name.len() > 1024 || name.chars().any(char::is_control) {
            return Err(Error::Refused("not a file name".into()));
        }
        fs::create_dir_all(&self.dir)?;
        self.sweep(SystemTime::now());
        let u = Upload {
            id: new_id(),
            owner,
            library: library.to_owned(),
            kind,
            name: name.to_owned(),
            size: if kind == Kind::File { size } else { 0 },
            batch: batch
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .take(40)
                .collect(),
            members: Vec::new(),
            pending: None,
            done: false,
        };
        File::create(self.part(&u.id))?;
        self.save(&u)?;
        Ok(u)
    }

    /// Removes uploads untouched since `now - STALE`, and leftovers.
    pub fn sweep(&self, now: SystemTime) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for e in entries.flatten() {
            let stale = e
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > STALE));
            if stale {
                let _ = crate::system::remove_file(e.path());
            }
        }
    }

    /// The upload `id`, if `owner` started it.
    pub fn get(&self, id: &str, owner: i64) -> Result<Upload, Error> {
        if !valid_id(id) {
            return Err(Error::NotFound);
        }
        let text = fs::read_to_string(self.json(id)).map_err(|_| Error::NotFound)?;
        let u = parse(&text).ok_or(Error::NotFound)?;
        if u.owner != owner || u.id != id {
            return Err(Error::NotFound);
        }
        Ok(u)
    }

    /// Every upload `owner` has here.
    pub fn list(&self, owner: i64) -> Vec<Upload> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                self.get(id, owner).ok()
            })
            .collect()
    }

    /// Bytes the server has of an upload.
    pub fn received(&self, u: &Upload) -> u64 {
        fs::metadata(self.part(&u.id)).map_or(0, |m| m.len())
    }

    /// Where the bytes of a finished upload are, for the worker.
    pub fn bytes_of(&self, u: &Upload) -> PathBuf {
        self.part(&u.id)
    }

    /// Writes the description, atomically.
    fn save(&self, u: &Upload) -> io::Result<()> {
        let tmp = self.dir.join(format!("{}.json.tmp", u.id));
        fs::write(&tmp, to_json(u).to_string())?;
        crate::system::rename(tmp, self.json(&u.id))
    }

    /// Appends to a file upload what `body` holds, which must start at
    /// `offset`. Returns the new length; an error from `body` keeps what
    /// was written before it (the upload goes on from there).
    pub fn append(&self, u: &Upload, offset: u64, body: &mut dyn Read) -> Result<u64, Error> {
        if u.kind != Kind::File || u.done {
            return Err(Error::Refused("not a file upload in progress".into()));
        }
        let mut f = OpenOptions::new().append(true).open(self.part(&u.id))?;
        let have = f.metadata()?.len();
        if have != offset {
            return Err(Error::Offset(have));
        }
        let mut buf = vec![0u8; 256 * 1024];
        let mut len = have;
        loop {
            let n = match body.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    f.sync_data()?;
                    return Err(Error::Cut(len));
                }
            };
            if len + n as u64 > u.size {
                f.sync_data()?;
                return Err(Error::Refused(format!(
                    "more than the {} bytes it was said to be",
                    u.size
                )));
            }
            f.write_all(&buf[..n])?;
            len += n as u64;
        }
        f.sync_data()?;
        Ok(len)
    }

    /// Adds one image, video or metadata file to a pack. It is taken whole
    /// or not at all.
    pub fn add_member(
        &self,
        u: &mut Upload,
        name: &str,
        body: &mut dyn Read,
    ) -> Result<usize, Error> {
        self.add_member_of(u, name, body, None)
    }

    /// Adds several members to a pack from one body that holds them back to
    /// back, each `(name, length)` in order: one request for a run of small
    /// photos instead of one each. A member the pack has already (sent by
    /// an earlier try cut off part-way) is read past, so the same run can
    /// be sent again. Returns the pack's member count.
    pub fn add_members(
        &self,
        u: &mut Upload,
        list: &[(String, u64)],
        body: &mut dyn Read,
    ) -> Result<usize, Error> {
        for (name, len) in list {
            let mut part = (&mut *body).take(*len);
            match self.may_add(u, name) {
                Err(Error::Duplicate) => {
                    let got = io::copy(&mut part, &mut io::sink()).map_err(|_| Error::Cut(0))?;
                    if got != *len {
                        return Err(Error::Cut(0));
                    }
                }
                Err(e) => return Err(e),
                Ok(_) => {
                    self.add_member_of(u, name, &mut part, Some(*len))?;
                }
            }
        }
        Ok(u.members.len())
    }

    fn add_member_of(
        &self,
        u: &mut Upload,
        name: &str,
        body: &mut dyn Read,
        expect: Option<u64>,
    ) -> Result<usize, Error> {
        let name = self.may_add(u, name)?;
        // The member first goes to its own file: its size and CRC must be in
        // the local header before its bytes.
        let page = self.page(&u.id);
        let max = largest(&name);
        let mut crc = Crc32::default();
        let mut size: u64 = 0;
        {
            let mut out = File::create(&page)?;
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                let n = match body.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        let _ = crate::system::remove_file(&page);
                        return Err(Error::Cut(size));
                    }
                };
                size += n as u64;
                if size > max {
                    let _ = crate::system::remove_file(&page);
                    return Err(Error::Refused(too_big(&name)));
                }
                crc.update(&buf[..n]);
                out.write_all(&buf[..n])?;
            }
        }
        if expect.is_some_and(|e| e != size) {
            // The body ended before this member did: not taken.
            let _ = crate::system::remove_file(&page);
            return Err(Error::Cut(size));
        }
        u.pending = None;
        self.take_page(u, name, crc.finish(), size)
    }

    /// Adds a piece of a big member (a video) to a pack: `body` holds its
    /// bytes from `at` on, of `size` in all. Returns the bytes the server
    /// has of it, and the pack's member count once the last piece is in.
    /// A piece cut off keeps what came before the cut.
    pub fn add_piece(
        &self,
        u: &mut Upload,
        name: &str,
        at: u64,
        size: u64,
        body: &mut dyn Read,
    ) -> Result<(u64, Option<usize>), Error> {
        let name = self.may_add(u, name)?;
        if size == 0 || size > largest(&name) {
            return Err(Error::Refused(too_big(&name)));
        }
        let offset = self.end_of_members(u);
        let start = offset + zipout::header_len(&name, size);
        let same = u
            .pending
            .as_ref()
            .is_some_and(|p| p.name == name && p.size == size);
        if !same {
            if at != 0 {
                return Err(Error::Offset(0));
            }
            let zip = OpenOptions::new().write(true).open(self.part(&u.id))?;
            zip.set_len(offset)?;
            let mut zip = OpenOptions::new().append(true).open(self.part(&u.id))?;
            zip.write_all(&zipout::local_header(&name, 0, size))?;
            u.pending = Some(Pending {
                name: name.clone(),
                size,
                received: 0,
                crc: 0,
            });
        }
        let p = u.pending.as_mut().expect("set above");
        if at != p.received {
            return Err(Error::Offset(p.received));
        }
        // Whatever is past what was counted came from a write not saved.
        let zip = OpenOptions::new().write(true).open(self.part(&u.id))?;
        zip.set_len(start + p.received)?;
        let mut out = OpenOptions::new().append(true).open(self.part(&u.id))?;
        let mut crc = Crc32::resume(p.crc);
        let mut buf = vec![0u8; 256 * 1024];
        let mut len = p.received;
        let mut cut = false;
        loop {
            let n = match body.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    cut = true;
                    break;
                }
            };
            if len + n as u64 > size {
                // Not counted, so cut off before the next piece.
                return Err(Error::Refused(format!(
                    "{name}: more than the {size} bytes it was said to be"
                )));
            }
            out.write_all(&buf[..n])?;
            crc.update(&buf[..n]);
            len += n as u64;
        }
        out.sync_data()?;
        p.received = len;
        p.crc = crc.finish();
        if cut {
            self.save(u)?;
            return Err(Error::Cut(len));
        }
        if len < size {
            self.save(u)?;
            return Ok((len, None));
        }
        // The last piece: its CRC goes into the local header.
        let crc = p.crc;
        let mut zip = OpenOptions::new().write(true).open(self.part(&u.id))?;
        zip.seek(SeekFrom::Start(offset + zipout::CRC_AT))?;
        zip.write_all(&crc.to_le_bytes())?;
        zip.sync_data()?;
        u.pending = None;
        u.members.push(Member {
            name,
            crc,
            size,
            offset,
        });
        self.save(u)?;
        Ok((size, Some(u.members.len())))
    }

    /// Where the next member's local header goes.
    fn end_of_members(&self, u: &Upload) -> u64 {
        u.members.last().map_or(0, zipout::end_of)
    }

    fn page(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.page"))
    }

    /// The member name `name` gets in the pack `u`, if it may be added.
    fn may_add(&self, u: &Upload, name: &str) -> Result<String, Error> {
        if u.kind != Kind::Pack || u.done {
            return Err(Error::Refused("not a pack in progress".into()));
        }
        let name = member_name(name).ok_or_else(|| {
            Error::Refused(format!("{name}: not an image, a video or a metadata file"))
        })?;
        if u.members.iter().any(|m| m.name.eq_ignore_ascii_case(&name)) {
            return Err(Error::Duplicate);
        }
        if u.members.len() >= MAX_PAGES {
            return Err(Error::Refused(format!(
                "a pack holds at most {MAX_PAGES} files"
            )));
        }
        Ok(name)
    }

    /// Moves `<id>.page`, whole, into the pack as `name`.
    fn take_page(&self, u: &mut Upload, name: String, crc: u32, size: u64) -> Result<usize, Error> {
        let page = self.page(&u.id);
        // Whatever follows the last member taken is from one cut off
        // before: written over.
        let end = self.end_of_members(u);
        let zip = OpenOptions::new().write(true).open(self.part(&u.id))?;
        zip.set_len(end)?;
        let mut zip = OpenOptions::new().append(true).open(self.part(&u.id))?;
        zip.write_all(&zipout::local_header(&name, crc, size))?;
        io::copy(&mut File::open(&page)?, &mut zip)?;
        zip.sync_data()?;
        let _ = crate::system::remove_file(&page);
        u.members.push(Member {
            name,
            crc,
            size,
            offset: end,
        });
        self.save(u)?;
        Ok(u.members.len())
    }

    /// Marks an upload as whole: a file must have all its bytes; a pack gets
    /// its central directory and must hold at least one image.
    pub fn finish(&self, u: &mut Upload) -> Result<(), Error> {
        if u.done {
            return Ok(());
        }
        match u.kind {
            Kind::File => {
                let have = self.received(u);
                if have != u.size {
                    return Err(Error::Offset(have));
                }
            }
            Kind::Pack => {
                if !u.members.iter().any(|m| {
                    crate::archive::is_page_name(&m.name) || crate::video::is_video_name(&m.name)
                }) {
                    return Err(Error::Refused("no images or videos in it".into()));
                }
                let end = self.end_of_members(u);
                let f = OpenOptions::new().write(true).open(self.part(&u.id))?;
                f.set_len(end)?;
                let mut f = OpenOptions::new().append(true).open(self.part(&u.id))?;
                f.write_all(&zipout::central_directory(&u.members, end, 0xFFFF_FFFF))?;
                f.sync_data()?;
                u.size = self.received(u);
            }
        }
        u.done = true;
        self.save(u)?;
        Ok(())
    }

    /// Removes an upload.
    pub fn remove(&self, u: &Upload) {
        for p in [self.part(&u.id), self.json(&u.id), self.page(&u.id)] {
            let _ = crate::system::remove_file(p);
        }
    }
}

pub fn to_json(u: &Upload) -> Value {
    json!({
        "id": u.id,
        "owner": u.owner,
        "library": u.library,
        "kind": u.kind.as_str(),
        "name": u.name,
        "size": u.size,
        "batch": u.batch,
        "done": u.done,
        "members": u.members.iter().map(|m| json!([m.name, m.crc, m.size, m.offset])).collect::<Vec<_>>(),
        "pending": u.pending.as_ref().map(|p| json!([p.name, p.size, p.received, p.crc])),
    })
}

fn parse(text: &str) -> Option<Upload> {
    let v: Value = serde_json::from_str(text).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let members = v
        .get("members")?
        .as_array()?
        .iter()
        .map(|m| {
            Some(Member {
                name: m.get(0)?.as_str()?.to_owned(),
                crc: u32::try_from(m.get(1)?.as_u64()?).ok()?,
                size: m.get(2)?.as_u64()?,
                offset: m.get(3)?.as_u64()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Upload {
        id: s("id")?,
        owner: v.get("owner")?.as_i64()?,
        library: s("library")?,
        kind: Kind::parse(&s("kind")?)?,
        name: s("name")?,
        size: v.get("size")?.as_u64()?,
        batch: s("batch").unwrap_or_default(),
        members,
        pending: v.get("pending").and_then(|p| {
            Some(Pending {
                name: p.get(0)?.as_str()?.to_owned(),
                size: p.get(1)?.as_u64()?,
                received: p.get(2)?.as_u64()?,
                crc: u32::try_from(p.get(3)?.as_u64()?).ok()?,
            })
        }),
        done: v.get("done")?.as_bool()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::zip;

    struct Breaks<'a>(&'a [u8], usize);

    impl Read for Breaks<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.1 == 0 {
                return Err(io::ErrorKind::ConnectionReset.into());
            }
            let n = buf.len().min(self.1).min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            self.1 -= n;
            Ok(n)
        }
    }

    fn staging(name: &str) -> Staging {
        let dir = std::env::temp_dir().join(format!("koma-staging-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Staging::new(&dir)
    }

    #[test]
    fn a_file_goes_on_where_it_stopped() {
        let s = staging("file");
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let mut u = s
            .create(
                1,
                "manga",
                Kind::File,
                "Starfall 01.cbz",
                data.len() as u64,
                "b1",
            )
            .unwrap();
        assert!(matches!(
            s.append(&u, 0, &mut Breaks(&data, 40_000)),
            Err(Error::Cut(40_000))
        ));
        assert!(matches!(
            s.append(&u, 0, &mut &data[..]),
            Err(Error::Offset(40_000))
        ));
        assert_eq!(s.append(&u, 40_000, &mut &data[40_000..]).unwrap(), 100_000);
        s.finish(&mut u).unwrap();
        assert_eq!(fs::read(s.bytes_of(&u)).unwrap(), data);
        assert!(
            matches!(s.get(&u.id, 2), Err(Error::NotFound)),
            "another account"
        );
        assert!(s.get(&u.id, 1).unwrap().done);
    }

    #[test]
    fn a_file_cannot_grow_past_its_size() {
        let s = staging("size");
        let u = s.create(1, "manga", Kind::File, "a.cbz", 10, "").unwrap();
        assert!(matches!(
            s.append(&u, 0, &mut &[0u8; 11][..]),
            Err(Error::Refused(_))
        ));
        assert!(
            s.create(1, "manga", Kind::File, "big.cbz", MAX_FILE + 1, "")
                .is_err()
        );
    }

    #[test]
    fn a_video_comes_in_pieces_and_goes_on_after_a_cut() {
        let s = staging("piece");
        let mut u = s
            .create(1, "cosplay", Kind::Pack, "Mirelle - Beach.zip", 0, "")
            .unwrap();
        let video: Vec<u8> = (0..50_000u32).map(|i| (i % 253) as u8).collect();
        s.add_member(&mut u, "001.jpg", &mut &b"page one"[..])
            .unwrap();
        let size = video.len() as u64;
        assert!(matches!(
            s.add_piece(&mut u, "clip.mp4", 0, size, &mut &video[..20_000]),
            Ok((20_000, None))
        ));
        assert!(matches!(
            s.add_piece(
                &mut u,
                "clip.mp4",
                20_000,
                size,
                &mut Breaks(&video[20_000..40_000], 5_000)
            ),
            Err(Error::Cut(25_000))
        ));
        // Read back from disk, as the next request does.
        let mut u = s.get(&u.id, 1).unwrap();
        assert!(matches!(
            s.add_piece(&mut u, "clip.mp4", 20_000, size, &mut &video[20_000..]),
            Err(Error::Offset(25_000))
        ));
        assert!(matches!(
            s.add_piece(&mut u, "clip.mp4", 25_000, size, &mut &video[25_000..]),
            Ok((50_000, Some(2)))
        ));
        assert!(matches!(
            s.add_piece(&mut u, "big.mp4", 0, MAX_VIDEO + 1, &mut &b""[..]),
            Err(Error::Refused(_))
        ));
        assert!(matches!(
            s.add_piece(&mut u, "big.jpg", 0, MAX_PAGE + 1, &mut &b""[..]),
            Err(Error::Refused(_))
        ));
        s.add_member(&mut u, "002.jpg", &mut &b"page two"[..])
            .unwrap();
        s.finish(&mut u).unwrap();
        let path = s.bytes_of(&u);
        let entries = zip::read_file_index(&path, &zip::Limits::default()).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["001.jpg", "clip.mp4", "002.jpg"]);
        let file = fs::read(&path).unwrap();
        let e = &entries[1];
        assert_eq!(e.crc32, crate::archive::crc32::checksum(&video));
        let at = e.data_offset as usize;
        assert_eq!(&file[at..at + video.len()], &video[..]);
    }

    #[test]
    fn a_pack_of_videos_alone_can_finish() {
        let s = staging("videos");
        let mut u = s
            .create(1, "cosplay", Kind::Pack, "Mirelle - Clips.zip", 0, "")
            .unwrap();
        s.add_member(&mut u, "a.mp4", &mut &b"not really a video"[..])
            .unwrap();
        s.finish(&mut u).unwrap();
        assert!(u.done);
    }

    #[test]
    fn a_pack_is_a_zip_koma_reads_and_a_cut_image_is_sent_again() {
        let s = staging("pack");
        let mut u = s
            .create(1, "cosplay", Kind::Pack, "Starfall Bunny.zip", 0, "")
            .unwrap();
        s.add_member(&mut u, "Set/001.jpg", &mut &b"page one"[..])
            .unwrap();
        assert!(matches!(
            s.add_member(&mut u, "002.jpg", &mut Breaks(b"page two", 3)),
            Err(Error::Cut(3))
        ));
        s.add_member(&mut u, "002.jpg", &mut &b"page two"[..])
            .unwrap();
        assert!(matches!(
            s.add_member(&mut u, "001.JPG", &mut &b"x"[..]),
            Err(Error::Duplicate)
        ));
        for bad in ["run.sh", "../.hidden.jpg", "pack.json"] {
            assert!(
                matches!(
                    s.add_member(&mut u, bad, &mut &b"x"[..]),
                    Err(Error::Refused(_))
                ),
                "{bad}"
            );
        }
        s.add_member(&mut u, "metadata.json", &mut &b"{}"[..])
            .unwrap();
        // The server restarts: the description is read back from its file.
        let mut u = s.get(&u.id, 1).unwrap();
        s.finish(&mut u).unwrap();
        let path = s.bytes_of(&u);
        let index = zip::read_file_index(&path, &zip::Limits::default()).unwrap();
        let names: Vec<&str> = index.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["001.jpg", "002.jpg", "metadata.json"]);
        assert!(index.iter().all(|e| e.method == zip::Method::Stored));
    }

    #[test]
    fn a_run_of_members_goes_in_one_body_and_can_be_sent_again() {
        let s = staging("run");
        let mut u = s
            .create(1, "cosplay", Kind::Pack, "Mirelle - Starfall.zip", 0, "")
            .unwrap();
        let run = |names: &[(&str, u64)]| -> Vec<(String, u64)> {
            names.iter().map(|(n, l)| ((*n).to_owned(), *l)).collect()
        };
        let all = run(&[("001.jpg", 3), ("002.jpg", 4), ("003.jpg", 2)]);
        // Cut off in the second member: the first stays, the second does not.
        assert!(matches!(
            s.add_members(&mut u, &all, &mut Breaks(b"onetwo!xy", 5)),
            Err(Error::Cut(_))
        ));
        assert_eq!(u.members.len(), 1);
        // The body ends early: what is short is not taken.
        assert!(matches!(
            s.add_members(&mut u, &all, &mut &b"onetwo!x"[..]),
            Err(Error::Cut(_))
        ));
        assert_eq!(u.members.len(), 2);
        // Sent again whole: what is there is read past.
        assert_eq!(
            s.add_members(&mut u, &all, &mut &b"onetwo!xy"[..]).unwrap(),
            3
        );
        s.finish(&mut u).unwrap();
        let index = zip::read_file_index(&s.bytes_of(&u), &zip::Limits::default()).unwrap();
        let names: Vec<&str> = index.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["001.jpg", "002.jpg", "003.jpg"]);
        assert_eq!(index[1].uncompressed_size, 4);
    }

    #[test]
    fn an_empty_pack_is_refused_and_old_uploads_are_swept() {
        let s = staging("sweep");
        let mut u = s
            .create(1, "cosplay", Kind::Pack, "Empty.zip", 0, "")
            .unwrap();
        s.add_member(&mut u, "metadata.json", &mut &b"{}"[..])
            .unwrap();
        assert!(matches!(s.finish(&mut u), Err(Error::Refused(_))));
        s.sweep(SystemTime::now() + STALE + Duration::from_secs(60));
        assert!(matches!(s.get(&u.id, 1), Err(Error::NotFound)));
        assert!(s.list(1).is_empty());
    }
}
