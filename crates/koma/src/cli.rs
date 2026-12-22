//! Command line parsing. Hand-written: a few subcommands and flags don't
//! justify a dependency.

use std::collections::HashMap;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;

pub const DEFAULT_LISTEN: &str = "0.0.0.0:9001";
pub const DEFAULT_DATA: &str = "/data";

pub const USAGE: &str = "\
Usage: koma <command> [options]

Commands:
  run          The server and the worker together: all a home server needs.
               The worker is started again if it stops
  serve        Serve the library over HTTP, with koma worker beside it
  worker       Index the library once at start, then make page copies and
               carry out the changes made in the UI, until stopped
  scan         Index the library and make its page copies once, then exit
  import <folder> --into <library> [--apply]
               Plan bringing the books in a folder into a library, once:
               prints what goes in, and whether hard links work or a copy is
               made. --apply hands it to the running worker (on /jobs,
               undoable); the folder is only read
  scrub        Check the stored books against their hashes, with the worker
               stopped: frees what nothing needs, then reports blobs changed
               or missing (exit 3) and changes left unfinished
  backup [<folder>]
               Copy the catalogue and the accounts, while Koma-1 runs, into a
               new folder in <folder> (else <data>/backups). The books are
               the files in <data>/blobs: copy those too, after this
  restore <folder>
               Put a backup back, with the server and the worker stopped.
               What it replaces is copied to <data>/backups first
  account link <name>
               Print a sign-in link for an account, made if there is none
               (the first account is the admin)
  check-folder <folder>
               Say whether a new Koma-1 can keep its data in a folder (what
               the Windows installer asks): exit 0, or 1 and why not
  free-port    Print a port nothing listens on, 9001 or the next (the same)
  address      Print this computer's address on its network (the same)
  service      As run, for Windows to start as a service: it logs to
               <data>/logs/koma.log
  healthcheck  Exit 0 if the local server answers GET /healthz

Options:
  --listen <addr>   Address to listen on (run, serve) or probe (healthcheck).
                    Default: $KOMA_LISTEN, else 0.0.0.0:9001
  --data <dir>      The catalogue, blobs and the library, <dir>/library (serve
                    reads; worker, scan, scrub and restore write).
                    Default: $KOMA_DATA, else /data
  --concurrency <n> Pages made at once (run, worker, scan): a number, or auto for
                    one per CPU koma may use. Default: $KOMA_CONCURRENCY,
                    else auto
  --trust-header <name>
                    Sign in by this header from a sign-in proxy (run, serve),
                    e.g. Remote-User. Default: $KOMA_TRUST_HEADER, else off
  --trust-proxy <addresses>
                    The proxy's addresses or networks, comma-separated
                    (run, serve). Default: $KOMA_TRUST_PROXY
  --update-check <on|off>
                    Look on GitHub once a day for a newer Koma-1, to tell the
                    admin (run, serve); it can be turned off on /updates too.
                    Default: $KOMA_UPDATE_CHECK, else on
  -h, --help        Show this help
  -V, --version     Show the version
";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Serve {
        listen: SocketAddr,
        paths: Paths,
        auth: crate::auth::Config,
        /// Whether it may look for a newer Koma-1.
        update_check: bool,
    },
    /// `koma run`: serve, with a worker kept beside it; or `koma service`,
    /// the same as a Windows service.
    Run {
        service: bool,
        listen: SocketAddr,
        paths: Paths,
        auth: crate::auth::Config,
        /// As for the worker.
        concurrency: usize,
        /// As for `serve`.
        update_check: bool,
    },
    /// `koma account link <name>`.
    AccountLink {
        data: PathBuf,
        name: String,
    },
    Worker {
        paths: Paths,
        /// Pages made at once; 0: one per CPU (`variants::set_workers`).
        concurrency: usize,
    },
    Scan {
        paths: Paths,
        /// As for the worker.
        concurrency: usize,
    },
    /// `koma import <folder> --into <library> [--apply]`.
    Import {
        paths: Paths,
        folder: PathBuf,
        /// The library it goes into, by name (or folder); `None`: not
        /// chosen yet, so the libraries are listed.
        into: Option<String>,
        /// Queue it for the worker; otherwise only the plan is printed.
        apply: bool,
    },
    /// `koma scrub`.
    Scrub {
        paths: Paths,
    },
    /// `koma backup [<folder>]`.
    Backup {
        data: PathBuf,
        /// Where the backup's folder is made; `None`: `<data>/backups`.
        into: Option<PathBuf>,
    },
    /// `koma restore <folder>`.
    Restore {
        paths: Paths,
        from: PathBuf,
    },
    /// `koma address`.
    Address,
    /// `koma free-port`.
    FreePort,
    /// `koma check-folder <folder>`.
    CheckFolder {
        folder: PathBuf,
    },
    Healthcheck {
        listen: SocketAddr,
    },
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Paths {
    /// The books: `<data>/library` ([`Paths::in_data`]), except in tests.
    pub library: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    /// The data folder `data` and the library it holds, `<data>/library`.
    pub fn in_data(data: PathBuf) -> Self {
        Self {
            library: data.join("library"),
            data,
        }
    }
}

