//! Accounts: who is asking, and what they may do. `<data>/accounts.db`, a
//! SQLite database of its own, is the only thing `koma serve` writes:
//! accounts, sessions, sign-in links, passkeys, what each account keeps
//! (reading positions, reader settings) and a queue of library-setting
//! changes that the worker applies to the catalogue. The catalogue stays the
//! worker's alone.
//!
//! Secrets are stored only as hashes: a session or sign-in link is a random
//! 32-byte token whose BLAKE3 hash is the key; passwords are argon2id
//! strings ([`crate::password`]).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

pub use rusqlite::Error;

const SCHEMA_VERSION: i64 = 9;

/// Schema 3 to 4: variant widths in library settings.
const WIDTHS: &str = "ALTER TABLE setting_changes ADD COLUMN widths INTEGER NOT NULL DEFAULT 7;";
/// Schema 8 to 9: screen copy setting in library settings (crate::copies);
/// `widths` is no longer read.
const SCREEN: &str = "ALTER TABLE setting_changes ADD COLUMN screen INTEGER NOT NULL DEFAULT 2560;";

/// Schema 4 to 5: the roles are admin, user and guest (M9). A curator, who
/// organised the shared libraries, is a user, who organises only their own;
/// a reader is a guest.
const ROLES: &str = "UPDATE accounts SET role = CASE role
    WHEN 'reader' THEN 'guest' WHEN 'curator' THEN 'user' ELSE role END;";

/// Schema 5 to 6 (M9, wave 2e): takeouts. Only their plan is kept (which
/// book file goes in which chunk, under which name, and the small files
/// made for them); the chunks are made while they are downloaded.
const TAKEOUTS: &str = "CREATE TABLE IF NOT EXISTS takeouts (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    account   INTEGER NOT NULL,
    title     TEXT NOT NULL,          -- 'Manga, Sketchbooks'
    made      INTEGER NOT NULL,
    expires   INTEGER NOT NULL,       -- downloadable until then (7 days)
    plan      TEXT NOT NULL           -- JSON: crate::takeout::Plan
);";

/// Schema 6 to 7 (U, wave 0-2): each account's colour theme, and whether
/// it follows the system's light and dark (Paper when light).
const THEME: &str = "ALTER TABLE accounts ADD COLUMN theme TEXT NOT NULL DEFAULT 'afterglow';
ALTER TABLE accounts ADD COLUMN follow INTEGER NOT NULL DEFAULT 0;";

/// Schema 7 to 8 (U, wave 4-2): each account's recent searches.
const SEARCHES: &str = "CREATE TABLE IF NOT EXISTS searches (
    account   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    query     TEXT NOT NULL,
    at        INTEGER NOT NULL,
    PRIMARY KEY (account, query)
) WITHOUT ROWID;";

/// Recent searches an account keeps; older ones are forgotten.
pub const RECENT_SEARCHES: usize = 8;

/// An account's columns, in the order [`Accounts::account`] reads them.
const ACCOUNT: &str = "id, name, role, password, created, seen, theme, follow";

const SCHEMA: &str = "
CREATE TABLE meta (
    key    TEXT PRIMARY KEY,
    value  BLOB NOT NULL
) WITHOUT ROWID;
CREATE TABLE accounts (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused
    name      TEXT NOT NULL UNIQUE,  -- [a-z0-9._-], also its folder /library/~name
    role      TEXT NOT NULL,         -- 'guest', 'user' or 'admin' (one admin)
    password  TEXT,                  -- argon2id; NULL until set (a sign-in link, or the proxy)
    created   INTEGER NOT NULL,      -- unix seconds
    seen      INTEGER                -- last request, to the nearest few minutes
);
CREATE TABLE sessions (
    hash      BLOB PRIMARY KEY,      -- BLAKE3 of the cookie's token
    account   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    keep      INTEGER NOT NULL,      -- 1: 'keep me signed in'
    created   INTEGER NOT NULL,
    seen      INTEGER NOT NULL,
    agent     TEXT NOT NULL,         -- 'Firefox on Linux', from the User-Agent
    addr      TEXT NOT NULL          -- where it was last seen from
) WITHOUT ROWID;
CREATE INDEX sessions_account ON sessions(account);
CREATE TABLE links (
    hash      BLOB PRIMARY KEY,      -- BLAKE3 of the link's token
    account   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    expires   INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE passkeys (
    id        BLOB PRIMARY KEY,      -- the credential id
    account   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name      TEXT NOT NULL,
    alg       INTEGER NOT NULL,      -- COSE: -7 ES256, -8 EdDSA
    key       BLOB NOT NULL,         -- SEC1 point (ES256) or 32 bytes (EdDSA)
    counter   INTEGER NOT NULL,
    added     INTEGER NOT NULL,
    used      INTEGER
) WITHOUT ROWID;
CREATE INDEX passkeys_account ON passkeys(account);
CREATE TABLE challenges (
    hash      BLOB PRIMARY KEY,      -- BLAKE3 of the challenge
    kind      TEXT NOT NULL,         -- 'create' or 'get'
    account   INTEGER,               -- who is adding a passkey; NULL to sign in
    expires   INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE failures (
    name      TEXT PRIMARY KEY,      -- a name tried at sign-in
    count     INTEGER NOT NULL,      -- wrong passwords in a row
    last      INTEGER NOT NULL
) WITHOUT ROWID;
-- What an account keeps between devices: reading positions, reader
-- settings (crate::kept says which keys).
CREATE TABLE kept (
    account   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    key       TEXT NOT NULL,
    value     TEXT NOT NULL,
    at        INTEGER NOT NULL,
    PRIMARY KEY (account, key)
) WITHOUT ROWID;
-- Library settings changed in the UI; the worker writes them into the
-- catalogue and remembers the last id it applied.
CREATE TABLE setting_changes (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    folder    TEXT NOT NULL,
    name      TEXT NOT NULL,
    kind      TEXT NOT NULL,
    direction TEXT NOT NULL,         -- 'rtl' or 'ltr'
    colour    TEXT NOT NULL,         -- a name from crate::libraries::COLOURS
    account   INTEGER,
    at        INTEGER NOT NULL,
    widths    INTEGER NOT NULL DEFAULT 7 -- no longer read: `screen` (schema 9)
);
";

/// Schema 1 to 2: the queue of changes to the library (organising), which
/// the worker carries out; `koma serve` writes them and their pause or
/// cancel, the worker records how each goes in the catalogue.
const OPS: &str = "CREATE TABLE ops (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    account   INTEGER,
    by        TEXT NOT NULL,          -- the account's name, kept if it is removed
    kind      TEXT NOT NULL,          -- see crate::organise
    payload   TEXT NOT NULL,          -- JSON
    title     TEXT NOT NULL,          -- 'Move 3 books of Starfall to Starfall Zero'
    control   TEXT NOT NULL DEFAULT '',  -- '', 'pause', 'cancel', or 'now' (run outside the night window)
    created   INTEGER NOT NULL
);";

/// Schema 2 to 3: names a curator chose to keep as they are, out of the
/// fix-up queue.
const KEPT_NAMES: &str = "CREATE TABLE kept_names (
    path      TEXT PRIMARY KEY,       -- relative to the library
    account   INTEGER,
    at        INTEGER NOT NULL
) WITHOUT ROWID;";

