//! Koma-1: one binary, three modes (`serve`, `worker`, `scrub`), the first two together as `run`.
//!
//! So far: `serve` serves the library and the readers to signed-in accounts; `worker` and
//! `scan` index the library into the catalogue, and the worker keeps it up to date and applies
//! library settings changed in the UI; `account link` makes a sign-in link from the shell;
//! `scrub` checks the stored books against their hashes; `backup` and `restore` copy the
//! databases and put a copy back.

pub mod accounts;
pub mod admin;
pub mod archive;
pub mod auth;
pub mod b64;
pub mod backup;
pub mod blobs;
pub mod catalog;
pub mod cli;
pub mod colour;
pub mod convert;
pub mod copies;
pub mod curate;
pub mod download;
pub mod drops;
pub mod encode;
pub mod epub;
pub mod filing;
pub mod folder;
pub mod health;
pub mod html;
pub mod import;
pub mod journal;
pub mod kept;
pub mod libraries;
pub mod log;
pub mod meta;
pub mod motion;
pub mod names;
pub mod naming;
pub mod natsort;
pub mod optimise;
pub mod organise;
pub mod pack;
pub mod password;
pub mod pdf;
pub mod preview;
pub mod rename;
pub mod restore;
pub mod sandbox;
pub mod scan;
pub mod schema;
pub mod scrub;
pub mod search;
pub mod serve;
mod signal;
pub mod staging;
pub mod storage;
pub mod system;
pub mod takeout;
pub mod together;
pub mod ui;
pub mod update;
pub mod upload;
pub mod uplog;
pub mod variants;
pub mod video;
pub mod video_frame;
pub mod webauthn;
pub mod zipstream;

use std::ffi::OsString;
use std::io;
use std::process::ExitCode;
use std::time::Duration;

use cli::Command;