/// The environment variables koma reads, passed in so tests don't touch the
/// real environment.
#[derive(Default)]
pub struct Env {
    pub listen: Option<OsString>,
    pub data: Option<OsString>,
    pub concurrency: Option<OsString>,
    pub trust_header: Option<OsString>,
    pub trust_proxy: Option<OsString>,
    pub update_check: Option<OsString>,
}

impl Env {
    pub fn from_process() -> Self {
        Self {
            listen: std::env::var_os("KOMA_LISTEN"),
            data: std::env::var_os("KOMA_DATA"),
            concurrency: std::env::var_os("KOMA_CONCURRENCY"),
            trust_header: std::env::var_os("KOMA_TRUST_HEADER"),
            trust_proxy: std::env::var_os("KOMA_TRUST_PROXY"),
            update_check: std::env::var_os("KOMA_UPDATE_CHECK"),
        }
    }
}

pub fn parse<I>(args: I, env: Env) -> Result<Command, String>
where
    I: IntoIterator<Item = OsString>,
{
    let args = args
        .into_iter()
        .map(|a| {
            a.into_string()
                .map_err(|a| format!("argument is not UTF-8: {a:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let Some((command, rest)) = args.split_first() else {
        return Err("missing command".into());
    };

    if rest.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(Command::Help);
    }

    match command.as_str() {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "-V" | "--version" => Ok(Command::Version),
        "service" if !cfg!(windows) => Err("koma service is for Windows (try: koma run)".into()),
        "serve" | "run" | "service" => {
            let both = command != "serve";
            let mut known = vec![
                "--listen",
                "--data",
                "--trust-header",
                "--trust-proxy",
                "--update-check",
            ];
            if both {
                known.push("--concurrency");
            }
            let opts = options(rest, &known)?;
            let text =
                |flag: &str, var: Option<OsString>, name: &str| -> Result<Option<String>, String> {
                    match (opts.get(flag), var) {
                        (Some(v), _) => Ok(Some(v.clone())),
                        (None, Some(v)) => v
                            .into_string()
                            .map(Some)
                            .map_err(|_| format!("{name} is not UTF-8")),
                        (None, None) => Ok(None),
                    }
                };
            let header = text(
                "--trust-header",
                env.trust_header.clone(),
                "KOMA_TRUST_HEADER",
            )?;
            let proxies = text("--trust-proxy", env.trust_proxy.clone(), "KOMA_TRUST_PROXY")?;
            let listen = listen(opts.get("--listen"), env.listen.clone())?;
            let auth = crate::auth::Config::parse(header.as_deref(), proxies.as_deref())?;
            let update_check = match pick(
                opts.get("--update-check"),
                env.update_check.clone(),
                "KOMA_UPDATE_CHECK",
                "on",
            )?
            .as_str()
            {
                "on" => true,
                "off" => false,
                other => return Err(format!("--update-check is on or off, not {other}")),
            };
            if both {
                let concurrency = concurrency(opts.get("--concurrency"), env.concurrency.clone())?;
                return Ok(Command::Run {
                    service: command == "service",
                    listen,
                    auth,
                    concurrency,
                    update_check,
                    paths: paths_from(&opts, env)?,
                });
            }
            Ok(Command::Serve {
                listen,
                auth,
                update_check,
                paths: paths_from(&opts, env)?,
            })
        }
        "account" => match rest.split_first() {
            Some((sub, rest)) if sub == "link" => {
                let (name, rest) = rest.split_first().ok_or("account link needs a name")?;
                let opts = options(rest, &["--data"])?;
                Ok(Command::AccountLink {
                    data: pick(opts.get("--data"), env.data, "KOMA_DATA", DEFAULT_DATA)?.into(),
                    name: name.clone(),
                })
            }
            _ => Err("unknown account command (try: koma account link <name>)".into()),
        },
        "address" => Ok(Command::Address),
        "free-port" => Ok(Command::FreePort),
        "check-folder" => match rest {
            [folder] => Ok(Command::CheckFolder {
                folder: folder.into(),
            }),
            _ => Err("check-folder needs a folder".into()),
        },
        "healthcheck" => {
            let opts = options(rest, &["--listen"])?;
            Ok(Command::Healthcheck {
                listen: listen(opts.get("--listen"), env.listen)?,
            })
        }
        "worker" => {
            let opts = options(rest, &["--data", "--concurrency"])?;
            let concurrency = concurrency(opts.get("--concurrency"), env.concurrency.clone())?;
            Ok(Command::Worker {
                paths: paths_from(&opts, env)?,
                concurrency,
            })
        }
        "scan" => {
            let opts = options(rest, &["--data", "--concurrency"])?;
            let concurrency = concurrency(opts.get("--concurrency"), env.concurrency.clone())?;
            Ok(Command::Scan {
                paths: paths_from(&opts, env)?,
                concurrency,
            })
        }
        "import" => {
            let apply = rest.iter().any(|a| a == "--apply");
            let rest: Vec<String> = rest.iter().filter(|a| *a != "--apply").cloned().collect();
            let (folder, rest) = rest
                .split_first()
                .filter(|(f, _)| !f.starts_with("--"))
                .ok_or("import needs a folder: koma import <folder> --into <library> [--apply]")?;
            let opts = options(rest, &["--data", "--into"])?;
            Ok(Command::Import {
                paths: paths_from(&opts, env)?,
                folder: folder.into(),
                into: opts.get("--into").cloned(),
                apply,
            })
        }
        "scrub" => {
            let opts = options(rest, &["--data"])?;
            Ok(Command::Scrub {
                paths: paths_from(&opts, env)?,
            })
        }
        "backup" => {
            let (into, rest) = match rest.split_first() {
                Some((f, more)) if !f.starts_with("--") => (Some(f.into()), more),
                _ => (None, rest),
            };
            let opts = options(rest, &["--data"])?;
            Ok(Command::Backup {
                data: paths_from(&opts, env)?.data,
                into,
            })
        }
        "restore" => {
            let (from, rest) = rest
                .split_first()
                .filter(|(f, _)| !f.starts_with("--"))
                .ok_or("restore needs a backup's folder: koma restore <folder>")?;
            let opts = options(rest, &["--data"])?;
            Ok(Command::Restore {
                paths: paths_from(&opts, env)?,
                from: from.into(),
            })
        }
        other => Err(format!("unknown command: {other}")),
    }
}

/// Parses `--name value` and `--name=value` for the allowed names; the last one wins.
fn options(
    rest: &[String],
    allowed: &[&'static str],
) -> Result<HashMap<&'static str, String>, String> {
    let mut found = HashMap::new();
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (arg.as_str(), None),
        };
        let Some(&name) = allowed.iter().find(|&&a| a == name) else {
            return Err(format!("unknown option: {arg}"));
        };
        let value = match inline {
            Some(value) => value,
            None => iter.next().ok_or(format!("{name} needs a value"))?.clone(),
        };
        found.insert(name, value);
    }
    Ok(found)
}

