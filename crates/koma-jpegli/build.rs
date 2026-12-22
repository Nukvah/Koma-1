//! For Windows, puts C++'s own library inside the program, as musl does on
//! Linux: a Windows without MinGW has none. jpegli-sys asks the linker for
//! `stdc++`, which takes the DLL's stub over the library beside it; so a
//! folder with the library alone is put before MinGW's.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    if !(is("CARGO_CFG_TARGET_OS", "windows") && is("CARGO_CFG_TARGET_ENV", "gnu")) {
        return;
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by Cargo"));
    let found = Command::new("x86_64-w64-mingw32-gcc")
        .arg("-print-file-name=libstdc++.a")
        .output()
        .expect("MinGW-w64's gcc");
    let library = String::from_utf8(found.stdout).expect("a path");
    std::fs::copy(library.trim(), out.join("libstdc++.a")).expect("MinGW-w64's libstdc++.a");
    println!("cargo::rustc-link-search=native={}", out.display());
}