/// Runs the command line `args` (without the program name).
pub fn run<I>(args: I, env: cli::Env) -> ExitCode
where
    I: IntoIterator<Item = OsString>,
{
    let args: Vec<OsString> = args.into_iter().collect();
    // The sandboxed decoder, run by the worker (not a command for people).
    if args.first().is_some_and(|a| a == "decode") {
        return sandbox::child(&args[1..]);
    }
    // A worker whose server logs to a file does too.
    if let Some(file) = std::env::var_os(log::FILE)
        && let Err(e) = log::to_file(file.into())
    {
        eprintln!("koma: cannot log to a file: {e}");
    }
    match cli::parse(args, env) {
        Ok(Command::Serve {
            listen,
            paths,
            auth,
            update_check,
        }) => {
            let updates = update::Updates::new(update_check, None);
            serve::run(listen, &paths, auth, updates, None)
        }
        Ok(Command::Run {
            service,
            listen,
            paths,
            auth,
            concurrency,
            update_check,
        }) => {
            // Installed by the Windows installer, it can run a newer one.
            let folder = service.then(|| paths.data.join(koma_update::FOLDER));
            let updates = update::Updates::new(update_check, folder);
            let log = paths.data.join("logs").join("koma.log");
            let worker = together::Worker {
                data: paths.data.clone(),
                concurrency,
            };
            if service {
                return as_service(
                    move || serve::run(listen, &paths, auth, updates, Some(worker)),
                    &log,
                );
            }
            serve::run(listen, &paths, auth, updates, Some(worker))
        }
        Ok(Command::Address) => match system::address() {
            Some(at) => {
                print!("{at}");
                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        },
        Ok(Command::FreePort) => {
            let any = std::net::Ipv4Addr::UNSPECIFIED;
            match (9001..9101).find(|p| std::net::TcpListener::bind((any, *p)).is_ok()) {
                Some(port) => {
                    print!("{port}");
                    ExitCode::SUCCESS
                }
                None => ExitCode::FAILURE,
            }
        }
        Ok(Command::CheckFolder { folder }) => match folder::check(&folder) {
            Ok(()) => ExitCode::SUCCESS,
            Err(why) => {
                println!("{why}");
                ExitCode::FAILURE
            }
        },
        Ok(Command::AccountLink { data, name }) => account_link(&data, &name),
        Ok(Command::Import {
            paths,
            folder,
            into,
            apply,
        }) => import(&paths, &folder, into.as_deref(), apply),
        Ok(Command::Worker { paths, concurrency }) => {
            variants::set_workers(concurrency);
            worker(paths)
        }
        Ok(Command::Scan { paths, concurrency }) => {
            variants::set_workers(concurrency);
            match scan_once(&paths) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::from(3),
                Err(()) => ExitCode::FAILURE,
            }
        }
        Ok(Command::Scrub { paths }) => scrub(&paths),
        Ok(Command::Backup { data, into }) => {
            let into = into.unwrap_or_else(|| backup::folder(&data));
            match backup::take(&data, &into) {
                Ok(at) => {
                    println!("{}", at.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("koma backup: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Ok(Command::Restore { paths, from }) => restore_backup(&paths, &from),
        Ok(Command::Healthcheck { listen }) => {
            let target = health::probe_target(listen);
            match health::probe(target, Duration::from_secs(2)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("koma healthcheck: {target}: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Ok(Command::Help) => {
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("koma {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprint!("koma: {e}\n\n{}", cli::USAGE);
            ExitCode::from(2)
        }
    }
}

/// `koma account link <name>`: a sign-in link for `name`, made from the
/// shell (a lost admin password, or the first account without the setup
/// code). An account of that name is made if there is none: the admin if
/// it is the first.
/// `koma import <folder> --into <library> [--apply]`: the plan, printed;
/// applied, queued for the worker as a change of the admin's (the server's
/// shell is the admin's), shown on `/jobs` and undoable there. Into a
/// shared library or one of the admin's own, by name (or folder); with no
/// `--into`, those libraries are listed.
fn import(
    paths: &cli::Paths,
    folder: &std::path::Path,
    into: Option<&str>,
    apply: bool,
) -> ExitCode {
    // An unpacked takeout: its manifest says the libraries.
    if let Some(m) = crate::import::manifest(folder) {
        return match m {
            Ok(m) => import_takeout(paths, folder, &m, apply),
            Err(e) => {
                eprintln!("koma import: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let planned = (|| -> Result<(crate::import::Plan, String), String> {
        let admin = auth::open(&paths.data)
            .map_err(|e| e.to_string())?
            .all()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|x| x.role == accounts::Role::Admin)
            .ok_or("there is no admin yet: make the first account first")?;
        let c = catalog::Catalog::open(&paths.data.join("koma.db")).map_err(|e| e.to_string())?;
        let libraries: Vec<libraries::Library> = libraries::Library::all(
            c.library_keys().map_err(|e| e.to_string())?,
            &c.library_settings().map_err(|e| e.to_string())?,
        )
        .into_iter()
        .filter(|l| l.visible_to(admin.id) && !l.folder.is_empty())
        .collect();
        let list = || {
            libraries
                .iter()
                .map(|l| {
                    format!(
                        "  {}{}",
                        l.name,
                        if l.owner.is_some() { " (private)" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let Some(into) = into else {
            return Err(if libraries.is_empty() {
                "choose the library to import into with --into <library>; there is none yet: \
                 make one first (/settings)"
                    .to_owned()
            } else {
                format!(
                    "choose the library to import into with --into <library>:\n{}",
                    list()
                )
            });
        };
        let found: Vec<&libraries::Library> = libraries
            .iter()
            .filter(|l| l.folder == into || l.name.to_lowercase() == into.to_lowercase())
            .collect();
        let library = match found[..] {
            [l] => l,
            [] => {
                return Err(format!(
                    "there is no library {into}; there are:\n{}",
                    list()
                ));
            }
            _ => {
                return Err(format!(
                    "two libraries are named {into}: give its folder instead ({})",
                    found
                        .iter()
                        .map(|l| l.folder.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        };
        let plan = crate::import::plan(folder, &paths.library, &c, &library.folder)?;
        Ok((plan, library.folder.clone()))
    })();
    let (plan, into) = match planned {
        Ok(p) => p,
        Err(e) => {
            eprintln!("koma import: {e}");
            return ExitCode::FAILURE;
        }
    };
    print!("{}", import_text(folder, &plan));
    if !apply {
        println!(
            "\nNothing has changed. To import, run again with --apply: the worker does it, \
             shown on /jobs, and it can be undone there."
        );
        return ExitCode::SUCCESS;
    }
    if plan.new_books().next().is_none() {
        println!("\nNothing to import.");
        return ExitCode::SUCCESS;
    }
    let source = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let queued = auth::open(&paths.data)
        .map_err(|e| e.to_string())
        .and_then(|a| {
            let admin = a
                .all()
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|x| x.role == accounts::Role::Admin)
                .ok_or("there is no admin yet: make the first account first")?;
            let name = source
                .file_name()
                .map_or_else(|| source.to_string_lossy(), |n| n.to_string_lossy());
            let payload =
                serde_json::json!({ "source": source.to_string_lossy(), "into": into }).to_string();
            a.queue_op(
                admin.id,
                &admin.name,
                "import",
                &payload,
                &format!("import of {name}"),
            )
            .map_err(|e| e.to_string())
        });
    match queued {
        Ok(id) => {
            println!(
                "\nQueued for the worker, as change {id}: follow it on /jobs, where it can be undone."
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("koma import: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `koma import <folder>` of an unpacked takeout (M9, wave 2e-3): each
/// library of its manifest goes into the library of that name (shared, or
/// the admin's own, as it was), made first if there is none, its books
/// checked against the manifest first. One change per library to make,
/// one import per library, all the admin's, in that order.
fn import_takeout(
    paths: &cli::Paths,
    folder: &std::path::Path,
    m: &crate::import::Manifest,
    apply: bool,
) -> ExitCode {
    let planned = (|| -> Result<_, String> {
        let a = auth::open(&paths.data).map_err(|e| e.to_string())?;
        let admin = a
            .all()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|x| x.role == accounts::Role::Admin)
            .ok_or("there is no admin yet: make the first account first")?;
        let c = catalog::Catalog::open(&paths.data.join("koma.db")).map_err(|e| e.to_string())?;
        let steps =
            crate::import::takeout_steps(&c, &paths.library, folder, m, (admin.id, &admin.name))?
                .into_iter()
                .map(|s| (s.shelf, s.into, s.new, s.source, s.plan))
                .collect::<Vec<_>>();
        Ok((admin, steps))
    })();
    let (admin, steps) = match planned {
        Ok(p) => p,
        Err(e) => {
            eprintln!("koma import: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "A takeout: {} librar{}, {} book{}.",
        m.libraries.len(),
        if m.libraries.len() == 1 { "y" } else { "ies" },
        m.books.len(),
        if m.books.len() == 1 { "" } else { "s" }
    );
    for (shelf, _, new, source, plan) in &steps {
        println!(
            "\n{} ({}{}):",
            shelf.name,
            if shelf.shared { "shared" } else { "yours" },
            if *new { ", made first" } else { "" },
        );
        print!("{}", import_text(source, plan));
    }
    let unlike = crate::import::unlike(folder, m);
    if !unlike.is_empty() {
        println!("\nNot as the takeout made them:");
        for (path, why) in &unlike {
            println!("  {path}  {why}");
        }
    }
    if !apply {
        println!(
            "\nNothing has changed. To import, run again with --apply: the worker does it, \
             shown on /jobs, and it can be undone there."
        );
        return ExitCode::SUCCESS;
    }
    if !unlike.is_empty() {
        eprintln!(
            "koma import: {} book{} not as the takeout made them: nothing queued",
            unlike.len(),
            if unlike.len() == 1 { " is" } else { "s are" }
        );
        return ExitCode::FAILURE;
    }
    let queued = auth::open(&paths.data)
        .map_err(|e| e.to_string())
        .and_then(|a| {
            let mut ids = Vec::new();
            for (shelf, into, new, source, plan) in &steps {
                if *new {
                    let payload = serde_json::json!({
                        "action": "make", "folder": into, "name": shelf.name,
                        "kind": shelf.kind.as_str(),
                        "owner": (!shelf.shared).then_some(admin.id),
                    });
                    ids.push(
                        a.queue_op(
                            admin.id,
                            &admin.name,
                            "library",
                            &payload.to_string(),
                            &format!("Make the library {}", shelf.name),
                        )
                        .map_err(|e| e.to_string())?,
                    );
                }
                if plan.new_books().next().is_none() {
                    continue;
                }
                let source = source.canonicalize().unwrap_or_else(|_| source.clone());
                let payload =
                    serde_json::json!({ "source": source.to_string_lossy(), "into": into });
                ids.push(
                    a.queue_op(
                        admin.id,
                        &admin.name,
                        "import",
                        &payload.to_string(),
                        &format!("import of {} (takeout)", shelf.name),
                    )
                    .map_err(|e| e.to_string())?,
                );
            }
            Ok(ids)
        });
    match queued {
        Ok(ids) => {
            println!(
                "\nQueued for the worker, as change{} {}: follow them on /jobs, where they can be undone.",
                if ids.len() == 1 { "" } else { "s" },
                ids.iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("koma import: {e}");
            ExitCode::FAILURE
        }
    }
}

/// An import's plan in words: what goes in, and how.
fn import_text(folder: &std::path::Path, plan: &crate::import::Plan) -> String {
    use crate::import::{State, human};
    use std::fmt::Write as _;
    let mut out = String::new();
    let (mut new, mut already, mut taken, mut size) = (0, 0, 0, 0);
    for b in &plan.books {
        let what = match &b.state {
            State::New => {
                new += 1;
                size += b.size;
                "new".to_owned()
            }
            State::Already(name) => {
                already += 1;
                format!("already in the library, as {name}")
            }
            State::Clash => {
                taken += 1;
                size += b.size;
                "its place is taken: it goes in with a “(2)”".to_owned()
            }
        };
        let _ = writeln!(
            out,
            "  {}{}  {what}",
            b.rel,
            if b.photos { "/" } else { "" }
        );
    }
    let mut head = format!(
        "Import of {} into the library: {} book{}",
        folder.display(),
        plan.books.len(),
        if plan.books.len() == 1 { "" } else { "s" }
    );
    let _ = write!(head, ", {new} new");
    if taken > 0 {
        let _ = write!(head, ", {taken} with a name taken");
    }
    if already > 0 {
        let _ = write!(head, ", {already} already in the library");
    }
    let _ = writeln!(head, " ({})", human(size));
    let mut how = match &plan.links {
        Ok(()) => {
            "Hard links: yes. The books stay where they are and take no more space.\n".to_owned()
        }
        Err(why) => format!(
            "Hard links: no, {why}. Each book is copied: {} more.\n",
            human(plan.copy_bytes())
        ),
    };
    if plan.pack_bytes() > 0 {
        let _ = writeln!(
            how,
            "Folders of images are packed into one archive each (one file per book): {} more. \
             The folder can be deleted once the import is done.",
            human(plan.pack_bytes())
        );
    }
    format!("{head}{how}{out}")
}

fn account_link(data: &std::path::Path, name: &str) -> ExitCode {
    let made = auth::open(data).map_err(|e| e.to_string()).and_then(|a| {
        let account = match a.by_name(name).map_err(|e| e.to_string())? {
            Some(account) => account,
            None => a
                .create(name, accounts::Role::Guest, None)
                .map_err(|e| match e {
                    accounts::CreateError::BadName => {
                        "a name is lower-case letters, digits, '.', '_' and '-', at most 32"
                            .to_owned()
                    }
                    e => format!("{e:?}"),
                })?,
        };
        let token = a.new_link(account.id).map_err(|e| e.to_string())?;
        Ok((account, token))
    });
    match made {
        Ok((account, token)) => {
            println!(
                "A sign-in link for {} ({}), good once, for 24 hours. Open it on your server:\n\n  /join/{}\n\nfor example http://localhost:9001/join/{}",
                account.name,
                account.role.as_str(),
                b64::encode(&token),
                b64::encode(&token)
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("koma account link: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Applies the library settings changed in the UI that the catalogue has
/// not taken yet (queued by `koma serve` in accounts.db). Errors are logged.
fn apply_settings(data: &std::path::Path, catalog: &catalog::Catalog) -> bool {
    let result = (|| -> Result<usize, rusqlite::Error> {
        let Some(a) = accounts::Accounts::open_read_only(&data.join("accounts.db"))? else {
            return Ok(0);
        };
        let changes = a.changes_after(catalog.settings_applied()?)?;
        for c in &changes {
            catalog.apply_setting(c)?;
            log::info(
                "worker: library settings changed",
                &[("library", &c.folder), ("name", &c.name)],
            );
        }
        Ok(changes.len())
    })();
    match result {
        Ok(n) => n > 0,
        Err(e) => {
            log::error(
                "worker: cannot apply library settings",
                &[("error", &e.to_string())],
            );
            false
        }
    }
}

/// How often the worker looks for library settings and changes queued in
/// the UI: often, so a quick change (a move, a delete) shows at once.
const TICK: Duration = Duration::from_millis(250);

/// How often the trash is checked for things past their keep time.
const EXPIRE_EVERY: Duration = Duration::from_secs(60);

/// How often the idle worker looks whether conversions may run (the night
/// window opened, Run now was pressed).
const CONVERT_LOOK: Duration = Duration::from_secs(5);

/// How long after its jobs failed (a disk error) the worker tries them again.
const RETRY_AFTER: Duration = Duration::from_secs(300);

/// What the worker looks at between jobs and while idle: library settings
/// and changes queued in the UI, and now and then the trash's keep time.
/// Returns whether a setting or a change was applied, so that the jobs
/// they call for (page copies of uploads, other widths) run next.
fn tick(
    paths: &cli::Paths,
    catalog: &mut catalog::Catalog,
    expired: &std::cell::Cell<std::time::Instant>,
) -> bool {
    let settings = apply_settings(&paths.data, catalog);
    let changes = organise::run(&paths.library, &paths.data, catalog);
    // Parts of pages encoded for Convert pages' preview: asked for by a
    // page someone has open.
    preview::run(&paths.library, &paths.data, catalog);
    // Which pages move, for Optimize: read once, after they are scanned.
    motion::run(&paths.library, &paths.data, catalog);
    if expired.get().elapsed() >= EXPIRE_EVERY {
        expired.set(std::time::Instant::now());
        organise::expire_trash(&paths.data, catalog);
        convert::expire(&paths.data, catalog);
    }
    settings || changes
}

/// `koma restore <folder>`: holds the worker's lock, so it fails while a
/// worker runs.
fn restore_backup(paths: &cli::Paths, from: &std::path::Path) -> ExitCode {
    let Ok(_lock) = lock_data(paths) else {
        return ExitCode::FAILURE;
    };
    match backup::restore(&paths.data, from) {
        Ok(done) => {
            println!("Restored {}.", done.files.join(" and "));
            if let Some(before) = done.before {
                println!("What was there before: {}", before.display());
            }
            if done.missing > 0 {
                println!(
                    "Books with a file missing from {}: {}. Copy the files back there, or run \
                     `koma scrub` for their names.",
                    paths.data.join("blobs").display(),
                    done.missing
                );
            }
            println!("Start Koma-1 again to use it.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("koma restore: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Takes the worker's lock on `paths.data`, made if there is none: only one
/// process writes the catalogue. Errors are logged.
fn lock_data(paths: &cli::Paths) -> Result<std::fs::File, ()> {
    let data = paths.data.to_string_lossy();
    // The library is in the data folder, and Koma-1's own.
    if let Err(e) = std::fs::create_dir_all(&paths.library) {
        log::error(
            "scan: cannot create the data folder",
            &[("path", &data), ("error", &e.to_string())],
        );
        return Err(());
    }
    let lock_path = paths.data.join("worker.lock");
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .and_then(|f| {
            // The server takes it for a moment to see if a worker runs.
            let mut tries = 0;
            loop {
                match f.try_lock() {
                    Ok(()) => return Ok(f),
                    Err(std::fs::TryLockError::WouldBlock) if tries < 10 => {
                        tries += 1;
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(std::fs::TryLockError::WouldBlock) => {
                        return Err(io::Error::other(
                            "another koma worker or scan is using this data folder",
                        ));
                    }
                    Err(std::fs::TryLockError::Error(e)) => return Err(e),
                }
            }
        });
    lock.map_err(|e| {
        log::error(
            "scan: cannot lock the data folder",
            &[
                ("path", &lock_path.to_string_lossy()),
                ("error", &e.to_string()),
            ],
        );
    })
}

/// Opens the catalogue under `paths.data` for writing, holding the worker
/// lock so that only one process indexes into it. Errors are logged.
fn open_for_writing(paths: &cli::Paths) -> Result<(catalog::Catalog, std::fs::File), ()> {
    let lock = lock_data(paths)?;
    if let Err(e) = schema::none_newer(&paths.data) {
        log::error("cannot start", &[("error", &e.to_string())]);
        return Err(());
    }
    let db = paths.data.join("koma.db");
    match catalog::Catalog::open(&db) {
        Ok(c) => Ok((c, lock)),
        Err(e) => {
            log::error(
                "scan: cannot open the catalogue",
                &[("path", &db.to_string_lossy()), ("error", &e.to_string())],
            );
            Err(())
        }
    }
}

/// `koma scrub`: holds the worker's lock, so it fails (1) while a worker
/// or a scan runs; 3 if a blob changed, cannot be read or is missing. A
/// data folder with no catalogue has nothing stored: clean, and left as it
/// is (nothing is made in it).
fn scrub(paths: &cli::Paths) -> ExitCode {
    let db = paths.data.join("koma.db");
    if !db.is_file() {
        log::info(
            "scrub: nothing stored yet",
            &[("path", &db.to_string_lossy())],
        );
        return ExitCode::SUCCESS;
    }
    let Ok((catalog, _lock)) = open_for_writing(paths) else {
        return ExitCode::FAILURE;
    };
    match scrub::scrub(&paths.data, &catalog) {
        Ok(report) if report.clean() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(3),
        Err(e) => {
            log::error("scrub: failed", &[("error", &e)]);
            ExitCode::FAILURE
        }
    }
}

/// Scans the library once and works through every queued job. Returns
/// whether every book could be read; errors are logged.
fn scan_once(paths: &cli::Paths) -> Result<bool, ()> {
    let (mut catalog, _lock) = open_for_writing(paths)?;
    resume(&catalog)?;
    pass(paths, &mut catalog, scan::Check::Files, &|| false)?;
    match catalog.errors() {
        Ok(errors) => Ok(errors.is_empty()),
        Err(e) => {
            log::error("scan: failed", &[("error", &e.to_string())]);
            Err(())
        }
    }
}

/// Puts jobs interrupted by the last stop back in the queue.
fn resume(catalog: &catalog::Catalog) -> Result<(), ()> {
    match catalog.requeue_running() {
        Ok(0) => Ok(()),
        Ok(n) => {
            log::info(
                "worker: resuming interrupted jobs",
                &[("jobs", &n.to_string())],
            );
            Ok(())
        }
        Err(e) => {
            log::error(
                "worker: cannot read the job queue",
                &[("error", &e.to_string())],
            );
            Err(())
        }
    }
}

/// One scan of the library, then the job queue until it is empty or
/// `should_stop` says so.
fn pass(
    paths: &cli::Paths,
    catalog: &mut catalog::Catalog,
    check: scan::Check,
    should_stop: &dyn Fn() -> bool,
) -> Result<(), ()> {
    apply_settings(&paths.data, catalog);
    organise::run(&paths.library, &paths.data, catalog);
    let started = (std::time::Instant::now(), system::cpu_time());
    log::info(
        "scan: started",
        &[
            ("library", &paths.library.to_string_lossy()),
            (
                "check",
                if check == scan::Check::Files {
                    "files"
                } else {
                    "folders"
                },
            ),
        ],
    );
    let mut report = scan::intake(&paths.library, &paths.data, catalog, check).map_err(|e| {
        log::error("scan: failed", &[("error", &e.to_string())]);
    })?;
    scan::run_jobs(
        &paths.library,
        &paths.data,
        catalog,
        &mut report,
        should_stop,
    )
    .map_err(|e| {
        log::error("scan: failed", &[("error", &e.to_string())]);
    })?;
    scan::log_report(&report, started);
    // Every original's CRC-32, for ZIPs of books (once, for those before).
    blobs::fill_crcs(&paths.data, catalog);
    // One file per book: photo folders the intake found packed.
    pack::pack_photo_books(&paths.data, catalog);
    // No default library: what the intake found loose at the top gets one.
    libraries::rehome_default(catalog);
    // Every library a row, with its owner.
    libraries::ensure(&paths.data, catalog);
    // Bytes nothing needs any more (books forgotten or read again since).
    blobs::free_unused(&paths.data, catalog);
    // Cosplay libraries kept in Cosplayer / Set / variant folders.
    organise::tidy(&paths.library, &paths.data, catalog);
    Ok(())
}

/// Runs `work` as a Windows service, logging to `log`.
#[cfg(windows)]
fn as_service(work: impl FnOnce() -> ExitCode + Send + 'static, log: &std::path::Path) -> ExitCode {
    if let Err(e) = log::to_file(log.to_owned()) {
        eprintln!("koma service: cannot log to {}: {e}", log.display());
        return ExitCode::FAILURE;
    }
    let work = move || u8::from(work() != ExitCode::SUCCESS);
    match koma_windows::service::run(signal::stop, work) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error(
                "service: Windows did not start this as a service; use koma run",
                &[("error", &e.to_string())],
            );
            eprintln!("koma service is started by Windows; to start Koma-1 yourself: koma run");
            ExitCode::FAILURE
        }
    }
}

/// Never asked for: `cli` knows no `koma service` here.
#[cfg(not(windows))]
fn as_service(_: impl FnOnce() -> ExitCode, _: &std::path::Path) -> ExitCode {
    ExitCode::FAILURE
}

/// Lowers the worker's priority to nice 19 before it starts any thread
/// (threads take their nice from the one that starts them), so that
/// `koma serve`, and anything else on the machine, comes first. Linux takes
/// a thread's I/O priority from its nice when none is set, so this is also
/// the lowest best-effort I/O priority; the idle I/O class would need a
/// system call with no safe wrapper. Between containers the kernel shares
/// CPU by their weight, not by nice: give the worker's a lower one
/// (https://nukvah.github.io/koma1/docs/install/). A failure is logged, not fatal.
fn yield_to_serve() {
    match system::lowest_priority() {
        Ok(()) => log::info(
            "worker: low priority",
            &[("pages_at_once", &variants::workers().to_string())],
        ),
        Err(e) => log::error(
            "worker: cannot lower its priority",
            &[("error", &e.to_string())],
        ),
    }
}

/// The worker: scans the library once when it starts (Koma-1 keeps it, and
/// nothing else writes there, so there is nothing to look for after), works
/// through the job queue, then carries out the settings and changes made in
/// the UI, and the jobs they call for, until stopped (SIGTERM or Ctrl-C). A
/// stop is honoured between jobs; a job cut short by a kill runs again on
/// the next start.
fn worker(paths: cli::Paths) -> ExitCode {
    if !together::follow_server() {
        return ExitCode::FAILURE;
    }
    yield_to_serve();
    let Ok((mut catalog, lock)) = open_for_writing(&paths) else {
        return ExitCode::FAILURE;
    };
    if resume(&catalog).is_err() {
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            log::error("worker: cannot start runtime", &[("error", &e.to_string())]);
            return ExitCode::FAILURE;
        }
    };
    // A second connection applies settings and changes between jobs, while
    // the first is busy with a scan.
    let side = std::cell::RefCell::new(catalog::Catalog::open(&paths.data.join("koma.db")).ok());
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let work = move || {
        let _lock = lock;
        let stop_seen = std::cell::Cell::new(false);
        let checked = std::cell::Cell::new(std::time::Instant::now());
        let expired = std::cell::Cell::new(
            std::time::Instant::now()
                .checked_sub(EXPIRE_EVERY)
                .unwrap_or_else(std::time::Instant::now),
        );
        // A setting or change applied between jobs (on the second
        // connection) may call for jobs after the queue was last looked at:
        // they run once the worker is idle.
        let applied_meanwhile = std::cell::Cell::new(false);
        let should_stop = || {
            if checked.get().elapsed() >= TICK
                && let Some(c) = side.borrow_mut().as_mut()
            {
                checked.set(std::time::Instant::now());
                if tick(&paths, c, &expired) {
                    applied_meanwhile.set(true);
                }
            }
            if !stop_seen.get() {
                stop_seen.set(!matches!(
                    stopped.try_recv(),
                    Err(std::sync::mpsc::TryRecvError::Empty)
                ));
            }
            stop_seen.get()
        };
        // A failed scan is logged; the worker still carries out changes,
        // and tries the queue again later.
        let first = pass(&paths, &mut catalog, scan::Check::Files, &should_stop);
        if should_stop() {
            return;
        }
        log::info("worker: idle", &[]);
        // After jobs failed (a disk error), the queue is tried again a
        // little later, not only at the next start.
        let mut retry_at = first
            .is_err()
            .then(|| std::time::Instant::now() + RETRY_AFTER);
        let mut looked_at_conversions = std::time::Instant::now();
        // A look for settings and changes from the UI every quarter second;
        // what they call for (an upload's page copies, a library's new
        // widths) is made at once. Conversions waiting for the night
        // window, or for Run now, are looked at every few seconds.
        loop {
            match stopped.recv_timeout(TICK) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let applied = tick(&paths, &mut catalog, &expired);
                    let retry = retry_at.is_some_and(|at| std::time::Instant::now() >= at);
                    let convert = looked_at_conversions.elapsed() >= CONVERT_LOOK && {
                        looked_at_conversions = std::time::Instant::now();
                        convert::due(&paths.data, &catalog)
                    };
                    if applied | applied_meanwhile.replace(false) | retry | convert {
                        retry_at = None;
                        let mut report = scan::ScanReport::default();
                        let ran = scan::run_jobs(
                            &paths.library,
                            &paths.data,
                            &mut catalog,
                            &mut report,
                            &should_stop,
                        );
                        if let Err(e) = ran {
                            log::error(
                                "worker: jobs failed; trying again in five minutes",
                                &[("error", &e.to_string())],
                            );
                            retry_at = Some(std::time::Instant::now() + RETRY_AFTER);
                        } else if report.variant_pages > 0 || report.indexed > 0 {
                            log::info(
                                "worker: jobs done",
                                &[
                                    ("indexed", &report.indexed.to_string()),
                                    ("variant_pages", &report.variant_pages.to_string()),
                                ],
                            );
                        }
                        if should_stop() {
                            return;
                        }
                    }
                }
                _ => return,
            }
        }
    };
    runtime.block_on(async {
        let mut task = tokio::task::spawn_blocking(work);
        tokio::select! {
            _ = &mut task => {}
            _ = signal::shutdown() => {
                log::info("worker: stopping after the current job", &[]);
                let _ = stop.send(());
                let _ = task.await;
            }
        }
    });
    log::info("worker: stopped", &[]);
    ExitCode::SUCCESS
}