/// `--listen` wins over `KOMA_LISTEN`, which wins over the default.
fn listen(flag: Option<&String>, env: Option<OsString>) -> Result<SocketAddr, String> {
    let raw = pick(flag, env, "KOMA_LISTEN", DEFAULT_LISTEN)?;
    raw.parse()
        .map_err(|_| format!("not a socket address (expected ip:port): {raw}"))
}

/// `--concurrency` wins over `KOMA_CONCURRENCY`, which wins over `auto`:
/// a number of pages from 1 to 1024, or 0 for `auto`.
fn concurrency(flag: Option<&String>, env: Option<OsString>) -> Result<usize, String> {
    let raw = pick(flag, env, "KOMA_CONCURRENCY", "auto")?;
    if raw == "auto" {
        return Ok(0);
    }
    match raw.parse::<usize>() {
        Ok(n @ 1..=1024) => Ok(n),
        _ => Err(format!(
            "not a number of pages from 1 to 1024, or auto: {raw}"
        )),
    }
}

/// The data folder, and the library in it: Koma-1 keeps the books, and
/// nothing else writes there (DIRECTION.md, "Your books stay yours").
fn paths_from(opts: &HashMap<&'static str, String>, env: Env) -> Result<Paths, String> {
    let data: PathBuf = pick(opts.get("--data"), env.data, "KOMA_DATA", DEFAULT_DATA)?.into();
    Ok(Paths::in_data(data))
}

