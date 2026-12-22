//! Whether an update of Koma-1 is genuine. Each release has a small text
//! beside its installer, `koma-update.txt`:
//!
//! ```text
//! koma-1 update
//! version 1.1.0
//! size 12166144
//! sha256 <64 hex digits>
//! signature <128 hex digits>
//! ```
//!
//! The signature (Ed25519) is over every line before it, by a key that is
//! not on GitHub's release page: someone who can only change a release cannot
//! make one. It covers the version too, so an old installer cannot pass for
//! a new one. The server checks it before it says there is an update and
//! after it has downloaded one; the icon checks it again before it starts the
//! installer, which gets an administrator's rights.

use std::fmt;
use std::io::{self, Read};

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

/// The keys a release may be signed with (Ed25519, 32 bytes each). The secret
/// half is the project's `KOMA_UPDATE_KEY`: docs/development.md, "The update
/// key". To change keys, a release signed with the old one must list the new.
/// With none, Koma-1 looks for no updates.
pub const KEYS: &[[u8; 32]] = &[[
    0x72, 0x10, 0x33, 0x29, 0x79, 0x98, 0x9a, 0x48, 0x9e, 0xf3, 0x2f, 0xa1, 0x2d, 0x33, 0x55, 0xbb,
    0xc9, 0x40, 0x6e, 0xa0, 0x8b, 0x58, 0x75, 0xdd, 0x8f, 0x1c, 0x77, 0x4f, 0x74, 0xd0, 0xf4, 0x08,
]];

/// The signed text's name, in a release and in the folder an update waits in.
pub const FILE: &str = "koma-update.txt";
/// Where the server leaves an update for the icon, in the data folder.
pub const FOLDER: &str = "start/update";
/// The signed text is never longer.
pub const MAX_TEXT: u64 = 1024;
/// Nor an installer.
const MAX_SIZE: u64 = 1 << 30;

const TITLE: &str = "koma-1 update";

/// A version: `1.2.3`, or on trial, `1.2.3-rc.1`, which comes before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    numbers: [u32; 3],
    /// Not on trial.
    whole: bool,
}

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let (numbers, trial) = match s.split_once('-') {
            Some((n, t)) => (n, Some(t)),
            None => (s, None),
        };
        if trial.is_some_and(str::is_empty) {
            return None;
        }
        let mut parts = numbers.split('.').map(|n| {
            let digits = (1..=6).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| n.parse().ok()).flatten()
        });
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self {
            numbers,
            whole: trial.is_none(),
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = self.numbers;
        write!(f, "{a}.{b}.{c}")
    }
}

/// A release, as its signed text has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: Version,
    /// The installer's bytes.
    pub size: u64,
    sha256: [u8; 32],
}

impl Update {
    /// Reads a signed text; refused unless one of `keys` signed it.
    pub fn read(text: &str, keys: &[[u8; 32]]) -> Result<Self, String> {
        let bad = || "it is not an update of Koma-1".to_owned();
        // A download may have changed nothing, line ends included.
        let at = text.rfind("signature ").ok_or_else(bad)?;
        let (signed, last) = text.split_at(at);
        let signature = last
            .strip_prefix("signature ")
            .and_then(|l| l.strip_suffix('\n'))
            .and_then(hex::<64>)
            .ok_or_else(bad)?;
        let signature = Signature::from_bytes(&signature);
        let genuine = keys
            .iter()
            .filter_map(|k| VerifyingKey::from_bytes(k).ok())
            .any(|k| k.verify_strict(signed.as_bytes(), &signature).is_ok());
        if !genuine {
            return Err("its signature is not Koma-1's".into());
        }
        // Signed by us, and still read strictly.
        let mut lines = signed.split_terminator('\n');
        let mut line = |name: &str| lines.next()?.strip_prefix(name);
        (|| {
            line(TITLE).filter(|rest| rest.is_empty())?;
            Some(Self {
                version: Version::parse(line("version ")?).filter(|v| v.whole)?,
                size: line("size ")?.parse().ok().filter(|s| *s <= MAX_SIZE)?,
                sha256: hex(line("sha256 ")?)?,
            })
        })()
        .ok_or_else(bad)
    }

    /// The installer's file name.
    pub fn installer(&self) -> String {
        format!("Koma-1-{}-setup.exe", self.version)
    }

    /// Whether it is newer than the version `current`. A version that cannot
    /// be read is updated by hand.
    pub fn newer_than(&self, current: &str) -> bool {
        Version::parse(current).is_some_and(|c| self.version > c)
    }

