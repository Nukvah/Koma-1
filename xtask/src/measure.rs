//! The measurements behind each budget.

use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::budgets::Budgets;
use crate::docker::{self, Container};
use crate::http;
use crate::report::Report;

const MIB: f64 = 1024.0 * 1024.0;

/// The smallest hardware Koma-1 must keep working on (the floor, not the
/// target): 2 CPUs and 1 GB of memory.
const LIMITS: [&str; 4] = ["--cpus", "2", "--memory", "1g"];
/// Matches the hardening a deployment should have (https://nukvah.github.io/koma1/docs/install/).
const HARDENING: [&str; 5] = [
    "--read-only",
    "--cap-drop",
    "ALL",
    "--security-opt",
    "no-new-privileges",
];

const COLD_START_RUNS: usize = 5;
const LOAD_CONNECTIONS: usize = 4;
const LOAD_REQUESTS: usize = 1000;
const LOAD_WARMUP: usize = 100;

pub fn image(image: &str, budgets: &Budgets, report: &mut Report) -> Result<(), String> {
    let size: u64 = docker::inspect(image, "{{.Size}}")?
        .parse()
        .map_err(|e| format!("image size: {e}"))?;
    report.budget(
        "Container image",
        size as f64 / MIB,
        budgets.image.max_mib,
        "MiB",
        "",
    );

    let user = docker::inspect(image, "{{.Config.User}}")?;
    let root = user.is_empty() || user == "root" || user == "0" || user.starts_with("0:");
    report.check("Image runs as non-root", !root, format!("user {user:?}"));

    let licences = licences(image);
    report.check(
        "The image has every licence",
        licences.is_ok(),
        licences.err().unwrap_or_else(|| "in /licenses".into()),
    );

    eprintln!("measuring cold start ({COLD_START_RUNS} runs)...");
    let binary = extract_binary(image)?;
    let mut starts = (0..COLD_START_RUNS)
        .map(|_| cold_start(&binary))
        .collect::<Result<Vec<_>, _>>()?;
    let _ = fs::remove_dir_all(binary.parent().unwrap_or(&binary));
    starts.sort();
    let median = starts[starts.len() / 2];
    report.budget(
        "Cold start (median)",
        ms(median),
        budgets.latency.cold_start_ms,
        "ms",
        &format!("max {:.1} ms", ms(starts[starts.len() - 1])),
    );

    // One made-up library and data folder, shared: the worker scans into the
    // data folder, then serve reads it, so the pages measured are real ones.
    let shared = Shared::create()?;
    let measured =
        worker_container(image, &shared, budgets, report).and_then(|scanned| match scanned {
            true => serve_container(image, &shared, budgets, report)
                .and_then(|()| default_container(image, &shared, report)),
            false => Ok(()),
        });
    shared.remove();
    measured?;

    let scrub = docker::run(&["run", "--rm", image, "scrub"]);
    report.check(
        "koma scrub exits cleanly",
        scrub.is_ok(),
        scrub.err().unwrap_or_else(|| "exit 0".into()),
    );
    Ok(())
}

/// The data folder, with the test library in it (`<data>/library`, where
/// Koma-1 keeps books), that the worker and serve containers share.
struct Shared {
    root: PathBuf,
    books: usize,
    /// `uid:gid` of the host user. The containers run as that user so the
    /// host can read and delete what they write.
    user: String,
    data: String,
}

