//! `cargo xtask notices --target <triple>`: the licences of everything built into koma,
//! as text on standard output. The image build keeps it in `/licenses`:
//! most licences ask for their text and copyright lines with every copy.
//!
//! The texts are the files in each crate as downloaded, those of the C and
//! C++ libraries some bring along included. A text several crates share is
//! printed once, under all their names.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// Folders of a crate that hold nothing of what is built in.
const SKIPPED: [&str; 8] = [
    "target",
    "tests",
    "testdata",
    "benches",
    "examples",
    "docs",
    "node_modules",
    ".git",
];

pub fn run(args: &[String], root: &Path) -> Result<(), String> {
    let target = match args {
        [flag, target] if flag == "--target" => target,
        _ => return Err("bad arguments: cargo xtask notices --target <triple>".into()),
    };
    let metadata = metadata(root, target)?;
    let text = notices(&metadata)?;
    std::io::stdout()
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())
}

fn metadata(root: &Path, target: &str) -> Result<Value, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--locked", "--format-version", "1"])
        .args(["--filter-platform", target])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

/// The ids of the packages built into koma: what it depends on, and what
/// that does, build scripts and tests aside.
fn built_in(metadata: &Value) -> Result<HashSet<&str>, String> {
    let list = |v: &'static str| {
        metadata
            .pointer(v)
            .and_then(Value::as_array)
            .ok_or(format!("cargo metadata has no {v}"))
    };
    let koma = list("/packages")?
        .iter()
        .find(|p| p["name"] == "koma")
        .and_then(|p| p["id"].as_str())
        .ok_or("no package koma")?;
    let nodes: HashMap<&str, &Value> = list("/resolve/nodes")?
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let mut found = HashSet::new();
    let mut next = vec![koma];
    while let Some(id) = next.pop() {
        if !found.insert(id) {
            continue;
        }
        let deps = nodes.get(id).and_then(|n| n["deps"].as_array());
        next.extend(deps.into_iter().flatten().filter_map(|d| {
            let normal = d["dep_kinds"]
                .as_array()?
                .iter()
                .any(|k| k["kind"].is_null());
            normal.then(|| d["pkg"].as_str())?
        }));
    }
    Ok(found)
}

fn notices(metadata: &Value) -> Result<String, String> {
    let ids = built_in(metadata)?;
    // By text: the crates and files that have it.
    let mut texts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut crates = BTreeSet::new();
    for p in metadata["packages"].as_array().into_iter().flatten() {
        // Koma-1's own crates have the project's licence, or (the vendored
        // decoders) a file of their own.
        let own = p["source"].is_null();
        if !p["id"].as_str().is_some_and(|id| ids.contains(id)) {
            continue;
        }
        let text = |key: &str| p[key].as_str().unwrap_or_default().to_owned();
        let name = format!("{} {}", text("name"), text("version"));
        let manifest = text("manifest_path");
        let folder = Path::new(&manifest).parent().ok_or("no crate folder")?;
        let mut files = Vec::new();
        find(folder, folder, &mut files)?;
        for (file, body) in &files {
            let named = if file.contains('/') {
                format!("{name} ({file})")
            } else {
                name.clone()
            };
            texts.entry(body.clone()).or_default().insert(named);
        }
        if own {
            continue;
        }
        let licence = match text("license") {
            l if l.is_empty() => "see its file below".to_owned(),
            l => l,
        };
        let mut line = format!("{name}: {licence}");
        if files.is_empty() {
            let authors: Vec<&str> = p["authors"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            line = format!(
                "{line}\n    (no licence file of its own; by {}; {})",
                if authors.is_empty() {
                    "its contributors".to_owned()
                } else {
                    authors.join(", ")
                },
                text("repository")
            );
        }
        crates.insert(line);
    }
    let mut out = String::from(
        "The software built into Koma-1, and its licences.\n\
         THIRD-PARTY-NOTICES.md, beside this file, names the main parts.\n\n",
    );
    for c in crates {
        out.push_str(&c);
        out.push('\n');
    }
    for (body, who) in texts {
        out.push_str(&format!("\n{}\n", "=".repeat(78)));
        for w in who {
            out.push_str(&w);
            out.push('\n');
        }
        out.push_str(&format!("{}\n\n{body}\n", "-".repeat(78)));
    }
    Ok(out)
}

/// Whether a file of this name is a licence or a notice.
fn is_licence(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let code = [
        ".RS", ".C", ".H", ".CC", ".PY", ".CMAKE", ".SH", ".TOML", ".RTF",
    ];
    [
        "LICENSE",
        "LICENCE",
        "COPYING",
        "NOTICE",
        "COPYRIGHT",
        "UNLICENSE",
        "PATENTS",
        "OFL",
    ]
    .iter()
    .any(|n| name.starts_with(n))
        && !code.iter().any(|e| name.ends_with(e))
}

/// The licence files under `dir`, as `(path in the crate, text)`.
fn find(crate_root: &Path, dir: &Path, out: &mut Vec<(String, String)>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if !SKIPPED.contains(&name.as_str()) {
                find(crate_root, &path, out)?;
            }
        } else if kind.is_file() && is_licence(&name) {
            let body = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let body = String::from_utf8_lossy(&body).replace("\r\n", "\n");
            let inside = path.strip_prefix(crate_root).unwrap_or(&path);
            out.push((
                inside.to_string_lossy().into_owned(),
                body.trim_end().to_owned(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licence_files_are_told_from_code() {
        for name in [
            "LICENSE",
            "LICENSE-MIT",
            "license.txt",
            "COPYING",
            "NOTICE.md",
            "PATENTS",
        ] {
            assert!(is_licence(name), "{name}");
        }
        for name in ["license.rs", "README.md", "licenses.toml", "notice.h"] {
            assert!(!is_licence(name), "{name}");
        }
    }

    #[test]
    fn everything_built_in_is_named() {
        let metadata = metadata(&crate::workspace_root(), "x86_64-unknown-linux-musl").unwrap();
        let text = notices(&metadata).unwrap();
        for part in [
            "\naxum 0.8",
            "\nrusqlite ",
            "Alliance for Open Media",
            "Google Inc",
            "JPEG XL Project",
            "Highway",
            "SIL OPEN FONT LICENSE",
            "PDFium",
            "Apache License",
        ] {
            assert!(text.contains(part), "{part}");
        }
        // Only for tests, or for the build.
        for part in ["\nzune-jpegxl ", "\ncmake 0"] {
            assert!(!text.contains(part), "{part}");
        }
    }
}
