//! Project tasks for Koma-1. Run with `cargo xtask <task>`.
//!
//! `fixtures` writes a made-up test library of CBZ and CB7 files.
//!
//! `budgets` checks the numbers in `budgets.toml` against the real image:
//! its size, cold start, idle memory, page latency and the worker's speed on
//! more CPUs, and shows the UI's speed in a browser. CI fails when any budget
//! is exceeded. The size of the UI's CSS, JavaScript and pages is not checked.

mod budgets;
mod docker;
mod fixtures;
mod http;
mod measure;
mod notices;
mod report;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use budgets::Budgets;
use report::Report;

const USAGE: &str = "\
Usage: cargo xtask budgets --image <tag>
       cargo xtask fixtures <dir> [--speed | --fuzz]
       cargo xtask notices --target <triple>

  --image <tag>   Check every budget against this locally built image
                  (needs Docker; build it with: docker build -t koma:dev .)

fixtures writes a made-up library of CBZ and CB7 files for testing and trying koma;
with --speed, the library the browser speed run reads (it adds a collection, an
EPUB and a cosplay set); with --fuzz, seeds for the fuzz targets of RAR, PDF,
JPEG XL, HEIC, EPUB pages and the sandbox's frames, a folder each.

notices prints the licences of everything built into koma for a target.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("budgets") => match budgets_task(&args[1..]) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => {
                eprintln!("\nA budget is exceeded. If the increase is deliberate, raise it in");
                eprintln!("budgets.toml and say why in the pull request (\"Budget change: ...\").");
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("xtask budgets: {e}");
                ExitCode::FAILURE
            }
        },
        Some("fixtures") => match fixtures::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("xtask fixtures: {e}");
                ExitCode::FAILURE
            }
        },
        Some("notices") => match notices::run(&args[1..], &workspace_root()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("xtask notices: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn budgets_task(args: &[String]) -> Result<bool, String> {
    let image = match args {
        [flag, tag] if flag == "--image" => tag.as_str(),
        _ => return Err(format!("bad arguments\n\n{USAGE}")),
    };
    let root = workspace_root();
    let budgets = Budgets::load(&root.join("budgets.toml"))?;

    let mut report = Report::default();
    measure::image(image, &budgets, &mut report)?;
    measure::throughput(image, &budgets, &mut report)?;

    print!("\n{}", report.text());
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        report.append_markdown(Path::new(&path), Some(image))?;
    }
    Ok(report.passed())
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives inside the workspace")
        .to_path_buf()
}