/// A session kept with 'keep me signed in' lasts this long after it was
/// last used.
pub const KEEP_SECS: i64 = 90 * 24 * 60 * 60;
/// A session without it lasts until the browser closes (its cookie has no
/// expiry), and at most this long after it was last used.
pub const BRIEF_SECS: i64 = 24 * 60 * 60;
/// A sign-in link works once, for this long.
pub const LINK_SECS: i64 = 24 * 60 * 60;
/// A passkey challenge is answered within this long.
pub const CHALLENGE_SECS: i64 = 5 * 60;
/// After this many wrong passwords in a row, a name waits [`WAIT_SECS`]
/// before each next try.
pub const MAX_FAILURES: i64 = 5;
pub const WAIT_SECS: i64 = 60;
/// `seen` is written at most this often per session.
pub const SEEN_EVERY: i64 = 5 * 60;
/// Most keys one account may keep.
pub const MAX_KEPT: i64 = 200_000;

/// What an account may do (docs/prototype/m9-progress.md, "Managed storage"). One rule under
/// them: a shared library is the admin's to keep, a private one its owner's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// Reads and downloads the shared libraries. Every account after the
    /// admin starts as one.
    Guest,
    /// A guest who also keeps private libraries of their own, as they please.
    User,
    /// The one admin: the shared libraries and the accounts.
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Guest => "guest",
            Role::User => "user",
            Role::Admin => "admin",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        Some(match s {
            "guest" => Role::Guest,
            "user" => Role::User,
            "admin" => Role::Admin,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub role: Role,
    /// Has a password (a new account has none until its link is used; one
    /// made by the proxy may never have one).
    pub password: Option<String>,
    pub created: i64,
    pub seen: Option<i64>,
    /// Its colour theme.
    pub theme: crate::ui::Theme,
    /// Follows the system's light and dark: Paper when it is light.
    pub follow: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub hash: [u8; 32],
    pub keep: bool,
    pub created: i64,
    pub seen: i64,
    pub agent: String,
    pub addr: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passkey {
    pub id: Vec<u8>,
    pub account: i64,
    pub name: String,
    pub alg: i64,
    pub key: Vec<u8>,
    pub counter: u32,
    pub added: i64,
    pub used: Option<i64>,
}

/// A change to the library, queued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op {
    pub id: i64,
    pub account: Option<i64>,
    pub by: String,
    pub kind: String,
    pub payload: String,
    pub title: String,
    pub control: String,
    pub created: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingChange {
    pub id: i64,
    pub folder: String,
    pub name: String,
    pub kind: String,
    pub direction: String,
    pub colour: String,
    /// Its screen copy setting.
    pub screen: crate::copies::Screen,
}

/// A user made a guest: its private libraries went to the trash by the
/// change `op`, kept `until` (unix seconds; `None`: until the trash is
/// emptied). How many and how big, never what is in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Demotion {
    pub by: String,
    pub at: i64,
    pub until: Option<i64>,
    pub libraries: usize,
    pub series: usize,
    pub size: u64,
    pub op: i64,
}

/// The reader's settings kept per series, by key prefix.
pub const SERIES_SETTINGS: [&str; 5] = ["dir", "mode", "fit", "shift", "bg"];

/// The reader settings an account keeps for one series.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesSettings {
    pub series: i64,
    /// When one was last changed.
    pub at: i64,
    /// `(setting, value)`, in the order of [`SERIES_SETTINGS`].
    pub settings: Vec<(String, String)>,
}

/// A takeout kept (its plan, as JSON: `crate::takeout::Plan`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Takeout {
    pub id: i64,
    pub account: i64,
    pub title: String,
    pub made: i64,
    pub expires: i64,
    pub plan: String,
}

fn takeout_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Takeout> {
    Ok(Takeout {
        id: r.get(0)?,
        account: r.get(1)?,
        title: r.get(2)?,
        made: r.get(3)?,
        expires: r.get(4)?,
        plan: r.get(5)?,
    })
}

/// Why an account could not be made.
#[derive(Debug, PartialEq, Eq)]
pub enum CreateError {
    BadName,
    Taken,
    Db(String),
}

impl From<Error> for CreateError {
    fn from(e: Error) -> Self {
        CreateError::Db(e.to_string())
    }
}

/// An account name: 1 to 32 of `a-z 0-9 . _ -`, starting with a letter or
/// digit. It is also the name of the account's folder, `/library/~name`.
/// The account name typed: an email means the name before its "@", so a
/// password manager can keep the email (`mirelle@example.com` is
/// `mirelle`). The email itself is kept nowhere. Trimmed, lower-case.
pub fn name_of(typed: &str) -> String {
    let t = typed.trim();
    t.split_once('@')
        .map_or(t, |(name, _)| name)
        .trim()
        .to_lowercase()
}

pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|&c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-')
        })
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// 32 random bytes from the operating system.
pub fn random() -> [u8; 32] {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("the operating system's random source failed");
    b
}

pub fn hash(token: &[u8]) -> [u8; 32] {
    *blake3::hash(token).as_bytes()
}

pub struct Accounts {
    conn: Connection,
}

const FILE: &str = "accounts.db";

impl Accounts {
    /// The schema this build writes.
    pub const SCHEMA: i64 = SCHEMA_VERSION;

    /// Opens (creating if needed) the accounts database, as `koma serve`
    /// does. One of an older schema is copied first
    /// ([`crate::backup::before_upgrade`]).
    pub fn open(path: &Path) -> Result<Self, Error> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version = crate::schema::not_newer(&conn, FILE, SCHEMA_VERSION)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // No temporary files: the image has no /tmp (see the catalogue's).
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        if (1..SCHEMA_VERSION).contains(&version) {
            crate::backup::before_upgrade(path, &conn, version)?;
        }
        match version {
            0 => conn.execute_batch(&format!(
                "BEGIN; {SCHEMA} {OPS} {KEPT_NAMES} {TAKEOUTS} {THEME} {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            1 => conn.execute_batch(&format!(
                "BEGIN; {OPS} {KEPT_NAMES} {WIDTHS} {ROLES} {TAKEOUTS} {THEME} {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            2 => conn.execute_batch(&format!(
                "BEGIN; {KEPT_NAMES} {WIDTHS} {ROLES} {TAKEOUTS} {THEME} {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            3 => conn.execute_batch(&format!(
                "BEGIN; {WIDTHS} {ROLES} {TAKEOUTS} {THEME} {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            4 => conn.execute_batch(&format!(
                "BEGIN; {ROLES} {TAKEOUTS} {THEME} {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            5 => conn.execute_batch(&format!(
                "BEGIN; {TAKEOUTS} {THEME} {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            6 => conn.execute_batch(&format!(
                "BEGIN; {THEME} {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            7 => conn.execute_batch(&format!(
                "BEGIN; {SEARCHES} {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            8 => conn.execute_batch(&format!(
                "BEGIN; {SCREEN} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            SCHEMA_VERSION => {}
            _ => return Err(Error::InvalidQuery),
        }
        Ok(Self { conn })
    }

    /// Opens it read-only, as the worker does to read queued changes.
    /// `None` if it does not exist yet.
    pub fn open_read_only(path: &Path) -> Result<Option<Self>, Error> {
        if !path.exists() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            return Ok(None);
        }
        Ok(Some(Self { conn }))
    }

