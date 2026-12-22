//! On Windows, gives the program's first thread the 8 MiB of stack it has on
//! Linux, not 1: the sandbox's decoders run on it.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    if is("CARGO_CFG_TARGET_OS", "windows") && is("CARGO_CFG_TARGET_ENV", "gnu") {
        println!("cargo::rustc-link-arg-bins=-Wl,--stack,8388608");
    }
}
