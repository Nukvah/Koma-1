//! Checks a release's signed text as every Koma-1 will: that a key it knows
//! signed it, for this version and this installer.
//!   cargo run -p koma-update --example check -- <version> <text> <installer>

use std::process::ExitCode;

use koma_update::{KEYS, Update};

fn check(args: &[String]) -> Result<(), String> {
    let [version, text, installer] = args else {
        return Err("check <version> <text> <installer>".into());
    };
    if KEYS.is_empty() {
        return Err("KEYS in crates/koma-update/src/lib.rs has no key yet".into());
    }
    let text = std::fs::read_to_string(text).map_err(|e| e.to_string())?;
    let update = Update::read(&text, KEYS)?;
    if update.version.to_string() != *version {
        return Err(format!("it is for {}, not {version}", update.version));
    }
    let mut file = std::fs::File::open(installer).map_err(|e| e.to_string())?;
    match update.check(&mut file) {
        Ok(true) => Ok(()),
        Ok(false) => Err("it is for another installer".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match check(&args) {
        Ok(()) => {
            println!("genuine");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("not a good update: {why}");
            ExitCode::FAILURE
        }
    }
}