    /// Fails if the accounts cannot be read, or their schema is no longer
    /// this build's ([`crate::schema::Mismatch`]).
    pub fn check(&self) -> Result<(), Error> {
        crate::schema::same(&self.conn, FILE, SCHEMA_VERSION)
    }

    /// Numbers the changes queued from now on after `last`.
    pub fn number_ops_after(&self, last: i64) -> Result<(), Error> {
        self.conn.execute_batch(&format!(
            "BEGIN;
             INSERT INTO sqlite_sequence (name, seq) SELECT 'ops', 0
                 WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'ops');
             UPDATE sqlite_sequence SET seq = max(seq, {last}) WHERE name = 'ops';
             COMMIT;"
        ))
    }

    /// The key that signs session cookies, made the first time it is asked
    /// for.
    pub fn key(&self) -> Result<[u8; 32], Error> {
        let found: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'cookie-key'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(k) = found.and_then(|k| <[u8; 32]>::try_from(k).ok()) {
            return Ok(k);
        }
        let k = random();
        self.conn.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('cookie-key', ?1)",
            [&k[..]],
        )?;
        // Another process may have been first: read back what won.
        let k: Vec<u8> =
            self.conn
                .query_row("SELECT value FROM meta WHERE key = 'cookie-key'", [], |r| {
                    r.get(0)
                })?;
        <[u8; 32]>::try_from(k).map_err(|_| Error::InvalidQuery)
    }

    pub fn count(&self) -> Result<i64, Error> {
        self.conn
            .query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))
    }

    /// Makes an account. The first account is the admin, whatever `role`
    /// says; there is never a second admin (asking for one makes a user).
    pub fn create(
        &self,
        name: &str,
        role: Role,
        password: Option<&str>,
    ) -> Result<Account, CreateError> {
        if !valid_name(name) {
            return Err(CreateError::BadName);
        }
        let tx = self.conn.unchecked_transaction()?;
        let first: i64 = tx.query_row("SELECT count(*) = 0 FROM accounts", [], |r| r.get(0))?;
        let role = if first == 1 {
            Role::Admin
        } else if role == Role::Admin {
            Role::User
        } else {
            role
        };
        let made = tx.execute(
            "INSERT OR IGNORE INTO accounts (name, role, password, created) VALUES (?1, ?2, ?3, ?4)",
            params![name, role.as_str(), password, now()],
        )?;
        if made == 0 {
            return Err(CreateError::Taken);
        }
        tx.commit()?;
        self.by_name(name)?
            .ok_or_else(|| CreateError::Db("account vanished".into()))
    }

    fn account(r: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
        let role: String = r.get(2)?;
        Ok(Account {
            id: r.get(0)?,
            name: r.get(1)?,
            role: Role::parse(&role).unwrap_or(Role::Guest),
            password: r.get(3)?,
            created: r.get(4)?,
            seen: r.get(5)?,
            theme: crate::ui::Theme::parse(&r.get::<_, String>(6)?).unwrap_or_default(),
            follow: r.get(7)?,
        })
    }

    pub fn by_name(&self, name: &str) -> Result<Option<Account>, Error> {
        self.conn
            .query_row(
                &format!("SELECT {ACCOUNT} FROM accounts WHERE name = ?1"),
                [name],
                Self::account,
            )
            .optional()
    }

    pub fn by_id(&self, id: i64) -> Result<Option<Account>, Error> {
        self.conn
            .query_row(
                &format!("SELECT {ACCOUNT} FROM accounts WHERE id = ?1"),
                [id],
                Self::account,
            )
            .optional()
    }

    /// Every account, the admin first, then by name.
    pub fn all(&self) -> Result<Vec<Account>, Error> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {ACCOUNT} FROM accounts ORDER BY role <> 'admin', name"
        ))?;
        st.query_map([], Self::account)?.collect()
    }

    /// Sets the account's colour theme, and whether it follows the system.
    pub fn set_theme(
        &self,
        account: i64,
        theme: crate::ui::Theme,
        follow: bool,
    ) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE accounts SET theme = ?2, follow = ?3 WHERE id = ?1",
            params![account, theme.name(), follow],
        )?;
        Ok(())
    }

    /// Sets the password and signs out every session but `keep`.
    pub fn set_password(
        &self,
        account: i64,
        password: &str,
        keep: Option<&[u8; 32]>,
    ) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE accounts SET password = ?2 WHERE id = ?1",
            params![account, password],
        )?;
        tx.execute(
            "DELETE FROM sessions WHERE account = ?1 AND hash IS NOT ?2",
            params![account, keep.map(|k| &k[..])],
        )?;
        tx.execute("DELETE FROM links WHERE account = ?1", [account])?;
        tx.commit()
    }

    /// Makes a guest a user or a user a guest. The admin's role is changed
    /// only by handing it over. Returns whether it changed.
    pub fn set_role(&self, account: i64, role: Role) -> Result<bool, Error> {
        if role == Role::Admin {
            return Ok(false);
        }
        Ok(self.conn.execute(
            "UPDATE accounts SET role = ?2 WHERE id = ?1 AND role <> 'admin'",
            params![account, role.as_str()],
        )? == 1)
    }

    /// Makes `to`, a user or a guest, the admin, and the admin `from` a
    /// user, in one step: there is always exactly one admin.
    pub fn hand_over(&self, from: i64, to: i64) -> Result<bool, Error> {
        let tx = self.conn.unchecked_transaction()?;
        let ok = tx.execute(
            "UPDATE accounts SET role = 'user' WHERE id = ?1 AND role = 'admin'",
            [from],
        )? == 1
            && tx.execute(
                "UPDATE accounts SET role = 'admin' WHERE id = ?1 AND role <> 'admin'",
                [to],
            )? == 1;
        if ok {
            tx.commit()?;
        }
        Ok(ok)
    }

    /// Removes an account with its sessions, links, passkeys and what it
    /// kept. The admin cannot be removed. Its folder stays on disk.
    pub fn remove(&self, account: i64) -> Result<bool, Error> {
        Ok(self.conn.execute(
            "DELETE FROM accounts WHERE id = ?1 AND role <> 'admin'",
            [account],
        )? == 1)
    }

    // Sessions.

    /// A new session; returns its token (the cookie holds it, signed).
    pub fn new_session(
        &self,
        account: i64,
        keep: bool,
        agent: &str,
        addr: &str,
    ) -> Result<[u8; 32], Error> {
        let token = random();
        let t = now();
        self.conn.execute(
            "INSERT INTO sessions (hash, account, keep, created, seen, agent, addr) \
             VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6)",
            params![&hash(&token)[..], account, keep, t, agent, addr],
        )?;
        self.touch_account(account, t)?;
        Ok(token)
    }

    /// The account and session a token belongs to, if it has not expired.
    /// Notes when and from where it was seen (at most every few minutes).
    pub fn session(
        &self,
        token: &[u8; 32],
        addr: &str,
    ) -> Result<Option<(Account, Session)>, Error> {
        let h = hash(token);
        let found = self
            .conn
            .query_row(
                "SELECT a.id, a.name, a.role, a.password, a.created, a.seen, a.theme, a.follow, \
                 s.keep, s.created, s.seen, s.agent, s.addr \
                 FROM sessions s JOIN accounts a ON a.id = s.account WHERE s.hash = ?1",
                [&h[..]],
                |r| {
                    Ok((
                        Self::account(r)?,
                        Session {
                            hash: h,
                            keep: r.get(8)?,
                            created: r.get(9)?,
                            seen: r.get(10)?,
                            agent: r.get(11)?,
                            addr: r.get(12)?,
                        },
                    ))
                },
            )
            .optional()?;
        let Some((account, session)) = found else {
            return Ok(None);
        };
        let t = now();
        let life = if session.keep { KEEP_SECS } else { BRIEF_SECS };
        if t - session.seen > life {
            self.conn
                .execute("DELETE FROM sessions WHERE hash = ?1", [&h[..]])?;
            return Ok(None);
        }
        if t - session.seen >= SEEN_EVERY || session.addr != addr {
            self.conn.execute(
                "UPDATE sessions SET seen = ?2, addr = ?3 WHERE hash = ?1",
                params![&h[..], t, addr],
            )?;
            self.touch_account(account.id, t)?;
        }
        Ok(Some((account, session)))
    }

    /// Notes that an account was seen (a proxy sign-in has no session).
    pub fn touch_account(&self, account: i64, t: i64) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE accounts SET seen = ?2 WHERE id = ?1 AND (seen IS NULL OR seen <= ?2 - ?3)",
            params![account, t, SEEN_EVERY],
        )?;
        Ok(())
    }

    /// An account's sessions, the most recently seen first.
    pub fn sessions(&self, account: i64) -> Result<Vec<Session>, Error> {
        let mut st = self.conn.prepare(
            "SELECT hash, keep, created, seen, agent, addr FROM sessions \
             WHERE account = ?1 ORDER BY seen DESC",
        )?;
        st.query_map([account], |r| {
            let h: Vec<u8> = r.get(0)?;
            Ok(Session {
                hash: <[u8; 32]>::try_from(h).unwrap_or_default(),
                keep: r.get(1)?,
                created: r.get(2)?,
                seen: r.get(3)?,
                agent: r.get(4)?,
                addr: r.get(5)?,
            })
        })?
        .collect()
    }

    /// Ends one session of `account`, named by its hash.
    pub fn end_session(&self, account: i64, hash: &[u8; 32]) -> Result<bool, Error> {
        Ok(self.conn.execute(
            "DELETE FROM sessions WHERE account = ?1 AND hash = ?2",
            params![account, &hash[..]],
        )? == 1)
    }

    /// Ends every session of `account` but `keep`.
    pub fn end_other_sessions(&self, account: i64, keep: &[u8; 32]) -> Result<usize, Error> {
        self.conn.execute(
            "DELETE FROM sessions WHERE account = ?1 AND hash <> ?2",
            params![account, &keep[..]],
        )
    }

    // Sign-in links.

    /// A new sign-in link for `account`, replacing any earlier one.
    pub fn new_link(&self, account: i64) -> Result<[u8; 32], Error> {
        let token = random();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM links WHERE account = ?1", [account])?;
        tx.execute(
            "INSERT INTO links (hash, account, expires) VALUES (?1, ?2, ?3)",
            params![&hash(&token)[..], account, now() + LINK_SECS],
        )?;
        tx.commit()?;
        Ok(token)
    }

    /// The account a link is for, if it is still good.
    pub fn link(&self, token: &[u8; 32]) -> Result<Option<Account>, Error> {
        let id: Option<i64> = self
            .conn
            .query_row(
                "SELECT account FROM links WHERE hash = ?1 AND expires > ?2",
                params![&hash(token)[..], now()],
                |r| r.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.by_id(id),
            None => Ok(None),
        }
    }

    /// Whether `account` has a link not used yet.
    pub fn has_link(&self, account: i64) -> Result<bool, Error> {
        self.conn.query_row(
            "SELECT count(*) > 0 FROM links WHERE account = ?1 AND expires > ?2",
            params![account, now()],
            |r| r.get(0),
        )
    }

    // Wrong passwords.

    /// Seconds `name` must still wait before its next try; 0 if none.
    pub fn wait(&self, name: &str) -> Result<i64, Error> {
        let row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT count, last FROM failures WHERE name = ?1",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((count, last)) if count >= MAX_FAILURES => (last + WAIT_SECS - now()).max(0),
            _ => 0,
        })
    }

    pub fn failed(&self, name: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO failures (name, count, last) VALUES (?1, 1, ?2) \
             ON CONFLICT (name) DO UPDATE SET count = count + 1, last = ?2",
            params![name, now()],
        )?;
        Ok(())
    }

    pub fn succeeded(&self, name: &str) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM failures WHERE name = ?1", [name])?;
        Ok(())
    }

    // Passkeys.

    /// A new challenge for adding a passkey (`account`) or signing in.
    pub fn new_challenge(&self, kind: &str, account: Option<i64>) -> Result<[u8; 32], Error> {
        let c = random();
        let t = now();
        self.conn
            .execute("DELETE FROM challenges WHERE expires < ?1", [t])?;
        self.conn.execute(
            "INSERT INTO challenges (hash, kind, account, expires) VALUES (?1, ?2, ?3, ?4)",
            params![&hash(&c)[..], kind, account, t + CHALLENGE_SECS],
        )?;
        Ok(c)
    }

    /// Uses up a challenge. `Some(account)` if it was good for `kind`.
    pub fn take_challenge(&self, c: &[u8], kind: &str) -> Result<Option<Option<i64>>, Error> {
        let h = hash(c);
        let found: Option<Option<i64>> = self
            .conn
            .query_row(
                "DELETE FROM challenges WHERE hash = ?1 AND kind = ?2 AND expires >= ?3 \
                 RETURNING account",
                params![&h[..], kind, now()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found)
    }

    pub fn add_passkey(&self, p: &Passkey) -> Result<bool, Error> {
        Ok(self.conn.execute(
            "INSERT OR IGNORE INTO passkeys (id, account, name, alg, key, counter, added) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![p.id, p.account, p.name, p.alg, p.key, p.counter, now()],
        )? == 1)
    }

    fn passkey(r: &rusqlite::Row<'_>) -> rusqlite::Result<Passkey> {
        Ok(Passkey {
            id: r.get(0)?,
            account: r.get(1)?,
            name: r.get(2)?,
            alg: r.get(3)?,
            key: r.get(4)?,
            counter: r.get(5)?,
            added: r.get(6)?,
            used: r.get(7)?,
        })
    }

    pub fn passkey_by_id(&self, id: &[u8]) -> Result<Option<Passkey>, Error> {
        self.conn
            .query_row(
                "SELECT id, account, name, alg, key, counter, added, used FROM passkeys WHERE id = ?1",
                [id],
                Self::passkey,
            )
            .optional()
    }

    pub fn passkeys(&self, account: i64) -> Result<Vec<Passkey>, Error> {
        let mut st = self.conn.prepare(
            "SELECT id, account, name, alg, key, counter, added, used FROM passkeys \
             WHERE account = ?1 ORDER BY added",
        )?;
        st.query_map([account], Self::passkey)?.collect()
    }

    pub fn passkey_used(&self, id: &[u8], counter: u32) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE passkeys SET counter = ?2, used = ?3 WHERE id = ?1",
            params![id, counter, now()],
        )?;
        Ok(())
    }

    pub fn rename_passkey(&self, account: i64, id: &[u8], name: &str) -> Result<bool, Error> {
        Ok(self.conn.execute(
            "UPDATE passkeys SET name = ?3 WHERE account = ?1 AND id = ?2",
            params![account, id, name],
        )? == 1)
    }

    pub fn remove_passkey(&self, account: i64, id: &[u8]) -> Result<bool, Error> {
        Ok(self.conn.execute(
            "DELETE FROM passkeys WHERE account = ?1 AND id = ?2",
            params![account, id],
        )? == 1)
    }

    // Recent searches.

    /// Keeps `query` as `account`'s latest search, forgetting all but the
    /// last [`RECENT_SEARCHES`].
    pub fn remember_search(&self, account: i64, query: &str) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        // Later than any before, even within the same second.
        tx.execute(
            "INSERT INTO searches (account, query, at)
             VALUES (?1, ?2, max(?3, (SELECT coalesce(max(at), 0) + 1 FROM searches WHERE account = ?1)))
             ON CONFLICT (account, query) DO UPDATE SET at = excluded.at",
            params![account, query, now()],
        )?;
        tx.execute(
            "DELETE FROM searches WHERE account = ?1 AND query NOT IN
             (SELECT query FROM searches WHERE account = ?1 ORDER BY at DESC LIMIT ?2)",
            params![account, RECENT_SEARCHES as i64],
        )?;
        tx.commit()
    }

    /// `account`'s recent searches, latest first.
    pub fn recent_searches(&self, account: i64) -> Result<Vec<String>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT query FROM searches WHERE account = ?1 ORDER BY at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![account, RECENT_SEARCHES as i64], |r| r.get(0))?;
        rows.collect()
    }

    /// Forgets `account`'s recent searches.
    pub fn forget_searches(&self, account: i64) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM searches WHERE account = ?1", [account])?;
        Ok(())
    }

    // What an account keeps.

    /// The values `account` keeps for `keys`, those it has.
    pub fn kept(&self, account: i64, keys: &[String]) -> Result<Vec<(String, String)>, Error> {
        let mut st = self
            .conn
            .prepare_cached("SELECT value FROM kept WHERE account = ?1 AND key = ?2")?;
        let mut out = Vec::new();
        for k in keys {
            if let Some(v) = st
                .query_row(params![account, k], |r| r.get::<_, String>(0))
                .optional()?
            {
                out.push((k.clone(), v));
            }
        }
        Ok(out)
    }

    /// Keeps `pairs` for `account`; with `only_new`, only keys it has no
    /// value for (bringing in what a browser kept before accounts).
    /// Returns how many were written. Past [`MAX_KEPT`] keys, new keys are
    /// refused.
    pub fn keep(
        &self,
        account: i64,
        pairs: &[(String, String)],
        only_new: bool,
    ) -> Result<usize, Error> {
        let tx = self.conn.unchecked_transaction()?;
        let mut room: i64 = MAX_KEPT
            - tx.query_row(
                "SELECT count(*) FROM kept WHERE account = ?1",
                [account],
                |r| r.get::<_, i64>(0),
            )?;
        let t = now();
        let mut written = 0;
        {
            let exists = |k: &str| -> Result<bool, Error> {
                tx.query_row(
                    "SELECT count(*) > 0 FROM kept WHERE account = ?1 AND key = ?2",
                    params![account, k],
                    |r| r.get(0),
                )
            };
            for (k, v) in pairs {
                let known = exists(k)?;
                if (known && only_new) || (!known && room <= 0) {
                    continue;
                }
                tx.execute(
                    "INSERT INTO kept (account, key, value, at) VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT (account, key) DO UPDATE SET value = ?3, at = ?4",
                    params![account, k, v, t],
                )?;
                if !known {
                    room -= 1;
                }
                written += 1;
            }
        }
        tx.commit()?;
        Ok(written)
    }

    /// How many keys of `account` start with `prefix`.
    /// Every reading position `account` keeps, by book id: `(pos|epos,
    /// value)`, for its takeouts.
    pub fn positions(
        &self,
        account: i64,
    ) -> Result<std::collections::HashMap<i64, (String, String)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT key, value FROM kept WHERE account = ?1
             AND (substr(key, 1, 4) = 'pos:' OR substr(key, 1, 5) = 'epos:')",
        )?;
        let rows = stmt.query_map([account], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (key, value) = row?;
            if let Some((kind, id)) = key.split_once(':')
                && let Ok(id) = id.parse::<i64>()
            {
                out.insert(id, (kind.to_owned(), value));
            }
        }
        Ok(out)
    }

    /// Every reading position `account` keeps, as `(book id, EPUB, page or
    /// chapter, when)`: how far each book is, for the library's tags and
    /// filters. A position past the start only.
    pub fn reading(&self, account: i64) -> Result<Vec<(i64, bool, i64, i64)>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT key, value, at FROM kept WHERE account = ?1
             AND (substr(key, 1, 4) = 'pos:' OR substr(key, 1, 5) = 'epos:')",
        )?;
        let rows = stmt.query_map([account], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (key, value, at) = row?;
            let Some((kind, id)) = key.split_once(':') else {
                continue;
            };
            let page = value
                .split(':')
                .next()
                .and_then(|n| n.parse::<i64>().ok())
                .unwrap_or(0);
            if let Ok(id) = id.parse::<i64>()
                && page > 0
            {
                out.push((id, kind == "epos", page, at));
            }
        }
        Ok(out)
    }

    pub fn kept_count(&self, account: i64, prefix: &str) -> Result<i64, Error> {
        self.conn.query_row(
            "SELECT count(*) FROM kept WHERE account = ?1 AND substr(key, 1, length(?2)) = ?2",
            params![account, prefix],
            |r| r.get(0),
        )
    }

    /// How many series `account` keeps reader settings for.
    pub fn kept_series(&self, account: i64) -> Result<i64, Error> {
        self.conn.query_row(
            "SELECT count(DISTINCT substr(key, instr(key, ':') + 1)) FROM kept WHERE account = ?1 \
             AND substr(key, 1, instr(key, ':')) IN ('dir:', 'mode:', 'shift:', 'fit:', 'bg:')",
            [account],
            |r| r.get(0),
        )
    }

    /// The reader settings `account` keeps per series: `(series id,
    /// [(setting, value)])`, the series last changed first, each series'
    /// settings in the order `dir`, `mode`, `fit`, `shift`, `bg`.
    pub fn series_settings(&self, account: i64) -> Result<Vec<SeriesSettings>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT key, value, at FROM kept WHERE account = ?1 \
             AND substr(key, 1, instr(key, ':')) IN ('dir:', 'mode:', 'shift:', 'fit:', 'bg:')",
        )?;
        let rows = stmt.query_map([account], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut by: std::collections::HashMap<i64, SeriesSettings> =
            std::collections::HashMap::new();
        for row in rows {
            let (key, value, at) = row?;
            let Some((kind, id)) = key.split_once(':') else {
                continue;
            };
            let Ok(id) = id.parse::<i64>() else { continue };
            let e = by.entry(id).or_insert_with(|| SeriesSettings {
                series: id,
                at,
                settings: Vec::new(),
            });
            e.at = e.at.max(at);
            e.settings.push((kind.to_owned(), value));
        }
        let order = |k: &str| SERIES_SETTINGS.iter().position(|x| *x == k);
        let mut out: Vec<SeriesSettings> = by.into_values().collect();
        for s in &mut out {
            s.settings.sort_by_key(|(k, _)| order(k));
        }
        out.sort_by_key(|s| (std::cmp::Reverse(s.at), s.series));
        Ok(out)
    }

    /// Forgets the reader settings `account` keeps for `series`, or for
    /// every series. Returns how many were forgotten.
    pub fn forget_series_settings(
        &self,
        account: i64,
        series: Option<i64>,
    ) -> Result<usize, Error> {
        match series {
            Some(id) => {
                let keys: Vec<String> = SERIES_SETTINGS
                    .iter()
                    .map(|k| format!("{k}:{id}"))
                    .collect();
                let mut n = 0;
                for k in keys {
                    n += self.conn.execute(
                        "DELETE FROM kept WHERE account = ?1 AND key = ?2",
                        params![account, k],
                    )?;
                }
                Ok(n)
            }
            None => self.conn.execute(
                "DELETE FROM kept WHERE account = ?1 \
                 AND substr(key, 1, instr(key, ':')) IN ('dir:', 'mode:', 'shift:', 'fit:', 'bg:')",
                [account],
            ),
        }
    }

    /// What `account` keeps for `keys`, with when each was kept: `(key,
    /// value, at)`, those it has.
    pub fn kept_at(
        &self,
        account: i64,
        keys: &[String],
    ) -> Result<Vec<(String, String, i64)>, Error> {
        let mut st = self
            .conn
            .prepare_cached("SELECT value, at FROM kept WHERE account = ?1 AND key = ?2")?;
        let mut out = Vec::new();
        for k in keys {
            if let Some((v, at)) = st
                .query_row(params![account, k], |r| {
                    Ok((r.get::<_, String>(0)?, r.get(1)?))
                })
                .optional()?
            {
                out.push((k.clone(), v, at));
            }
        }
        Ok(out)
    }

    /// Puts back what `account` kept for each key, as [`Accounts::kept_at`]
    /// read it (its value and its time); a key with `None` is forgotten.
    /// Undoes marking books read or unread.
    pub fn put_back(
        &self,
        account: i64,
        was: &[(String, Option<(String, i64)>)],
    ) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        for (k, v) in was {
            match v {
                Some((value, at)) => tx.execute(
                    "INSERT INTO kept (account, key, value, at) VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT (account, key) DO UPDATE SET value = ?3, at = ?4",
                    params![account, k, value, at],
                )?,
                None => tx.execute(
                    "DELETE FROM kept WHERE account = ?1 AND key = ?2",
                    params![account, k],
                )?,
            };
        }
        tx.commit()?;
        Ok(())
    }

    /// Forgets `keys` for `account` (marking a book unread).
    pub fn unkeep(&self, account: i64, keys: &[String]) -> Result<(), Error> {
        for k in keys {
            self.conn.execute(
                "DELETE FROM kept WHERE account = ?1 AND key = ?2",
                params![account, k],
            )?;
        }
        Ok(())
    }

    // Changes to the library.

    pub fn queue_op(
        &self,
        account: i64,
        by: &str,
        kind: &str,
        payload: &str,
        title: &str,
    ) -> Result<i64, Error> {
        self.conn.execute(
            "INSERT INTO ops (account, by, kind, payload, title, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![account, by, kind, payload, title, now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    fn op_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Op> {
        Ok(Op {
            id: r.get(0)?,
            account: r.get(1)?,
            by: r.get(2)?,
            kind: r.get(3)?,
            payload: r.get(4)?,
            title: r.get(5)?,
            control: r.get(6)?,
            created: r.get(7)?,
        })
    }

    pub fn op(&self, id: i64) -> Result<Option<Op>, Error> {
        self.conn
            .query_row(
                "SELECT id, account, by, kind, payload, title, control, created FROM ops WHERE id = ?1",
                [id],
                Self::op_row,
            )
            .optional()
    }

    /// Changes queued after `id`, oldest first.
    pub fn ops_after(&self, id: i64) -> Result<Vec<Op>, Error> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, account, by, kind, payload, title, control, created FROM ops
             WHERE id > ?1 ORDER BY id LIMIT 100",
        )?;
        st.query_map([id], Self::op_row)?.collect()
    }

    /// The most recent changes, newest first.
    pub fn recent_ops(&self, limit: usize) -> Result<Vec<Op>, Error> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, account, by, kind, payload, title, control, created FROM ops
             ORDER BY id DESC LIMIT ?1",
        )?;
        st.query_map([limit as i64], Self::op_row)?.collect()
    }

    /// Asks the worker to pause (`pause`), go on (``), cancel (`cancel`),
    /// or run a conversion now, outside the night window (`now`).
    pub fn set_control(&self, id: i64, control: &str) -> Result<bool, Error> {
        Ok(self.conn.execute(
            "UPDATE ops SET control = ?2 WHERE id = ?1",
            params![id, control],
        )? == 1)
    }

    /// Days the trash keeps things; 0: until emptied. 30 unless set.
    pub fn trash_days(&self) -> Result<i64, Error> {
        let v: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'trash-days'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(v.and_then(|v| String::from_utf8(v).ok()?.parse().ok())
            .unwrap_or(30))
    }

    pub fn set_trash_days(&self, days: i64) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES ('trash-days', ?1)
             ON CONFLICT (key) DO UPDATE SET value = ?1",
            [days.to_string().into_bytes()],
        )?;
        Ok(())
    }

    /// A setting kept in `meta` as text (the converter's, M9 wave 3:
    /// [`crate::convert::settings`]), if set.
    pub fn setting(&self, key: &str) -> Result<Option<String>, Error> {
        let v: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(v.and_then(|v| String::from_utf8(v).ok()))
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = ?2",
            params![key, value.as_bytes()],
        )?;
        Ok(())
    }

    pub fn remove_setting(&self, key: &str) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Records why a guest's private libraries went to the trash: it was
    /// made a guest (M9, wave 2c). Shown to it at its next visits, and used
    /// to bring them back if it is made a user again in time.
    pub fn set_demotion(&self, account: i64, d: &Demotion) -> Result<(), Error> {
        let value = serde_json::json!({
            "by": d.by, "at": d.at, "until": d.until, "libraries": d.libraries,
            "series": d.series, "size": d.size, "op": d.op,
        })
        .to_string();
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = ?2",
            params![format!("demoted/{account}"), value.into_bytes()],
        )?;
        Ok(())
    }

    /// Why an account's private libraries are in the trash, if it was made
    /// a guest and not made a user again since.
    /// Keeps a takeout's plan, downloadable until `expires`. Returns its id.
    pub fn add_takeout(
        &self,
        account: i64,
        title: &str,
        expires: i64,
        plan: &str,
    ) -> Result<i64, Error> {
        self.conn.execute(
            "INSERT INTO takeouts (account, title, made, expires, plan) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account, title, now(), expires, plan],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The account's takeouts not expired at `at`, newest first.
    pub fn takeouts(&self, account: i64, at: i64) -> Result<Vec<Takeout>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, account, title, made, expires, plan FROM takeouts
             WHERE account = ?1 AND expires > ?2 ORDER BY id DESC",
        )?;
        stmt.query_map(params![account, at], takeout_row)?.collect()
    }

    /// One takeout, if not expired at `at`.
    pub fn takeout(&self, id: i64, at: i64) -> Result<Option<Takeout>, Error> {
        self.conn
            .query_row(
                "SELECT id, account, title, made, expires, plan FROM takeouts
                 WHERE id = ?1 AND expires > ?2",
                params![id, at],
                takeout_row,
            )
            .optional()
    }

    /// Every takeout not expired at `at`, anyone's: the blob store keeps
    /// what they hold.
    pub fn live_takeouts(&self, at: i64) -> Result<Vec<Takeout>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, account, title, made, expires, plan FROM takeouts WHERE expires > ?1",
        )?;
        stmt.query_map([at], takeout_row)?.collect()
    }

    /// Forgets takeouts expired at `at`; and one, if `id` (its owner
    /// removing it). Returns how many went.
    pub fn drop_takeouts(&self, at: i64, id: Option<(i64, i64)>) -> Result<usize, Error> {
        let mut n = self
            .conn
            .execute("DELETE FROM takeouts WHERE expires <= ?1", [at])?;
        if let Some((id, account)) = id {
            n += self.conn.execute(
                "DELETE FROM takeouts WHERE id = ?1 AND account = ?2",
                params![id, account],
            )?;
        }
        Ok(n)
    }

    pub fn demotion(&self, account: i64) -> Result<Option<Demotion>, Error> {
        let v: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [format!("demoted/{account}")],
                |r| r.get(0),
            )
            .optional()?;
        let Some(v) = v.and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok()) else {
            return Ok(None);
        };
        let n = |k: &str| v.get(k).and_then(serde_json::Value::as_i64).unwrap_or(0);
        Ok(Some(Demotion {
            by: v
                .get("by")
                .and_then(|b| b.as_str())
                .unwrap_or_default()
                .to_owned(),
            at: n("at"),
            until: v.get("until").and_then(serde_json::Value::as_i64),
            libraries: n("libraries") as usize,
            series: n("series") as usize,
            size: n("size") as u64,
            op: n("op"),
        }))
    }

    pub fn clear_demotion(&self, account: i64) -> Result<(), Error> {
        self.conn.execute(
            "DELETE FROM meta WHERE key = ?1",
            [format!("demoted/{account}")],
        )?;
        Ok(())
    }

    /// Names kept as they are, out of the fix-up queue.
    pub fn kept_names(&self) -> Result<Vec<String>, Error> {
        let mut st = self.conn.prepare_cached("SELECT path FROM kept_names")?;
        st.query_map([], |r| r.get(0))?.collect()
    }

    pub fn keep_name(&self, account: i64, path: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO kept_names (path, account, at) VALUES (?1, ?2, ?3)",
            params![path, account, now()],
        )?;
        Ok(())
    }

    // Library settings.

    pub fn queue_change(&self, c: &SettingChange, account: i64) -> Result<i64, Error> {
        self.conn.execute(
            "INSERT INTO setting_changes (folder, name, kind, direction, colour, account, at, screen) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                c.folder,
                c.name,
                c.kind,
                c.direction,
                c.colour,
                account,
                now(),
                c.screen.edge()
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Changes queued after `id`, oldest first.
    pub fn changes_after(&self, id: i64) -> Result<Vec<SettingChange>, Error> {
        let mut st = self.conn.prepare(
            "SELECT id, folder, name, kind, direction, colour, screen FROM setting_changes \
             WHERE id > ?1 ORDER BY id",
        )?;
        st.query_map([id], |r| {
            Ok(SettingChange {
                id: r.get(0)?,
                folder: r.get(1)?,
                name: r.get(2)?,
                kind: r.get(3)?,
                direction: r.get(4)?,
                colour: r.get(5)?,
                screen: crate::copies::Screen::from_edge(r.get(6)?).unwrap_or_default(),
            })
        })?
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Theme;

    fn db() -> (Accounts, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "koma-accounts-{}-{}",
            std::process::id(),
            u64::from_le_bytes(random()[..8].try_into().unwrap())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        (Accounts::open(&dir.join("accounts.db")).unwrap(), dir)
    }

    #[test]
    fn names() {
        for ok in ["mirelle", "a", "bram.2", "x_y-z", "0day"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            "Mirelle",
            ".hidden",
            "-x",
            "a b",
            "a/b",
            "~a",
            &"a".repeat(33),
            "é",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_first_account_is_the_only_admin() {
        let (a, dir) = db();
        let first = a.create("mirelle", Role::Guest, None).unwrap();
        assert_eq!(first.role, Role::Admin);
        let second = a.create("tamsin", Role::Admin, None).unwrap();
        assert_eq!(second.role, Role::User);
        let third = a.create("bram", Role::Guest, None).unwrap();
        assert_eq!(third.role, Role::Guest);
        assert_eq!(
            a.create("tamsin", Role::Guest, None),
            Err(CreateError::Taken)
        );
        assert_eq!(
            a.create("Nope", Role::Guest, None),
            Err(CreateError::BadName)
        );
        assert!(!a.set_role(first.id, Role::Guest).unwrap());
        assert!(!a.set_role(third.id, Role::Admin).unwrap());
        assert!(!a.remove(first.id).unwrap());
        // Straight to a guest: the old admin becomes a user.
        assert!(a.hand_over(first.id, third.id).unwrap());
        assert_eq!(a.by_id(first.id).unwrap().unwrap().role, Role::User);
        assert_eq!(a.by_id(third.id).unwrap().unwrap().role, Role::Admin);
        assert!(!a.hand_over(first.id, second.id).unwrap());
        assert!(a.remove(first.id).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn recent_searches_latest_first() {
        let (a, dir) = db();
        let m = a.create("mirelle", Role::User, None).unwrap();
        let b = a.create("bram", Role::User, None).unwrap();
        for q in ["fox", "author:\"Sela Marr\"", "fox"] {
            a.remember_search(m.id, q).unwrap();
        }
        assert_eq!(
            a.recent_searches(m.id).unwrap(),
            ["fox", "author:\"Sela Marr\""]
        );
        assert!(a.recent_searches(b.id).unwrap().is_empty());
        for i in 0..12 {
            a.remember_search(m.id, &format!("starfall {i}")).unwrap();
        }
        let recent = a.recent_searches(m.id).unwrap();
        assert_eq!(recent.len(), RECENT_SEARCHES);
        assert_eq!(recent[0], "starfall 11");
        assert_eq!(recent[7], "starfall 4");
        a.forget_searches(m.id).unwrap();
        assert!(a.recent_searches(m.id).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_demotion_is_kept_until_cleared() {
        let (a, dir) = db();
        let m = a.create("mirelle", Role::Guest, None).unwrap();
        let b = a.create("bram", Role::User, None).unwrap();
        assert_eq!(a.demotion(b.id).unwrap(), None);
        let d = Demotion {
            by: "mirelle".into(),
            at: 100,
            until: Some(100 + 30 * 86_400),
            libraries: 2,
            series: 5,
            size: 12_345,
            op: 7,
        };
        a.set_demotion(b.id, &d).unwrap();
        assert_eq!(a.demotion(b.id).unwrap(), Some(d.clone()));
        assert_eq!(a.demotion(m.id).unwrap(), None);
        a.set_demotion(
            b.id,
            &Demotion {
                until: None,
                ..d.clone()
            },
        )
        .unwrap();
        assert_eq!(a.demotion(b.id).unwrap().unwrap().until, None);
        a.clear_demotion(b.id).unwrap();
        assert_eq!(a.demotion(b.id).unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schema_4_roles_become_users_and_guests() {
        let dir = std::env::temp_dir().join(format!("koma-roles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("accounts.db");
        {
            let a = Accounts::open(&path).unwrap();
            for (name, role) in [
                ("mirelle", "admin"),
                ("tamsin", "curator"),
                ("bram", "reader"),
            ] {
                a.conn
                    .execute(
                        "INSERT INTO accounts (name, role, created) VALUES (?1, ?2, 0)",
                        [name, role],
                    )
                    .unwrap();
            }
            // As schema 4 had them: no themes yet.
            a.conn
                .execute_batch(
                    "ALTER TABLE accounts DROP COLUMN theme; ALTER TABLE accounts DROP COLUMN follow;
                     ALTER TABLE setting_changes DROP COLUMN screen;",
                )
                .unwrap();
            a.conn.pragma_update(None, "user_version", 4).unwrap();
        }
        let a = Accounts::open(&path).unwrap();
        let role = |n: &str| a.by_name(n).unwrap().unwrap().role;
        assert_eq!(
            (role("mirelle"), role("tamsin"), role("bram")),
            (Role::Admin, Role::User, Role::Guest)
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schema_6_accounts_get_the_default_theme() {
        let dir = std::env::temp_dir().join(format!("koma-theme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("accounts.db");
        {
            let a = Accounts::open(&path).unwrap();
            a.create("mirelle", Role::Admin, Some("x")).unwrap();
            a.conn
                .execute_batch(
                    "ALTER TABLE accounts DROP COLUMN theme; ALTER TABLE accounts DROP COLUMN follow;
                     ALTER TABLE setting_changes DROP COLUMN screen;",
                )
                .unwrap();
            a.conn.pragma_update(None, "user_version", 6).unwrap();
        }
        let a = Accounts::open(&path).unwrap();
        let m = a.by_name("mirelle").unwrap().unwrap();
        assert_eq!((m.theme, m.follow), (Theme::Afterglow, false));

        a.set_theme(m.id, Theme::Sakura, true).unwrap();
        let m = a.by_id(m.id).unwrap().unwrap();
        assert_eq!((m.theme, m.follow), (Theme::Sakura, true));
        let token = a
            .new_session(m.id, false, "Firefox on Linux", "10.0.0.1")
            .unwrap();
        let (m, _) = a.session(&token, "10.0.0.1").unwrap().unwrap();
        assert_eq!((m.theme, m.follow), (Theme::Sakura, true));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sessions_and_links() {
        let (a, dir) = db();
        let m = a.create("mirelle", Role::Guest, Some("x")).unwrap();
        let t1 = a
            .new_session(m.id, true, "Firefox on Linux", "10.0.0.1")
            .unwrap();
        let t2 = a
            .new_session(m.id, false, "Safari on iPhone", "10.0.0.2")
            .unwrap();
        assert_eq!(
            a.session(&t1, "10.0.0.1").unwrap().unwrap().0.name,
            "mirelle"
        );
        assert!(a.session(&[7; 32], "x").unwrap().is_none());
        assert_eq!(a.sessions(m.id).unwrap().len(), 2);
        // A new password signs out the other devices.
        a.set_password(m.id, "y", Some(&hash(&t1))).unwrap();
        assert!(a.session(&t2, "x").unwrap().is_none());
        assert!(a.session(&t1, "x").unwrap().is_some());

        let link = a.new_link(m.id).unwrap();
        assert_eq!(a.link(&link).unwrap().unwrap().id, m.id);
        let again = a.new_link(m.id).unwrap();
        assert!(
            a.link(&link).unwrap().is_none(),
            "a new link replaces the old"
        );
        a.set_password(m.id, "z", None).unwrap();
        assert!(a.link(&again).unwrap().is_none(), "a link works once");
        assert!(a.session(&t1, "x").unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wrong_passwords_wait() {
        let (a, dir) = db();
        for _ in 0..MAX_FAILURES - 1 {
            a.failed("mirelle").unwrap();
        }
        assert_eq!(a.wait("mirelle").unwrap(), 0);
        a.failed("mirelle").unwrap();
        assert!(a.wait("mirelle").unwrap() > 0);
        a.succeeded("mirelle").unwrap();
        assert_eq!(a.wait("mirelle").unwrap(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_email_is_its_name() {
        assert_eq!(name_of("  Mirelle@Example.com "), "mirelle");
        assert_eq!(name_of("bram"), "bram");
        assert_eq!(name_of("a@b@c"), "a");
        assert!(!valid_name(&name_of("@example.com")));
    }

    #[test]
    fn kept_values() {
        let (a, dir) = db();
        let m = a.create("mirelle", Role::Guest, None).unwrap();
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        a.keep(m.id, &[kv("pos:1", "4"), kv("seen", "1")], false)
            .unwrap();
        // Bringing in a browser's old values never overwrites.
        assert_eq!(
            a.keep(m.id, &[kv("pos:1", "9"), kv("pos:2", "3")], true)
                .unwrap(),
            1
        );
        let got = a
            .kept(m.id, &["pos:1".into(), "pos:2".into(), "pos:3".into()])
            .unwrap();
        assert_eq!(got, vec![kv("pos:1", "4"), kv("pos:2", "3")]);
        assert_eq!(a.kept_count(m.id, "pos:").unwrap(), 2);
        a.keep(
            m.id,
            &[
                kv("dir:5", "rtl"),
                kv("fit:5", "width"),
                kv("mode:6", "strip"),
            ],
            false,
        )
        .unwrap();
        assert_eq!(a.kept_series(m.id).unwrap(), 2);
        // The series with their own settings, each with its settings in
        // order; reset one, then all.
        let got = a.series_settings(m.id).unwrap();
        assert_eq!(got.len(), 2);
        let five = got.iter().find(|s| s.series == 5).unwrap();
        assert_eq!(five.settings, vec![kv("dir", "rtl"), kv("fit", "width")]);
        assert_eq!(a.forget_series_settings(m.id, Some(5)).unwrap(), 2);
        assert_eq!(a.series_settings(m.id).unwrap().len(), 1);
        a.keep(m.id, &[kv("bg:7", "dim"), kv("mode", "double")], false)
            .unwrap();
        assert_eq!(a.forget_series_settings(m.id, None).unwrap(), 2);
        assert!(a.series_settings(m.id).unwrap().is_empty());
        assert_eq!(
            a.kept(m.id, &["mode".into()]).unwrap().len(),
            1,
            "the defaults stay"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn challenges_are_used_once() {
        let (a, dir) = db();
        let c = a.new_challenge("get", None).unwrap();
        assert_eq!(a.take_challenge(&c, "create").unwrap(), None);
        assert_eq!(a.take_challenge(&c, "get").unwrap(), Some(None));
        assert_eq!(a.take_challenge(&c, "get").unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
