//! On Windows, gives the program's first thread the 8 MiB of stack it has on
//! Linux, not 1: the sandbox's decoders run on it. And gives `koma.exe` its
//! icon and says what it is: a program that does not is one more reason for a
//! virus scanner to distrust it.

fn main() -> std::io::Result<()> {
    const ICON: &str = "assets/brand/koma.ico";
    println!("cargo::rerun-if-changed={ICON}");
    println!("cargo::rerun-if-changed=build.rs");
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    if is("CARGO_CFG_TARGET_OS", "windows") && is("CARGO_CFG_TARGET_ENV", "gnu") {
        println!("cargo::rustc-link-arg-bins=-Wl,--stack,8388608");
    }
    if !is("CARGO_CFG_TARGET_OS", "windows") {
        return Ok(());
    }
    winresource::WindowsResource::new()
        .set_icon(ICON)
        .set("ProductName", "Koma-1")
        .set("CompanyName", "Koma-1")
        .set("FileDescription", "Koma-1 server")
        .set("LegalCopyright", "Koma-1 contributors")
        .compile()
}