impl Shared {
    fn create() -> Result<Self, String> {
        use std::os::unix::fs::MetadataExt;

        let root = std::env::temp_dir().join(format!("koma-budgets-shared-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let books =
            koma_fixtures::speed::write(&root.join("data/library")).map_err(|e| e.to_string())?;
        let meta = fs::metadata(&root).map_err(|e| e.to_string())?;
        Ok(Self {
            books,
            user: format!("{}:{}", meta.uid(), meta.gid()),
            data: format!("{}:/data", root.join("data").display()),
            root,
        })
    }

    fn remove(&self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn serve_container(
    image: &str,
    shared: &Shared,
    budgets: &Budgets,
    report: &mut Report,
) -> Result<(), String> {
    eprintln!("starting koma serve on the scanned test library...");
    let port = free_port()?;
    let publish = format!("127.0.0.1:{port}:9001");
    let mut args = vec![
        "--publish",
        &publish,
        "--user",
        &shared.user,
        "--volume",
        &shared.data,
    ];
    args.extend(LIMITS);
    args.extend(HARDENING);
    // Pages need an account: every request signs in through the proxy
    // header, believed from anywhere here (the container sees the host
    // through Docker's network). Never do this outside a test.
    let trust = format!("--trust-header={}", http::BENCH_USER);
    args.extend([image, "serve", &trust, "--trust-proxy=0.0.0.0/0,::/0"]);
    let c = Container::start(&args)?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));

    let up = wait_for(Duration::from_secs(15), || {
        http::status(addr, "/healthz", Duration::from_millis(200)) == Ok(200)
    });
    report.check(
        "GET /healthz answers 200",
        up,
        if up {
            "from the container"
        } else {
            "no answer within 15 s"
        },
    );
    if !up {
        return Ok(());
    }
    thread::sleep(Duration::from_millis(500));
    let idle = c.rss_bytes()?;

    // Follow links like a reader would: library, first series, first book.
    let reader = follow(addr, "/", "/s/")
        .and_then(|series| follow(addr, &series, "/r/"))
        .map_err(|e| format!("finding a reader page: {e}"))?;
    let image = follow(addr, &reader, "/p/").map_err(|e| format!("finding a page image: {e}"))?;
    for (name, path) in [("reader page", &reader), ("page image", &image)] {
        eprintln!(
            "timing {} requests of {path}...",
            LOAD_CONNECTIONS * LOAD_REQUESTS
        );
        let mut ttfb = load(addr, path)?;
        ttfb.sort();
        let p99 = ttfb[(ttfb.len() * 99).div_ceil(100) - 1];
        report.budget(
            &format!("TTFB p99 ({name})"),
            ms(p99),
            budgets.latency.ttfb_p99_ms,
            "ms",
            &format!("{}, {} requests", short(path), ttfb.len()),
        );
    }

    // How fast the UI is in a browser at desktop QHD, held to [speed], and
    // every theme's contrast. Run when KOMA_SPEED_SCRIPT names
    // xtask/speed/speed.cjs (CI installs Playwright for it).
    if let Ok(script) = std::env::var("KOMA_SPEED_SCRIPT") {
        speed(&script, addr, budgets, report)?;
    }

    thread::sleep(Duration::from_secs(1));
    let after = c.rss_bytes()?;
    report.budget(
        "Idle RAM (serve)",
        idle.max(after) as f64 / MIB,
        budgets.memory.serve_idle_mib,
        "MiB",
        &format!(
            "{:.1} at start, {:.1} after load",
            idle as f64 / MIB,
            after as f64 / MIB
        ),
    );

    let healthy = wait_for(Duration::from_secs(15), || {
        docker::inspect(&c.id, "{{.State.Health.Status}}").as_deref() == Ok("healthy")
    });
    report.check(
        "Docker HEALTHCHECK healthy",
        healthy,
        if healthy {
            "koma healthcheck"
        } else {
            "not healthy within 15 s"
        },
    );

    stop_cleanly(&c, "koma serve stops on SIGTERM", report)
}

/// Runs the browser speed script against `addr` and holds each number it
/// prints (`{"name", "ms", "note", "kind"}` a line) to its kind's budget;
/// then the contrast check (`contrast.cjs`, beside it) on the same pages.
fn speed(
    script: &str,
    addr: SocketAddr,
    budgets: &Budgets,
    report: &mut Report,
) -> Result<(), String> {
    eprintln!("measuring the UI's speed in a browser at 2560 x 1440...");
    let mut measured = 0;
    for v in node(script, addr)? {
        let name = v["name"].as_str().unwrap_or("?");
        let ms = v["ms"].as_f64().unwrap_or(-1.0);
        let note = v["note"].as_str().unwrap_or("");
        let kind = v["kind"].as_str().unwrap_or("");
        measured += 1;
        match budgets.speed.of(kind) {
            _ if ms < 0.0 => report.check(
                &format!("Speed: {name}"),
                false,
                format!("not measured ({note})"),
            ),
            Some(limit) => report.budget(&format!("Speed: {name}"), ms, limit, "ms", note),
            None => report.check(
                &format!("Speed: {name}"),
                false,
                format!("no budget for the kind \"{kind}\""),
            ),
        }
    }
    report.check(
        "Speed: the run measured every screen",
        measured >= 40,
        format!("{measured} numbers"),
    );

    eprintln!("checking every theme's contrast...");
    let contrast = std::path::Path::new(script).with_file_name("contrast.cjs");
    let mut failures = Vec::new();
    let mut summary = None;
    for v in node(&contrast.to_string_lossy(), addr)? {
        if v.get("checked").is_some() {
            summary = Some(v);
            continue;
        }
        failures.push(format!(
            "{} on {}: \"{}\" ({}) {} on {}, {}:1, needs {}:1",
            v["theme"].as_str().unwrap_or("?"),
            v["page"].as_str().unwrap_or("?"),
            v["text"].as_str().unwrap_or(""),
            v["el"].as_str().unwrap_or(""),
            v["fg"].as_str().unwrap_or(""),
            v["bg"].as_str().unwrap_or(""),
            v["ratio"],
            v["need"],
        ));
    }
    let detail = match &summary {
        Some(s) => format!(
            "{} texts on {} screens, in {} themes at a desktop's and a phone's size",
            s["checked"], s["pages"], s["themes"]
        ),
        None => "the check printed no summary".into(),
    };
    report.check(
        "Contrast: every theme, WCAG AA",
        summary.is_some() && failures.is_empty(),
        if failures.is_empty() {
            detail
        } else {
            format!(
                "{detail}; {} too faint: {}",
                failures.len(),
                failures.join("; ")
            )
        },
    );
    Ok(())
}

/// Runs a browser script against `addr`, signed in as the bench account,
/// and returns the JSON objects it prints, one a line.
fn node(script: &str, addr: SocketAddr) -> Result<Vec<serde_json::Value>, String> {
    let out = std::process::Command::new("node")
        .arg(script)
        .arg(format!("http://{addr}"))
        .arg(http::BENCH_USER)
        .arg("bench")
        .output()
        .map_err(|e| format!("node {script}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "node {script}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

/// Runs `koma worker` on the made-up test library (in the data folder), waits for the
/// scan, then measures its idle memory. Returns whether the scan succeeded.
fn worker_container(
    image: &str,
    shared: &Shared,
    budgets: &Budgets,
    report: &mut Report,
) -> Result<bool, String> {
    eprintln!("starting koma worker on the test library...");
    let mut args = vec!["--user", &shared.user, "--volume", &shared.data];
    args.extend(LIMITS);
    args.extend(HARDENING);
    args.extend([image, "worker"]);
    let c = Container::start(&args)?;

    let mut done = None;
    let scanned = wait_for(Duration::from_secs(30), || {
        done = docker_logs(&c.id)
            .lines()
            .find(|l| l.contains("\"scan: done\""))
            .map(str::to_owned);
        done.is_some()
    });
    let want = format!("\"indexed\":\"{}\"", shared.books);
    let ok = scanned
        && done
            .as_deref()
            .is_some_and(|l| l.contains(&want) && l.contains("\"failed\":\"0\""));
    report.check(
        "koma worker scans the test library",
        ok,
        match &done {
            Some(line) => format!(
                "{} books in {} ms",
                log_field(line, "indexed"),
                log_field(line, "ms")
            ),
            None => "no \"scan: done\" within 30 s".into(),
        },
    );

    thread::sleep(Duration::from_millis(500));
    let rss = c.rss_bytes()?;
    report.budget(
        "Idle RAM (worker)",
        rss as f64 / MIB,
        budgets.memory.worker_idle_mib,
        "MiB",
        "after scanning",
    );
    stop_cleanly(&c, "koma worker stops on SIGTERM", report)?;
    Ok(ok)
}

/// The image with no command: the server and the worker together.
fn default_container(image: &str, shared: &Shared, report: &mut Report) -> Result<(), String> {
    eprintln!("starting the image's default command...");
    let port = free_port()?;
    let publish = format!("127.0.0.1:{port}:9001");
    let mut args = vec![
        "--publish",
        &publish,
        "--user",
        &shared.user,
        "--volume",
        &shared.data,
    ];
    args.extend(LIMITS);
    args.extend(HARDENING);
    args.push(image);
    let c = Container::start(&args)?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let up = wait_for(Duration::from_secs(30), || {
        http::status(addr, "/healthz", Duration::from_millis(200)) == Ok(200)
            && docker_logs(&c.id).contains("\"worker: idle\"")
    });
    report.check(
        "The default command runs the server and the worker",
        up,
        if up { "both" } else { "not both within 30 s" },
    );
    stop_cleanly(&c, "Both stop on SIGTERM", report)
}

/// Pages of each book of the throughput measure, and their size: wide
/// enough for every width of copy. Books, not pages, are made one after
/// another, so a book has many pages, as real ones do.
const THROUGHPUT_BOOKS: u32 = 2;
const THROUGHPUT_PAGES: u32 = 16;
const THROUGHPUT_SIZE: (u32, u32) = (1600, 2400);

/// The worker on more CPUs: `koma scan` makes the page copies of a made-up
/// library at 2 CPUs, then at all of the host's, with 1 GB each time. Judged:
/// the share of the CPUs it keeps busy with all of them (its CPU time over
/// the time taken, over the CPUs), held to `budgets.worker.busy_min`. That
/// is what DIRECTION.md asks ("Use the whole machine"), and unlike the speed-up it does not
/// depend on whether the CPUs are cores or hyperthreads. Shown: pages a
/// minute at each, and the speed-up.
pub fn throughput(image: &str, budgets: &Budgets, report: &mut Report) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let cpus = thread::available_parallelism().map_or(1, |n| n.get());
    let root = std::env::temp_dir().join(format!("koma-budgets-throughput-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    eprintln!(
        "writing {} made-up pages for the worker's speed...",
        THROUGHPUT_BOOKS * THROUGHPUT_PAGES
    );
    write_throughput_library(&root.join("library")).map_err(|e| e.to_string())?;
    let meta = fs::metadata(&root).map_err(|e| e.to_string())?;
    let user = format!("{}:{}", meta.uid(), meta.gid());
    let measured = (|| {
        let two = timed_scan(image, &root, &user, 2)?;
        report.info("Worker speed (2 CPUs, 1 GB)", two.describe());
        let all = if cpus > 2 {
            let all = timed_scan(image, &root, &user, cpus)?;
            report.info(
                &format!("Worker speed ({cpus} CPUs, 1 GB)"),
                format!(
                    "{}, {:.2} times as fast",
                    all.describe(),
                    all.per_minute() / two.per_minute()
                ),
            );
            all
        } else {
            two
        };
        report.at_least(
            &format!("Worker keeps its CPUs busy ({} CPUs)", all.cpus),
            all.busy(),
            budgets.worker.busy_min,
            "",
            &format!(
                "{:.1} s of CPU in {:.1} s",
                all.cpu.as_secs_f64(),
                all.took.as_secs_f64()
            ),
        );
        Ok(())
    })();
    let _ = fs::remove_dir_all(&root);
    measured
}

/// One timed `koma scan`.
#[derive(Clone, Copy)]
struct Run {
    cpus: usize,
    pages: u64,
    took: Duration,
    cpu: Duration,
}

impl Run {
    fn per_minute(&self) -> f64 {
        self.pages as f64 * 60.0 / self.took.as_secs_f64()
    }

    /// The share of its CPUs it kept busy, on average.
    fn busy(&self) -> f64 {
        self.cpu.as_secs_f64() / self.took.as_secs_f64() / self.cpus as f64
    }

    fn describe(&self) -> String {
        format!(
            "{:.0} pages a minute ({} in {:.1} s)",
            self.per_minute(),
            self.pages,
            self.took.as_secs_f64()
        )
    }
}

/// Two books of big pages: gray line art with screentone, and colour.
fn write_throughput_library(library: &Path) -> io::Result<()> {
    use koma_fixtures::zip::{Compression, ZipWriter};

    let (w, h) = THROUGHPUT_SIZE;
    for book in 0..THROUGHPUT_BOOKS {
        let mut z = ZipWriter::new();
        for n in 0..THROUGHPUT_PAGES {
            let seed = book * THROUGHPUT_PAGES + n;
            let page = if n % 2 == 0 {
                line_art(w, h, seed)
            } else {
                colour_page(w, h, seed)
            };
            z.add(&format!("{:03}.png", n + 1), &page, Compression::Stored);
        }
        let path = library.join(format!("Starfall/Starfall v{:02}.cbz", book + 1));
        fs::create_dir_all(path.parent().unwrap_or(library))?;
        fs::write(path, z.finish())?;
    }
    Ok(())
}

/// A small hash of a position and a seed: grain that compresses like a scan.
fn grain(x: u32, y: u32, seed: u32) -> u32 {
    let mut v =
        x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    v ^= v >> 15;
    v = v.wrapping_mul(0x2C1B_3C6D);
    v ^ (v >> 12)
}

/// Gray line art: panel borders, circles, a screentone and text-like strokes.
fn line_art(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let (cx, cy, r) = (w / 2 + seed % 97, h / 3 + seed % 89, w / 4);
    koma_fixtures::png::gray(w, h, |x, y| {
        let (dx, dy) = (x.abs_diff(cx), y.abs_diff(cy));
        let d = ((dx * dx + dy * dy) as f64).sqrt() as u32;
        let border = x % (w / 2) < 8 || y % (h / 3) < 8;
        let ring = d.abs_diff(r) < 4;
        let tone = d < r && (x / 6 + y / 6) % 2 == 0;
        let text = y % 40 < 22
            && y / 40 % 9 == 5
            && (x + seed) % 14 < 9
            && !grain(x / 3, y / 3, seed).is_multiple_of(3);
        if border || ring || text {
            20
        } else if tone {
            110
        } else {
            (245 - grain(x, y, seed) % 12) as u8
        }
    })
}

/// Colour: gradients, a disc and fine grain.
fn colour_page(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let (cx, cy, r) = (w / 3 + seed % 101, h / 2, w / 5);
    koma_fixtures::png::rgb(w, h, |x, y| {
        let g = (grain(x, y, seed) % 24) as u8;
        let (dx, dy) = (x.abs_diff(cx), y.abs_diff(cy));
        if dx * dx + dy * dy < r * r {
            [200u8.saturating_add(g / 2), 60 + g, 70]
        } else {
            [
                (x * 180 / w) as u8 + g,
                (y * 160 / h) as u8 + g,
                120 + ((x + y + seed) % 64) as u8,
            ]
        }
    })
}

/// `from`'s files, hard-linked at the same places under `to`.
fn link_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            link_tree(&entry.path(), &target)?;
        } else {
            fs::hard_link(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Runs `koma scan` on the throughput library into a new data folder, at
/// `cpus` CPUs and 1 GB: the page copies it made, the time its scan took
/// and the CPU time it used (its `scan: done` line).
fn timed_scan(image: &str, root: &Path, user: &str, cpus: usize) -> Result<Run, String> {
    eprintln!("timing koma scan at {cpus} CPUs...");
    // A data folder of its own, the library in it as hard links to the
    // made-up books: the same files, no copy.
    let data = root.join(format!("data-{cpus}"));
    let _ = fs::remove_dir_all(&data);
    link_tree(&root.join("library"), &data.join("library")).map_err(|e| e.to_string())?;
    let volume = format!("{}:/data", data.display());
    let cpus_arg = cpus.to_string();
    let mut args = vec![
        "run", "--rm", "--user", user, "--volume", &volume, "--cpus", &cpus_arg, "--memory", "1g",
    ];
    args.extend(HARDENING);
    args.extend([image, "scan"]);
    let out = Command::new("docker")
        .args(&args)
        .output()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    let log = String::from_utf8_lossy(&out.stderr);
    let _ = fs::remove_dir_all(&data);
    let done = log
        .lines()
        .find(|l| l.contains("\"scan: done\""))
        .ok_or_else(|| format!("koma scan at {cpus} CPUs: no \"scan: done\"\n{log}"))?;
    let pages: u64 = log_field(done, "variant_pages")
        .parse()
        .map_err(|_| format!("koma scan at {cpus} CPUs: {done}"))?;
    let ms: u64 = log_field(done, "ms")
        .parse()
        .map_err(|_| format!("koma scan at {cpus} CPUs: {done}"))?;
    let cpu_ms: u64 = log_field(done, "cpu_ms")
        .parse()
        .map_err(|_| format!("koma scan at {cpus} CPUs: {done}"))?;
    let want = u64::from(THROUGHPUT_BOOKS * THROUGHPUT_PAGES);
    if pages != want || !out.status.success() {
        return Err(format!(
            "koma scan at {cpus} CPUs made copies of {pages} pages, not {want}: {done}"
        ));
    }
    Ok(Run {
        cpus,
        pages,
        took: Duration::from_millis(ms.max(1)),
        cpu: Duration::from_millis(cpu_ms),
    })
}

/// `path` cut to fit a report line: page image names are 64-digit hashes.
fn short(path: &str) -> String {
    match path.char_indices().nth(16) {
        Some((cut, _)) if path.len() > 24 => format!("{}…", &path[..cut]),
        _ => path.to_owned(),
    }
}

/// GETs `path` and returns the first link in it that starts with `prefix`.
fn follow(addr: SocketAddr, path: &str, prefix: &str) -> Result<String, String> {
    let mut conn = http::Conn::open(addr, Duration::from_secs(2))?;
    let response = conn.get(path)?;
    if response.status != 200 {
        return Err(format!("GET {path}: status {}", response.status));
    }
    first_link(&String::from_utf8_lossy(&response.body), prefix)
        .ok_or_else(|| format!("GET {path}: no link to {prefix}"))
}

/// The first `href` or `src` value in `html` that starts with `prefix`.
fn first_link(html: &str, prefix: &str) -> Option<String> {
    ["href=\"", "src=\""]
        .iter()
        .flat_map(|attr| html.match_indices(attr).map(move |(i, _)| i + attr.len()))
        .filter(|&start| html[start..].starts_with(prefix))
        .min()
        .and_then(|start| html[start..].split_once('"'))
        .map(|(link, _)| link.to_owned())
}

/// The value of `"key":"value"` in one of koma's JSON log lines.
fn log_field<'a>(line: &'a str, key: &str) -> &'a str {
    let pattern = format!("\"{key}\":\"");
    line.split_once(&pattern)
        .and_then(|(_, rest)| rest.split_once('"'))
        .map_or("?", |(value, _)| value)
}

/// The container's stdout and stderr (koma logs to stderr).
fn docker_logs(id: &str) -> String {
    Command::new("docker")
        .args(["logs", id])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stderr).into_owned() + &String::from_utf8_lossy(&o.stdout)
        })
        .unwrap_or_default()
}

/// `docker stop` sends SIGTERM and kills after 10 s. A clean stop is quick and exits 0.
fn stop_cleanly(c: &Container, name: &str, report: &mut Report) -> Result<(), String> {
    let start = Instant::now();
    docker::run(&["stop", "--time", "10", &c.id])?;
    let took = start.elapsed();
    let code = docker::inspect(&c.id, "{{.State.ExitCode}}")?;
    let ok = code == "0" && took < Duration::from_secs(5);
    report.check(name, ok, format!("exit {code} after {:.0} ms", ms(took)));
    Ok(())
}

/// Whether `/licenses` has Koma-1's licences and those of what is built in.
fn licences(image: &str) -> Result<(), String> {
    let id = docker::run(&["create", image])?;
    let dir = std::env::temp_dir().join(format!("koma-licences-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let copied = docker::run(&["cp", &format!("{id}:/licenses"), &dir.to_string_lossy()]);
    let _ = docker::run(&["rm", &id]);
    copied?;
    let found = [
        ("LICENSE-MIT", "MIT License"),
        ("LICENSE-APACHE", "Apache License"),
        ("NOTICE", "Copyright 2026 xzpy"),
        ("THIRD-PARTY-NOTICES.md", "Independent JPEG Group"),
        ("THIRD-PARTY-LICENCES.txt", "Alliance for Open Media"),
    ]
    .iter()
    .try_for_each(|(file, says)| match fs::read_to_string(dir.join(file)) {
        Ok(text) if text.contains(says) => Ok(()),
        Ok(_) => Err(format!("{file} does not say “{says}”")),
        Err(e) => Err(format!("{file}: {e}")),
    });
    let _ = fs::remove_dir_all(&dir);
    found
}

/// Copies `/koma` out of the image so its start-up can be timed without
/// Docker's own overhead.
fn extract_binary(image: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("koma-budgets-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let id = docker::run(&["create", image])?;
    let target = dir.join("koma");
    let copied = docker::run(&["cp", &format!("{id}:/koma"), &target.to_string_lossy()]);
    let _ = docker::run(&["rm", &id]);
    copied?;
    Ok(target)
}

/// Time from spawning `koma serve` to its first successful health check, on
/// a new data folder: without one it can write to, koma is not healthy.
fn cold_start(binary: &Path) -> Result<Duration, String> {
    let data = std::env::temp_dir().join(format!("koma-cold-start-{}", std::process::id()));
    let _ = fs::remove_dir_all(&data);
    fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()?));
    let start = Instant::now();
    let mut child = Command::new(binary)
        .arg("serve")
        .env("KOMA_LISTEN", addr.to_string())
        .env("KOMA_DATA", &data)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", binary.display()))?;
    let result = loop {
        if http::status(addr, "/healthz", Duration::from_millis(100)) == Ok(200) {
            break Ok(start.elapsed());
        }
        if let Ok(Some(status)) = child.try_wait() {
            break Err(format!("koma serve exited early: {status}"));
        }
        if start.elapsed() > Duration::from_secs(5) {
            break Err("koma serve did not answer within 5 s".into());
        }
        thread::sleep(Duration::from_millis(1));
    };
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&data);
    result
}

/// Time to first byte of `path` over several keep-alive connections at once.
fn load(addr: SocketAddr, path: &str) -> Result<Vec<Duration>, String> {
    thread::scope(|s| {
        let workers: Vec<_> = (0..LOAD_CONNECTIONS)
            .map(|_| {
                s.spawn(move || -> Result<Vec<Duration>, String> {
                    let mut conn = http::Conn::open(addr, Duration::from_secs(2))?;
                    let mut times = Vec::with_capacity(LOAD_REQUESTS);
                    for i in 0..LOAD_WARMUP + LOAD_REQUESTS {
                        let r = conn.get(path)?;
                        if r.status != 200 {
                            return Err(format!("GET {path}: status {}", r.status));
                        }
                        if i >= LOAD_WARMUP {
                            times.push(r.ttfb);
                        }
                    }
                    Ok(times)
                })
            })
            .collect();
        let mut all = Vec::new();
        for worker in workers {
            all.extend(worker.join().map_err(|_| "load thread panicked")??);
        }
        Ok(all)
    })
}

fn wait_for(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if ready() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

fn free_port() -> Result<u16, String> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| e.to_string())
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_floor_passes_at_or_above_it() {
        let mut report = Report::default();
        report.at_least("speed-up", 0.7, 0.7, "", "");
        assert!(report.passed());
        report.at_least("speed-up", 0.69, 0.7, "", "");
        assert!(!report.passed());
    }

    #[test]
    fn made_up_pages_differ_and_are_png() {
        let a = line_art(64, 96, 1);
        let b = colour_page(64, 96, 1);
        assert!(a.starts_with(b"\x89PNG") && b.starts_with(b"\x89PNG"));
        assert_ne!(line_art(64, 96, 1), line_art(64, 96, 2));
        assert_ne!(colour_page(64, 96, 1), colour_page(64, 96, 2));
    }

    #[test]
    fn finds_the_first_link_with_a_prefix() {
        let html = r#"<a href="/">Library</a><a href="/r/4/2" rel=next>Next</a>
            <a href="/r/4/1"><img src="/p/ab12.png" alt="Page 1"></a>"#;
        assert_eq!(first_link(html, "/r/").as_deref(), Some("/r/4/2"));
        assert_eq!(first_link(html, "/p/").as_deref(), Some("/p/ab12.png"));
        assert_eq!(first_link(html, "/s/"), None);
    }
}