fn pick(
    flag: Option<&String>,
    env: Option<OsString>,
    var: &str,
    default: &str,
) -> Result<String, String> {
    match (flag, env) {
        (Some(flag), _) => Ok(flag.clone()),
        (None, Some(env)) => env.into_string().map_err(|_| format!("{var} is not UTF-8")),
        (None, None) => Ok(default.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str], env: Option<&str>) -> Result<Command, String> {
        let env = Env {
            listen: env.map(OsString::from),
            ..Env::default()
        };
        parse(args.iter().map(OsString::from), env)
    }

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn serve_on(listen: &str) -> Command {
        Command::Serve {
            listen: addr(listen),
            paths: Paths::in_data(DEFAULT_DATA.into()),
            auth: crate::auth::Config::default(),
            update_check: true,
        }
    }

    #[test]
    fn looking_for_updates_can_be_off() {
        let on = |args: &[&str], env: Option<&str>| {
            let env = Env {
                update_check: env.map(OsString::from),
                ..Env::default()
            };
            match parse(args.iter().map(OsString::from), env) {
                Ok(Command::Serve { update_check, .. } | Command::Run { update_check, .. }) => {
                    Ok(update_check)
                }
                other => Err(format!("{other:?}")),
            }
        };
        assert_eq!(on(&["run"], None), Ok(true));
        assert_eq!(on(&["run"], Some("off")), Ok(false));
        assert_eq!(
            on(&["serve", "--update-check", "on"], Some("off")),
            Ok(true)
        );
        assert_eq!(on(&["serve", "--update-check=off"], None), Ok(false));
        assert!(on(&["run"], Some("perhaps")).is_err());
        assert!(on(&["worker", "--update-check", "off"], None).is_err());
    }

    #[test]
    fn run_takes_what_serve_and_the_worker_do() {
        assert_eq!(
            p(
                &["run", "--data", "/d", "--concurrency", "3"],
                Some("127.0.0.1:81")
            ),
            Ok(Command::Run {
                service: false,
                listen: addr("127.0.0.1:81"),
                paths: Paths::in_data("/d".into()),
                auth: crate::auth::Config::default(),
                concurrency: 3,
                update_check: true,
            })
        );
        assert!(p(&["serve", "--concurrency", "3"], None).is_err());
    }

    #[test]
    fn backups() {
        assert_eq!(
            p(&["backup"], None),
            Ok(Command::Backup {
                data: DEFAULT_DATA.into(),
                into: None
            })
        );
        assert_eq!(
            p(&["backup", "/safe", "--data", "/d"], None),
            Ok(Command::Backup {
                data: "/d".into(),
                into: Some("/safe".into())
            })
        );
        assert!(p(&["restore"], None).is_err());
        assert!(p(&["restore", "--data", "/d"], None).is_err());
    }

    #[test]
    fn accounts_and_proxy() {
        assert_eq!(
            p(&["account", "link", "mirelle", "--data", "/d"], None),
            Ok(Command::AccountLink {
                data: "/d".into(),
                name: "mirelle".into()
            })
        );
        assert!(p(&["account", "link"], None).is_err());
        assert!(p(&["account", "list"], None).is_err());
        match p(
            &[
                "serve",
                "--trust-header",
                "Remote-User",
                "--trust-proxy",
                "10.0.0.2",
            ],
            None,
        ) {
            Ok(Command::Serve { auth, .. }) => {
                assert_eq!(auth.header.as_deref(), Some("Remote-User"))
            }
            other => panic!("{other:?}"),
        }
        assert!(p(&["serve", "--trust-header", "Remote-User"], None).is_err());
    }

    #[test]
    fn subcommands() {
        assert_eq!(
            p(&["worker"], None),
            Ok(Command::Worker {
                paths: Paths::in_data(DEFAULT_DATA.into()),
                concurrency: 0,
            })
        );
        assert_eq!(
            p(&["scrub", "--data", "/srv/koma"], None),
            Ok(Command::Scrub {
                paths: Paths::in_data("/srv/koma".into()),
            })
        );
        assert_eq!(p(&["--version"], None), Ok(Command::Version));
        assert_eq!(p(&["help"], None), Ok(Command::Help));
        assert_eq!(p(&["serve", "--help"], None), Ok(Command::Help));
    }

    #[test]
    fn listen_precedence() {
        let default = serve_on(DEFAULT_LISTEN);
        assert_eq!(p(&["serve"], None), Ok(default));
        assert_eq!(
            p(&["serve"], Some("127.0.0.1:9000")),
            Ok(serve_on("127.0.0.1:9000"))
        );
        assert_eq!(
            p(&["serve", "--listen", "[::1]:7000"], Some("127.0.0.1:9000")),
            Ok(serve_on("[::1]:7000"))
        );
        assert_eq!(
            p(&["healthcheck", "--listen=127.0.0.1:1"], None),
            Ok(Command::Healthcheck {
                listen: addr("127.0.0.1:1")
            })
        );
    }

    #[test]
    fn the_library_is_in_the_data_folder() {
        let env = || Env {
            data: Some("/env/data".into()),
            ..Env::default()
        };
        assert_eq!(
            parse(["scan", "--data=/d"].map(OsString::from), env()),
            Ok(Command::Scan {
                paths: Paths {
                    library: "/d/library".into(),
                    data: "/d".into()
                },
                concurrency: 0,
            })
        );
        match parse(["worker"].map(OsString::from), env()) {
            Ok(Command::Worker { paths, .. }) => {
                assert_eq!(paths.library, std::path::Path::new("/env/data/library"))
            }
            other => panic!("{other:?}"),
        }
        // No folder of its own any more, and no rescans: nothing else writes there.
        assert!(p(&["worker", "--library", "/x"], None).is_err());
        assert!(p(&["serve", "--library", "/x"], None).is_err());
        assert!(p(&["worker", "--rescan", "5"], None).is_err());
    }

    #[test]
    fn import_a_folder() {
        assert_eq!(
            p(&["import", "/data/import"], None),
            Ok(Command::Import {
                paths: Paths::in_data(DEFAULT_DATA.into()),
                folder: "/data/import".into(),
                into: None,
                apply: false,
            })
        );
        match p(
            &[
                "import",
                "--apply",
                "/srv/books",
                "--into",
                "Manga",
                "--data",
                "/d",
            ],
            None,
        ) {
            Ok(Command::Import {
                folder,
                into,
                apply,
                paths,
            }) => {
                assert_eq!(folder, std::path::Path::new("/srv/books"));
                assert_eq!(into.as_deref(), Some("Manga"));
                assert!(apply);
                assert_eq!(paths.data, std::path::Path::new("/d"));
            }
            other => panic!("{other:?}"),
        }
        assert!(p(&["import"], None).is_err());
        assert!(p(&["import", "--data", "/d"], None).is_err());
    }

    #[test]
    fn concurrency() {
        let pages = |args: &[&str], env: Option<&str>| match parse(
            args.iter().map(OsString::from),
            Env {
                concurrency: env.map(OsString::from),
                ..Env::default()
            },
        ) {
            Ok(Command::Worker { concurrency, .. } | Command::Scan { concurrency, .. }) => {
                Ok(concurrency)
            }
            other => Err(format!("{other:?}")),
        };
        assert_eq!(pages(&["worker"], None), Ok(0));
        assert_eq!(pages(&["worker"], Some("3")), Ok(3));
        assert_eq!(pages(&["worker", "--concurrency=8"], Some("3")), Ok(8));
        assert_eq!(pages(&["scan", "--concurrency", "auto"], Some("3")), Ok(0));
        assert_eq!(pages(&["scan", "--concurrency", "1"], None), Ok(1));
        assert!(pages(&["worker", "--concurrency", "0"], None).is_err());
        assert!(pages(&["worker", "--concurrency", "many"], None).is_err());
        assert!(pages(&["worker", "--concurrency", "2000"], None).is_err());
        assert!(p(&["serve", "--concurrency", "2"], None).is_err());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(p(&[], None).is_err());
        assert!(p(&["dance"], None).is_err());
        assert!(p(&["worker", "--fast"], None).is_err());
        assert!(p(&["serve", "--listen"], None).is_err());
        assert!(p(&["serve", "--listen", "9001"], None).is_err());
        assert!(p(&["serve"], Some("nope")).is_err());
    }
}