    /// Whether `installer` is the one signed for, byte for byte.
    pub fn check(&self, installer: &mut impl Read) -> io::Result<bool> {
        let mut sum = Sum::default();
        let mut buf = vec![0; 64 << 10];
        loop {
            match installer.read(&mut buf)? {
                0 => return Ok(sum.is(self)),
                n => sum.add(&buf[..n]),
            }
            if sum.size > self.size {
                return Ok(false);
            }
        }
    }
}

/// An installer's size and hash, as its bytes come in.
#[derive(Default)]
pub struct Sum {
    hash: Sha256,
    pub size: u64,
}

impl Sum {
    pub fn add(&mut self, bytes: &[u8]) {
        self.hash.update(bytes);
        self.size += bytes.len() as u64;
    }

    /// Whether these were the bytes `update` was signed for.
    pub fn is(self, update: &Update) -> bool {
        self.size == update.size && self.hash.finalize()[..] == update.sha256
    }
}

/// `N` bytes from exactly 2 x `N` hex digits.
fn hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    if s.len() != 2 * N || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// Signs an update as the release workflow does: for tests.
#[doc(hidden)]
pub fn sign_for_tests(secret: &[u8; 32], version: &str, installer: &[u8]) -> (String, [u8; 32]) {
    use ed25519_dalek::{Signer, SigningKey};
    use std::fmt::Write;
    let key = SigningKey::from_bytes(secret);
    let mut text = format!(
        "{TITLE}\nversion {version}\nsize {}\nsha256 ",
        installer.len()
    );
    for b in Sha256::digest(installer) {
        let _ = write!(text, "{b:02x}");
    }
    text.push('\n');
    let signature = key.sign(text.as_bytes());
    text.push_str("signature ");
    for b in signature.to_bytes() {
        let _ = write!(text, "{b:02x}");
    }
    text.push('\n');
    (text, key.verifying_key().to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: [u8; 32] = [7; 32];

    #[test]
    fn versions_in_order() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("1.0.0") < v("1.0.1"));
        assert!(v("1.9.0") < v("1.10.0"));
        assert!(v("1.1.0-rc.1") < v("1.1.0"));
        assert!(v("1.0.9") < v("1.1.0-rc.1"));
        assert_eq!(v("1.10.0").to_string(), "1.10.0");
        for bad in [
            "", "1", "1.0", "1.0.0.0", "1.0.x", "v1.0.0", "1.0.0-", "1..0", "+1.0.0", "1.0.0 ",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_signed_update_is_read() {
        let (text, key) = sign_for_tests(&SECRET, "1.1.0", b"installer");
        let u = Update::read(&text, &[[9; 32], key]).unwrap();
        assert_eq!(u.installer(), "Koma-1-1.1.0-setup.exe");
        assert!(u.newer_than("1.0.0") && u.newer_than("1.1.0-rc.2"));
        assert!(!u.newer_than("1.1.0") && !u.newer_than("1.2.0") && !u.newer_than("?"));
        assert!(u.check(&mut &b"installer"[..]).unwrap());
        assert!(!u.check(&mut &b"Installer"[..]).unwrap());
        assert!(!u.check(&mut &b"installer and more"[..]).unwrap());
        assert!(!u.check(&mut &b"install"[..]).unwrap());
    }

    #[test]
    fn anything_else_is_refused() {
        let (text, key) = sign_for_tests(&SECRET, "1.1.0", b"installer");
        // Another version, another file, another key, no key.
        for other in [
            text.replace("1.1.0", "1.2.0"),
            text.replace("size 9", "size 8"),
            text.replace("koma-1 update\n", "koma-1 update\nmore\n"),
            text.trim_end().to_owned(),
            format!("{text}{text}"),
            text.replace('\n', "\r\n"),
            "signature ".into(),
            String::new(),
        ] {
            assert!(Update::read(&other, &[key]).is_err(), "{other}");
        }
        assert!(Update::read(&text, &[sign_for_tests(&[8; 32], "1.1.0", b"").1]).is_err());
        assert!(Update::read(&text, &[]).is_err());
        // Signed, but not what a release's text says.
        for version in ["1.1.0-rc.1", "../../1", "1.1"] {
            let (text, key) = sign_for_tests(&SECRET, version, b"installer");
            assert!(Update::read(&text, &[key]).is_err(), "{version}");
        }
    }

    #[test]
    fn the_keys_are_keys() {
        for k in KEYS {
            let key = VerifyingKey::from_bytes(k).expect("a point on the curve");
            assert!(!key.is_weak());
        }
    }
}
